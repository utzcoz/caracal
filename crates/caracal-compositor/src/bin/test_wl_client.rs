use std::io::{self, Write};
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use wayland_client::protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_pointer, wl_registry, wl_seat, wl_shm,
    wl_shm_pool, wl_surface, wl_touch,
};
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_sig: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
}

fn env_i32(name: &str, def: i32, min: i32) -> i32 {
    match std::env::var(name) {
        Ok(s) => s
            .trim()
            .parse::<i32>()
            .ok()
            .filter(|&v| v >= min)
            .unwrap_or(def),
        Err(_) => def,
    }
}

fn log_line(msg: &str) {
    let mut out = io::stdout().lock();
    let _ = out.write_all(msg.as_bytes());
    let _ = out.write_all(b"\n");
    let _ = out.flush();
}

struct ShmBuf {
    pixels: *mut u32,
    size: usize,
}

unsafe impl Send for ShmBuf {}
unsafe impl Sync for ShmBuf {}

impl Drop for ShmBuf {
    fn drop(&mut self) {
        if !self.pixels.is_null() && self.size > 0 {
            unsafe {
                libc::munmap(self.pixels.cast(), self.size);
            }
            self.pixels = ptr::null_mut();
            self.size = 0;
        }
    }
}

struct ClientState {
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    wm_base: Option<xdg_wm_base::XdgWmBase>,
    seat: Option<wl_seat::WlSeat>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    touch: Option<wl_touch::WlTouch>,

    surface: Option<wl_surface::WlSurface>,
    xdg_surface: Option<xdg_surface::XdgSurface>,
    xdg_toplevel: Option<xdg_toplevel::XdgToplevel>,
    frame_cb: Option<wl_callback::WlCallback>,

    width: i32,
    height: i32,
    pending_w: i32,
    pending_h: i32,
    has_pending_resize: bool,
    configured: bool,
    waiting_frame: bool,
    force_redraw: bool,

    frame_num: u32,
    max_frames: u32,
}

