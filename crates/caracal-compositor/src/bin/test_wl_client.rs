use caracal_proto::{
    as_bytes, from_bytes_copy, recv_with_fds, GpuReq, GpuResp, CARACAL_DMABUF_MOD_VENDOR,
    GPU_FLAG_DAMAGE_RECT, GPU_FLAG_EXPORT_TOKEN, GPU_FLAG_RELEASE_TOKEN, GPU_FLAG_RETURN_FENCE,
    GPU_OP_CONTEXT_INIT, GPU_OP_EXECBUFFER, GPU_OP_EXPORT_AHB, GPU_OP_EXPORT_BLOB,
    GPU_OP_RESOURCE_CREATE_3D, GPU_OP_RESOURCE_UNREF, GPU_STATUS_OK, MAGIC_GPU, PROTO_VERSION,
};
use std::io::{self, Write};
use std::mem::{size_of, zeroed};
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::path::Path;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use wayland_client::protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_pointer, wl_registry, wl_seat, wl_shm,
    wl_shm_pool, wl_surface, wl_touch,
};
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum};
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_buffer_params_v1, zwp_linux_dmabuf_v1,
};
use wayland_protocols::wp::pointer_constraints::zv1::client::{
    zwp_locked_pointer_v1, zwp_pointer_constraints_v1,
};
use wayland_protocols::wp::relative_pointer::zv1::client::{
    zwp_relative_pointer_manager_v1, zwp_relative_pointer_v1,
};
use wayland_protocols::xdg::shell::client::{
    xdg_popup, xdg_positioner, xdg_surface, xdg_toplevel, xdg_wm_base,
};

const DRM_FORMAT_ABGR8888: u32 = 0x3432_4241;
const ZC_SLOTS: usize = 3;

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

struct ZcSlot {
    res_id: u64,
    token: u64,
    fd: OwnedFd,
    pixels: *mut u32,
    size: usize,
    in_use: bool,
    initialized: bool,
    prev_bar_x: i32,
}

unsafe impl Send for ZcSlot {}
unsafe impl Sync for ZcSlot {}

impl Drop for ZcSlot {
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

struct ZcContext {
    gpu_sock: RawFd,
    ctx_id: u64,
    width: i32,
    height: i32,
    generation: u64,
    slots: Vec<ZcSlot>,
}

impl ZcContext {
    fn connect_and_init(width: i32, height: i32) -> Result<Self, String> {
        let caps_dir = std::env::var("CARACAL_CAPS_DIR")
            .unwrap_or_else(|_| String::from("/run/caracal-host/caps"));
        let sock_path = Path::new(&caps_dir).join("gpu.sock");
        let gpu_sock = connect_unix_sock(&sock_path)?;

        let ctx_req = GpuReq {
            magic: MAGIC_GPU,
            version: PROTO_VERSION,
            opcode: GPU_OP_CONTEXT_INIT,
            ..Default::default()
        };
        let (ctx_resp, _) = gpu_rpc(gpu_sock, &ctx_req, &[])?;
        if ctx_resp.status != GPU_STATUS_OK || ctx_resp.value0 == 0 {
            unsafe { libc::close(gpu_sock) };
            return Err(format!("CONTEXT_INIT failed: status={}", ctx_resp.status));
        }
        let ctx_id = ctx_resp.value0;
        let mut ctx = Self {
            gpu_sock,
            ctx_id,
            width,
            height,
            generation: 0,
            slots: Vec::with_capacity(ZC_SLOTS),
        };
        ctx.alloc_slots(width, height)?;
        Ok(ctx)
    }

    fn clear_slots(&mut self) {
        for slot in self.slots.drain(..) {
            let rel = GpuReq {
                magic: MAGIC_GPU,
                version: PROTO_VERSION,
                opcode: GPU_OP_EXPORT_AHB,
                flags: GPU_FLAG_RELEASE_TOKEN,
                ctx_id: self.ctx_id,
                arg0: slot.token,
                ..Default::default()
            };
            let _ = gpu_rpc(self.gpu_sock, &rel, &[]);
            let unref = GpuReq {
                magic: MAGIC_GPU,
                version: PROTO_VERSION,
                opcode: GPU_OP_RESOURCE_UNREF,
                ctx_id: self.ctx_id,
                res_id: slot.res_id,
                ..Default::default()
            };
            let _ = gpu_rpc(self.gpu_sock, &unref, &[]);
        }
    }