impl ClientState {
    fn submit_frame(&mut self, qh: &QueueHandle<Self>) {
        if !self.configured || self.waiting_frame {
            return;
        }
        let (Some(shm), Some(surface)) = (self.shm.as_ref(), self.surface.as_ref()) else {
            return;
        };

        let w = self.width;
        let h = self.height;
        let stride = w * 4;
        let size = (stride as usize) * (h as usize);

        let name = c"caracal-demo-shm";
        let raw_fd = unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC) };
        if raw_fd < 0 {
            eprintln!("test_wl_client: memfd_create failed");
            return;
        }
        let fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };
        if unsafe { libc::ftruncate(raw_fd, size as libc::off_t) } != 0 {
            eprintln!("test_wl_client: ftruncate failed");
            return;
        }
        let ptr = unsafe {
            libc::mmap(
                ptr::null_mut(),
                size,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                raw_fd,
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            eprintln!("test_wl_client: mmap failed");
            return;
        }
        let pixels = ptr.cast::<u32>();

        // Deterministic ARGB8888 fill: top-left pixel (0,0) = 0xFF332211 -> RGBA [0x33,0x22,0x11,0xFF]
        let bg: u32 = 0xFF33_2211;
        let frame_idx = self.frame_num;
        let wu = w as usize;
        let slice = unsafe { std::slice::from_raw_parts_mut(pixels, wu * (h as usize)) };
        slice.fill(bg);

        // Moving bright bar below y=16 so pixel (0,0) is always 0xFF332211.
        let bar_w = if w >= 32 { 24 } else { (w / 2).max(1) };
        let span = if w > bar_w { (w - bar_w) as u32 } else { 1 };
        let bar_x = ((frame_idx.wrapping_mul(8)) % span) as i32;
        let y0 = if h > 32 { 16 } else { h / 2 };
        let y1 = if h > 48 { h - 16 } else { h };
        let bar_color = 0xFF00_CCFFu32 ^ ((frame_idx & 0xFF) << 8);
        for y in y0..y1 {
            let row_start = (y as usize) * wu;
            let x_end = (bar_x + bar_w).min(w);
            for x in bar_x..x_end {
                slice[row_start + (x as usize)] = bar_color;
            }
        }

        let pool = shm.create_pool(
            unsafe { BorrowedFd::borrow_raw(raw_fd) },
            size as i32,
            qh,
            (),
        );
        let buffer = pool.create_buffer(
            0,
            w,
            h,
            stride,
            wl_shm::Format::Argb8888,
            qh,
            ShmBuf { pixels, size },
        );
        pool.destroy();
        drop(fd);

        self.force_redraw = false;
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, w, h);

        if self.frame_num + 1 < self.max_frames {
            let cb = surface.frame(qh, ());
            self.frame_cb = Some(cb);
            self.waiting_frame = true;
        }

        surface.commit();
        self.frame_num += 1;
        log_line(&format!("WL_CLIENT_FRAME n={} w={w} h={h}", self.frame_num));
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for ClientState {
    fn event(
        state: &mut Self,
        reg: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_compositor" => {
                    let v = version.min(4);
                    state.compositor =
                        Some(reg.bind::<wl_compositor::WlCompositor, _, _>(name, v, qh, ()));
                }
                "wl_shm" => {
                    state.shm = Some(reg.bind::<wl_shm::WlShm, _, _>(name, 1, qh, ()));
                }
                "xdg_wm_base" => {
                    let v = version.min(3);
                    state.wm_base = Some(reg.bind::<xdg_wm_base::XdgWmBase, _, _>(name, v, qh, ()));
                }
                "wl_seat" => {
                    let v = version.min(5);
                    state.seat = Some(reg.bind::<wl_seat::WlSeat, _, _>(name, v, qh, ()));
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_compositor::WlCompositor, ()> for ClientState {
    fn event(
        _: &mut Self,
        _: &wl_compositor::WlCompositor,
        _: wl_compositor::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_surface::WlSurface, ()> for ClientState {
    fn event(
        _: &mut Self,
        _: &wl_surface::WlSurface,
        _: wl_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_shm::WlShm, ()> for ClientState {
    fn event(
        _: &mut Self,
        _: &wl_shm::WlShm,
        _: wl_shm::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_shm_pool::WlShmPool, ()> for ClientState {
    fn event(
        _: &mut Self,
        _: &wl_shm_pool::WlShmPool,
        _: wl_shm_pool::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_buffer::WlBuffer, ShmBuf> for ClientState {
    fn event(
        _: &mut Self,
        buffer: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        _: &ShmBuf,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            buffer.destroy();
        }
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        event: wl_callback::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event {
            state.frame_cb = None;
            state.waiting_frame = false;
            if state.force_redraw || state.frame_num < state.max_frames {
                state.submit_frame(qh);
            }
        }
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for ClientState {
    fn event(
        _: &mut Self,
        wm: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for ClientState {
    fn event(
        state: &mut Self,
        xs: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            xs.ack_configure(serial);
            if state.has_pending_resize {
                state.width = state.pending_w;
                state.height = state.pending_h;
                state.has_pending_resize = false;
                state.force_redraw = true;
            }
            let first = !state.configured;
            state.configured = true;
            if first || state.force_redraw {
                state.submit_frame(qh);
            }
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xdg_toplevel::Event::Configure { width, height, .. } => {
                if width > 0 && height > 0 && (width != state.width || height != state.height) {
                    state.pending_w = width;
                    state.pending_h = height;
                    state.has_pending_resize = true;
                    log_line(&format!("WL_CLIENT_RESIZE w={width} h={height}"));
                }
            }
            xdg_toplevel::Event::Close => {
                STOP.store(true, Ordering::Relaxed);
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for ClientState {
    fn event(
        state: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(caps),
        } = event
        {
            if caps.contains(wl_seat::Capability::Keyboard) && state.keyboard.is_none() {
                state.keyboard = Some(seat.get_keyboard(qh, ()));
            }
            if caps.contains(wl_seat::Capability::Pointer) && state.pointer.is_none() {
                state.pointer = Some(seat.get_pointer(qh, ()));
            }
            if caps.contains(wl_seat::Capability::Touch) && state.touch.is_none() {
                state.touch = Some(seat.get_touch(qh, ()));
            }
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for ClientState {
    fn event(
        _: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Keymap { format, size, .. } => {
                let f = match format {
                    WEnum::Value(v) => v as u32,
                    WEnum::Unknown(v) => v,
                };
                log_line(&format!("WL_CLIENT_KEYMAP format={f} size={size}"));
            }
            wl_keyboard::Event::Modifiers {
                mods_depressed,
                mods_locked,
                ..
            } => {
                log_line(&format!(
                    "WL_CLIENT_MODS depressed={mods_depressed} locked={mods_locked}"
                ));
            }
            wl_keyboard::Event::Key { key, state, .. } => {
                let s = match state {
                    WEnum::Value(wl_keyboard::KeyState::Pressed) => 1u32,
                    WEnum::Value(wl_keyboard::KeyState::Released) => 0u32,
                    WEnum::Unknown(v) => v,
                    _ => 0u32,
                };
                log_line(&format!("WL_CLIENT_INPUT type=key code={key} state={s}"));
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for ClientState {
    fn event(
        _: &mut Self,
        _: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                log_line(&format!(
                    "WL_CLIENT_INPUT type=ptr_motion x={} y={}",
                    surface_x as i32, surface_y as i32
                ));
            }
            wl_pointer::Event::Button { button, state, .. } => {
                let s = match state {
                    WEnum::Value(wl_pointer::ButtonState::Pressed) => 1u32,
                    WEnum::Value(wl_pointer::ButtonState::Released) => 0u32,
                    WEnum::Unknown(v) => v,
                    _ => 0u32,
                };
                log_line(&format!(
                    "WL_CLIENT_INPUT type=ptr_button btn={button} state={s}"
                ));
            }
            wl_pointer::Event::Axis { axis, value, .. } => {
                let a = match axis {
                    WEnum::Value(v) => v as u32,
                    WEnum::Unknown(v) => v,
                };
                log_line(&format!(
                    "WL_CLIENT_INPUT type=ptr_axis axis={a} val={}",
                    value as i32
                ));
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_touch::WlTouch, ()> for ClientState {
    fn event(
        _: &mut Self,
        _: &wl_touch::WlTouch,
        event: wl_touch::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_touch::Event::Down { id, x, y, .. } => {
                log_line(&format!(
                    "WL_CLIENT_INPUT type=touch_down id={id} x={} y={}",
                    x as i32, y as i32
                ));
            }
            wl_touch::Event::Up { id, .. } => {
                log_line(&format!("WL_CLIENT_INPUT type=touch_up id={id}"));
            }
            wl_touch::Event::Motion { id, x, y, .. } => {
                log_line(&format!(
                    "WL_CLIENT_INPUT type=touch_motion id={id} x={} y={}",
                    x as i32, y as i32
                ));
            }
            _ => {}
        }
    }
}

fn main() {
    unsafe {
        libc::signal(libc::SIGTERM, on_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGINT, on_signal as *const () as libc::sighandler_t);
    }

    let width = env_i32("CARACAL_DEMO_W", 320, 1);
    let height = env_i32("CARACAL_DEMO_H", 240, 1);
    let max_frames = env_i32("CARACAL_DEMO_MAX_FRAMES", 60, 5) as u32;

    let conn = match Connection::connect_to_env() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("test_wl_client: connect_to_env failed: {e}");
            std::process::exit(1);
        }
    };

    let mut state = ClientState {
        compositor: None,
        shm: None,
        wm_base: None,
        seat: None,
        keyboard: None,
        pointer: None,
        touch: None,
        surface: None,
        xdg_surface: None,
        xdg_toplevel: None,
        frame_cb: None,
        width,
        height,
        pending_w: width,
        pending_h: height,
        has_pending_resize: false,
        configured: false,
        waiting_frame: false,
        force_redraw: false,
        frame_num: 0,
        max_frames,
    };

    let mut event_queue = conn.new_event_queue::<ClientState>();
    let qh = event_queue.handle();
    let display = conn.display();
    let _registry = display.get_registry(&qh, ());

    if event_queue.roundtrip(&mut state).is_err() || event_queue.roundtrip(&mut state).is_err() {
        eprintln!("test_wl_client: initial roundtrip failed");
        std::process::exit(1);
    }

    let (Some(compositor), Some(_shm), Some(wm_base)) = (
        state.compositor.as_ref(),
        state.shm.as_ref(),
        state.wm_base.as_ref(),
    ) else {
        eprintln!("test_wl_client: missing required Wayland globals");
        std::process::exit(1);
    };

    let surface = compositor.create_surface(&qh, ());
    let xdg_surface = wm_base.get_xdg_surface(&surface, &qh, ());
    let xdg_toplevel = xdg_surface.get_toplevel(&qh, ());
    xdg_toplevel.set_title("Caracal Demo".to_string());

    // Initial empty commit triggers compositor configure.
    surface.commit();
    let _ = conn.flush();

    state.surface = Some(surface);
    state.xdg_surface = Some(xdg_surface);
    state.xdg_toplevel = Some(xdg_toplevel);

    while !STOP.load(Ordering::Relaxed) {
        if event_queue.dispatch_pending(&mut state).is_err() {
            break;
        }
        if let Err(wayland_client::backend::WaylandError::Io(e)) = conn.flush() {
            if e.kind() != io::ErrorKind::WouldBlock {
                break;
            }
        }
        let Some(guard) = conn.prepare_read() else {
            continue;
        };
        let mut pfd = libc::pollfd {
            fd: guard.connection_fd().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let rc = unsafe { libc::poll(&mut pfd, 1, 100) };
        if rc > 0 {
            match guard.read() {
                Ok(_) => {
                    if event_queue.dispatch_pending(&mut state).is_err() {
                        break;
                    }
                }
                Err(wayland_client::backend::WaylandError::Io(e))
                    if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(_) => break,
            }
        } else if rc == 0 {
            drop(guard);
        } else {
            drop(guard);
            let e = io::Error::last_os_error().raw_os_error().unwrap_or(0);
            if e != libc::EINTR {
                break;
            }
        }
    }

    drop(state.frame_cb.take());
    if let Some(tl) = state.xdg_toplevel.take() {
        tl.destroy();
    }
    if let Some(xs) = state.xdg_surface.take() {
        xs.destroy();
    }
    if let Some(s) = state.surface.take() {
        s.destroy();
    }
    let _ = conn.flush();
}