    fn alloc_slots(&mut self, width: i32, height: i32) -> Result<(), String> {
        self.clear_slots();
        self.generation = self.generation.wrapping_add(1);
        self.width = width;
        self.height = height;
        let size = (width as usize) * (height as usize) * 4;
        for _ in 0..ZC_SLOTS {
            let c3d = GpuReq {
                magic: MAGIC_GPU,
                version: PROTO_VERSION,
                opcode: GPU_OP_RESOURCE_CREATE_3D,
                ctx_id: self.ctx_id,
                arg0: width as u64,
                arg1: height as u64,
                arg2: size as u64,
                ..Default::default()
            };
            let (r3d, _) = gpu_rpc(self.gpu_sock, &c3d, &[])?;
            if r3d.status != GPU_STATUS_OK || r3d.value0 == 0 {
                return Err(format!("RESOURCE_CREATE_3D failed: status={}", r3d.status));
            }
            let res_id = r3d.value0;

            let exp_tok = GpuReq {
                magic: MAGIC_GPU,
                version: PROTO_VERSION,
                opcode: GPU_OP_EXPORT_AHB,
                flags: GPU_FLAG_EXPORT_TOKEN,
                ctx_id: self.ctx_id,
                res_id,
                ..Default::default()
            };
            let (rtok, _) = gpu_rpc(self.gpu_sock, &exp_tok, &[])?;
            if rtok.status != GPU_STATUS_OK || rtok.value0 == 0 {
                return Err(format!(
                    "EXPORT_AHB(EXPORT_TOKEN) failed: status={}",
                    rtok.status
                ));
            }
            let token = rtok.value0;

            let exp_blob = GpuReq {
                magic: MAGIC_GPU,
                version: PROTO_VERSION,
                opcode: GPU_OP_EXPORT_BLOB,
                ctx_id: self.ctx_id,
                res_id,
                ..Default::default()
            };
            let (rblob, fd_opt) = gpu_rpc(self.gpu_sock, &exp_blob, &[])?;
            let Some(raw_fd) = fd_opt.filter(|&f| f >= 0) else {
                return Err(format!(
                    "EXPORT_BLOB returned no fd: status={}",
                    rblob.status
                ));
            };
            let fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };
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
                return Err(String::from("mmap exported blob failed"));
            }
            self.slots.push(ZcSlot {
                res_id,
                token,
                fd,
                pixels: ptr.cast::<u32>(),
                size,
                in_use: false,
                initialized: false,
                prev_bar_x: 0,
            });
        }
        let tokens: Vec<String> = self.slots.iter().map(|s| s.token.to_string()).collect();
        log_line(&format!(
            "WL_CLIENT_ZERO_COPY_READY tokens=[{}] w={width} h={height}",
            tokens.join(",")
        ));
        Ok(())
    }

    fn sync_slot(
        &self,
        slot_idx: usize,
        damage: Option<(u32, u32, u32, u32)>,
    ) -> Result<(), String> {
        let res_id = self.slots[slot_idx].res_id;
        let (flags, arg0, arg1) = if let Some((x, y, w, h)) = damage {
            (
                GPU_FLAG_DAMAGE_RECT | GPU_FLAG_RETURN_FENCE,
                u64::from(x) | (u64::from(y) << 32),
                u64::from(w) | (u64::from(h) << 32),
            )
        } else {
            (GPU_FLAG_RETURN_FENCE, 0, 0)
        };
        let exec = GpuReq {
            magic: MAGIC_GPU,
            version: PROTO_VERSION,
            opcode: GPU_OP_EXECBUFFER,
            flags,
            ctx_id: self.ctx_id,
            res_id,
            arg0,
            arg1,
            ..Default::default()
        };
        let (r, fence_fd) = gpu_rpc(self.gpu_sock, &exec, &[])?;
        if let Some(fd) = fence_fd {
            if fd >= 0 {
                unsafe { libc::close(fd) };
            }
        }
        if r.status != GPU_STATUS_OK {
            return Err(format!("EXECBUFFER failed: status={}", r.status));
        }
        Ok(())
    }
}

impl Drop for ZcContext {
    fn drop(&mut self) {
        self.clear_slots();
        if self.gpu_sock >= 0 {
            unsafe { libc::close(self.gpu_sock) };
            self.gpu_sock = -1;
        }
    }
}

fn connect_unix_sock(path: &Path) -> Result<RawFd, String> {
    use std::os::unix::ffi::OsStrExt;
    let bytes = path.as_os_str().as_bytes();
    let mut addr: libc::sockaddr_un = unsafe { zeroed() };
    if bytes.is_empty() || bytes.len() >= addr.sun_path.len() {
        return Err(format!("socket path too long: {}", path.display()));
    }
    addr.sun_family = libc::AF_UNIX as _;
    unsafe {
        ptr::copy_nonoverlapping(
            bytes.as_ptr(),
            addr.sun_path.as_mut_ptr().cast::<u8>(),
            bytes.len(),
        );
    }
    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(format!(
            "socket() failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    let len = (size_of::<libc::sa_family_t>() + bytes.len() + 1) as libc::socklen_t;
    if unsafe { libc::connect(fd, (&addr as *const libc::sockaddr_un).cast(), len) } != 0 {
        let err = std::io::Error::last_os_error();
        unsafe { libc::close(fd) };
        return Err(format!("connect({}) failed: {err}", path.display()));
    }
    Ok(fd)
}

fn gpu_rpc(sock: RawFd, req: &GpuReq, payload: &[u8]) -> Result<(GpuResp, Option<RawFd>), String> {
    let mut full = *req;
    full.magic = MAGIC_GPU;
    full.version = PROTO_VERSION;
    full.payload_len = payload.len() as u32;
    let hdr = as_bytes(&full);
    let mut off = 0;
    while off < hdr.len() {
        let n = unsafe {
            libc::send(
                sock,
                hdr[off..].as_ptr().cast(),
                hdr.len() - off,
                libc::MSG_NOSIGNAL,
            )
        };
        if n <= 0 {
            return Err(String::from("gpu send failed"));
        }
        off += n as usize;
    }
    off = 0;
    while off < payload.len() {
        let n = unsafe {
            libc::send(
                sock,
                payload[off..].as_ptr().cast(),
                payload.len() - off,
                libc::MSG_NOSIGNAL,
            )
        };
        if n <= 0 {
            return Err(String::from("gpu payload send failed"));
        }
        off += n as usize;
    }
    let mut rbuf = [0u8; size_of::<GpuResp>()];
    let mut roff = 0;
    let mut got_fd: Option<RawFd> = None;
    while roff < rbuf.len() {
        let mut fds = [-1 as RawFd; 4];
        let (n, nfd) = recv_with_fds(sock, &mut rbuf[roff..], &mut fds)
            .map_err(|e| format!("gpu recv_with_fds failed: {e}"))?;
        for &rfd in &fds[..nfd] {
            if got_fd.is_none() && rfd >= 0 {
                got_fd = Some(rfd);
            } else if rfd >= 0 {
                unsafe { libc::close(rfd) };
            }
        }
        if n == 0 {
            if let Some(f) = got_fd {
                unsafe { libc::close(f) };
            }
            return Err(String::from("gpu unexpected EOF"));
        }
        roff += n;
    }
    let resp =
        from_bytes_copy::<GpuResp>(&rbuf).ok_or_else(|| String::from("invalid GpuResp framing"))?;
    let mut rem = resp.payload_len as usize;
    let mut sink = [0u8; 256];
    while rem > 0 {
        let take = rem.min(sink.len());
        let mut fds = [-1 as RawFd; 2];
        let (n, nfd) = recv_with_fds(sock, &mut sink[..take], &mut fds)
            .map_err(|e| format!("gpu drain failed: {e}"))?;
        for &rfd in &fds[..nfd] {
            if rfd >= 0 {
                unsafe { libc::close(rfd) };
            }
        }
        if n == 0 {
            break;
        }
        rem -= n;
    }
    Ok((resp, got_fd))
}

struct ZcBufTag {
    slot_idx: usize,
    generation: u64,
}

struct ClientState {
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    dmabuf: Option<zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1>,
    wm_base: Option<xdg_wm_base::XdgWmBase>,
    seat: Option<wl_seat::WlSeat>,
    ext_globals_seen: u32,
    popup_configured: bool,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    rel_ptr_mgr: Option<zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1>,
    ptr_constraints: Option<zwp_pointer_constraints_v1::ZwpPointerConstraintsV1>,
    rel_ptr: Option<zwp_relative_pointer_v1::ZwpRelativePointerV1>,
    locked_ptr: Option<zwp_locked_pointer_v1::ZwpLockedPointerV1>,
    verify_ptr_lock: bool,
    ptr_lock_tested: bool,
    touch: Option<wl_touch::WlTouch>,

    surface: Option<wl_surface::WlSurface>,
    xdg_surface: Option<xdg_surface::XdgSurface>,
    xdg_toplevel: Option<xdg_toplevel::XdgToplevel>,
    frame_cb: Option<wl_callback::WlCallback>,

    zc: Option<ZcContext>,
    want_zero_copy: bool,
    pending_zc_retry: bool,
    last_submitted_bar_x: Option<i32>,
    last_submitted_dims: (i32, i32),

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
    fn submit_zero_copy_frame(&mut self, qh: &QueueHandle<Self>) -> bool {
        let (Some(dmabuf), Some(surface)) = (self.dmabuf.as_ref(), self.surface.as_ref()) else {
            return false;
        };
        if self.zc.is_none() {
            match ZcContext::connect_and_init(self.width, self.height) {
                Ok(ctx) => self.zc = Some(ctx),
                Err(e) => {
                    eprintln!("test_wl_client: zero-copy disabled, falling back to shm: {e}");
                    self.want_zero_copy = false;
                    return false;
                }
            }
        }
        let zc = self.zc.as_mut().unwrap();
        if zc.width != self.width || zc.height != self.height {
            if let Err(e) = zc.alloc_slots(self.width, self.height) {
                eprintln!("test_wl_client: zero-copy resize failed: {e}");
                self.zc = None;
                self.want_zero_copy = false;
                return false;
            }
        }
        let Some(slot_idx) = zc.slots.iter().position(|s| !s.in_use) else {
            self.pending_zc_retry = true;
            return true;
        };
        let w = self.width;
        let h = self.height;
        let wu = w as usize;
        let frame_idx = self.frame_num;
        let slice =
            unsafe { std::slice::from_raw_parts_mut(zc.slots[slot_idx].pixels, wu * (h as usize)) };
        // ABGR8888 (RGBA byte order): pixel (0,0) = [0x33, 0x22, 0x11, 0xFF] -> 0xFF112233u32 LE.
        let bg: u32 = 0xFF11_2233;
        let bar_w = if w >= 32 { 24 } else { (w / 2).max(1) };
        let span = if w > bar_w { (w - bar_w) as u32 } else { 1 };
        let bar_x = ((frame_idx.wrapping_mul(8)) % span) as i32;
        let y0 = if h > 32 { 16 } else { h / 2 };
        let y1 = if h > 48 { h - 16 } else { h };
        let bar_color = 0xFFFF_CC00u32 ^ ((frame_idx & 0xFF) << 8);

        let was_init = zc.slots[slot_idx].initialized;
        let prev_bar_x = zc.slots[slot_idx].prev_bar_x;
        let slot_dmg = if !was_init {
            slice.fill(bg);
            None
        } else {
            let old_x_end = (prev_bar_x + bar_w).min(w);
            for y in y0..y1 {
                let row_start = (y as usize) * wu;
                for x in prev_bar_x.max(0)..old_x_end {
                    slice[row_start + (x as usize)] = bg;
                }
            }
            let x0 = bar_x.min(prev_bar_x).max(0);
            let x1 = (bar_x + bar_w).max(prev_bar_x + bar_w).min(w);
            Some((
                x0 as u32,
                y0.max(0) as u32,
                (x1 - x0).max(1) as u32,
                (y1 - y0).max(1) as u32,
            ))
        };
        for y in y0..y1 {
            let row_start = (y as usize) * wu;
            let x_end = (bar_x + bar_w).min(w);
            for x in bar_x..x_end {
                slice[row_start + (x as usize)] = bar_color;
            }
        }

        if let Err(e) = zc.sync_slot(slot_idx, slot_dmg) {
            eprintln!("test_wl_client: zero-copy EXECBUFFER failed: {e}");
            self.zc = None;
            self.want_zero_copy = false;
            return false;
        }
        zc.slots[slot_idx].initialized = true;
        zc.slots[slot_idx].prev_bar_x = bar_x;

        let (surf_dmg_x, surf_dmg_y, surf_dmg_w, surf_dmg_h) = if self.last_submitted_dims == (w, h)
        {
            if let Some(last_x) = self.last_submitted_bar_x {
                let x0 = bar_x.min(last_x).max(0);
                let x1 = (bar_x + bar_w).max(last_x + bar_w).min(w);
                (x0, y0, (x1 - x0).max(1), (y1 - y0).max(1))
            } else {
                (0, 0, w, h)
            }
        } else {
            (0, 0, w, h)
        };
        self.last_submitted_dims = (w, h);
        self.last_submitted_bar_x = Some(bar_x);

        let token = zc.slots[slot_idx].token;
        let modifier = CARACAL_DMABUF_MOD_VENDOR | token;
        let raw_fd = zc.slots[slot_idx].fd.as_raw_fd();
        let stride = (w * 4) as u32;
        let params = dmabuf.create_params(qh, ());
        params.add(
            unsafe { BorrowedFd::borrow_raw(raw_fd) },
            0,
            0,
            stride,
            (modifier >> 32) as u32,
            modifier as u32,
        );
        let buffer = params.create_immed(
            w,
            h,
            DRM_FORMAT_ABGR8888,
            zwp_linux_buffer_params_v1::Flags::empty(),
            qh,
            ZcBufTag {
                slot_idx,
                generation: zc.generation,
            },
        );
        params.destroy();
        zc.slots[slot_idx].in_use = true;

        self.force_redraw = false;
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(surf_dmg_x, surf_dmg_y, surf_dmg_w, surf_dmg_h);
        if self.frame_num + 1 < self.max_frames {
            let cb = surface.frame(qh, ());
            self.frame_cb = Some(cb);
            self.waiting_frame = true;
        }
        surface.commit();
        self.frame_num += 1;
        log_line(&format!(
            "WL_CLIENT_FRAME n={} w={w} h={h} zc=1 token={token}",
            self.frame_num
        ));
        true
    }

    fn submit_frame(&mut self, qh: &QueueHandle<Self>) {
        if !self.configured || self.waiting_frame {
            return;
        }
        if self.want_zero_copy && self.dmabuf.is_some() && self.submit_zero_copy_frame(qh) {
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
                "zwp_linux_dmabuf_v1" => {
                    let v = version.min(3);
                    state.dmabuf = Some(reg.bind::<zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1, _, _>(
                        name,
                        v,
                        qh,
                        (),
                    ));
                }
                "xdg_wm_base" => {
                    let v = version.min(3);
                    state.wm_base = Some(reg.bind::<xdg_wm_base::XdgWmBase, _, _>(name, v, qh, ()));
                }
                "wl_seat" => {
                    let v = version.min(5);
                    state.seat = Some(reg.bind::<wl_seat::WlSeat, _, _>(name, v, qh, ()));
                }
                "zxdg_decoration_manager_v1"
                | "wp_viewporter"
                | "wp_fractional_scale_manager_v1"
                | "wp_cursor_shape_manager_v1"
                | "zwp_primary_selection_device_manager_v1"
                | "zwp_relative_pointer_manager_v1"
                | "zwp_pointer_constraints_v1"
                | "xdg_activation_v1" => {
                    state.ext_globals_seen |= match interface.as_str() {
                        "zxdg_decoration_manager_v1" => 1 << 0,
                        "wp_viewporter" => 1 << 1,
                        "wp_fractional_scale_manager_v1" => 1 << 2,
                        "wp_cursor_shape_manager_v1" => 1 << 3,
                        "zwp_primary_selection_device_manager_v1" => 1 << 4,
                        "zwp_relative_pointer_manager_v1" => 1 << 5,
                        "zwp_pointer_constraints_v1" => 1 << 6,
                        "xdg_activation_v1" => 1 << 7,
                        _ => 0,
                    };
                    if interface == "zwp_relative_pointer_manager_v1" {
                        state.rel_ptr_mgr =
                            Some(reg.bind::<zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1, _, _>(
                                name, 1, qh, (),
                            ));
                    } else if interface == "zwp_pointer_constraints_v1" {
                        state.ptr_constraints = Some(
                            reg.bind::<zwp_pointer_constraints_v1::ZwpPointerConstraintsV1, _, _>(
                                name,
                                1,
                                qh,
                                (),
                            ),
                        );
                    }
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

impl Dispatch<zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1, ()> for ClientState {
    fn event(
        _: &mut Self,
        _: &zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
        _: zwp_linux_dmabuf_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1, ()> for ClientState {
    fn event(
        _: &mut Self,
        _: &zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1,
        _: zwp_linux_buffer_params_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_buffer::WlBuffer, ZcBufTag> for ClientState {
    fn event(
        state: &mut Self,
        buffer: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        tag: &ZcBufTag,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            if let Some(zc) = state.zc.as_mut() {
                if zc.generation == tag.generation {
                    if let Some(slot) = zc.slots.get_mut(tag.slot_idx) {
                        slot.in_use = false;
                    }
                }
            }
            buffer.destroy();
            if state.pending_zc_retry && !state.waiting_frame && state.frame_num < state.max_frames
            {
                state.pending_zc_retry = false;
                state.submit_frame(qh);
            }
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

impl Dispatch<xdg_positioner::XdgPositioner, ()> for ClientState {
    fn event(
        _: &mut Self,
        _: &xdg_positioner::XdgPositioner,
        _: xdg_positioner::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<xdg_popup::XdgPopup, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &xdg_popup::XdgPopup,
        event: xdg_popup::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_popup::Event::Configure { .. } = event {
            state.popup_configured = true;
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
        state: &mut Self,
        pointer: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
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
            wl_pointer::Event::Button {
                button,
                state: btn_state,
                ..
            } => {
                let s = match btn_state {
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
                if state.verify_ptr_lock && !state.ptr_lock_tested {
                    if let (Some(rpm), Some(pc), Some(surf)) = (
                        state.rel_ptr_mgr.as_ref(),
                        state.ptr_constraints.as_ref(),
                        state.surface.as_ref(),
                    ) {
                        state.rel_ptr = Some(rpm.get_relative_pointer(pointer, qh, ()));
                        state.locked_ptr = Some(pc.lock_pointer(
                            surf,
                            pointer,
                            None,
                            zwp_pointer_constraints_v1::Lifetime::Persistent,
                            qh,
                            (),
                        ));
                        state.ptr_lock_tested = true;
                    }
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1, ()> for ClientState {
    fn event(
        _: &mut Self,
        _: &zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
        _: zwp_relative_pointer_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zwp_relative_pointer_v1::ZwpRelativePointerV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &zwp_relative_pointer_v1::ZwpRelativePointerV1,
        event: zwp_relative_pointer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_relative_pointer_v1::Event::RelativeMotion { dx, dy, .. } = event {
            log_line(&format!("WL_CLIENT_REL_MOTION dx={dx:.2} dy={dy:.2}"));
            if let Some(lp) = state.locked_ptr.take() {
                lp.destroy();
            }
        }
    }
}

impl Dispatch<zwp_pointer_constraints_v1::ZwpPointerConstraintsV1, ()> for ClientState {
    fn event(
        _: &mut Self,
        _: &zwp_pointer_constraints_v1::ZwpPointerConstraintsV1,
        _: zwp_pointer_constraints_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zwp_locked_pointer_v1::ZwpLockedPointerV1, ()> for ClientState {
    fn event(
        _: &mut Self,
        _: &zwp_locked_pointer_v1::ZwpLockedPointerV1,
        event: zwp_locked_pointer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_locked_pointer_v1::Event::Locked => log_line("WL_CLIENT_PTR_LOCKED"),
            zwp_locked_pointer_v1::Event::Unlocked => log_line("WL_CLIENT_PTR_UNLOCKED"),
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
    let want_zero_copy = std::env::var("CARACAL_DEMO_ZERO_COPY")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);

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
        dmabuf: None,
        wm_base: None,
        seat: None,
        ext_globals_seen: 0,
        popup_configured: false,
        keyboard: None,
        pointer: None,
        rel_ptr_mgr: None,
        ptr_constraints: None,
        rel_ptr: None,
        locked_ptr: None,
        verify_ptr_lock: std::env::var("CARACAL_DEMO_VERIFY_PTR_LOCK").is_ok_and(|v| v == "1"),
        ptr_lock_tested: false,
        touch: None,
        surface: None,
        xdg_surface: None,
        xdg_toplevel: None,
        frame_cb: None,
        zc: None,
        want_zero_copy,
        pending_zc_retry: false,
        last_submitted_bar_x: None,
        last_submitted_dims: (0, 0),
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
    log_line(&format!(
        "WL_CLIENT_EXT_GLOBALS count={}",
        state.ext_globals_seen.count_ones()
    ));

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

    if std::env::var("CARACAL_DEMO_VERIFY_EXT").is_ok_and(|v| v == "1") {
        let pos = wm_base.create_positioner(&qh, ());
        pos.set_size(64, 48);
        pos.set_anchor_rect(10, 10, 20, 20);
        let p_surf = compositor.create_surface(&qh, ());
        let p_xs = wm_base.get_xdg_surface(&p_surf, &qh, ());
        let popup = p_xs.get_popup(Some(&xdg_surface), &pos, &qh, ());
        p_surf.commit();
        let _ = event_queue.roundtrip(&mut state);
        log_line(&format!(
            "WL_CLIENT_POPUP_CHECK configured={} ext={}",
            state.popup_configured,
            state.ext_globals_seen.count_ones()
        ));
        popup.destroy();
        p_xs.destroy();
        p_surf.destroy();
        pos.destroy();
        let _ = conn.flush();
    }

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
