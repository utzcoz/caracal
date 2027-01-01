macro_rules! safe_eprintln {
    ($($arg:tt)*) => {{
        let mut __err = ::std::io::stderr().lock();
        let _ = ::std::io::Write::write_fmt(&mut __err, ::std::format_args!($($arg)*));
        let _ = ::std::io::Write::write_all(&mut __err, b"\n");
    }};
}

mod clipboard;
mod ime;
mod keymap;
mod protocols;
mod quirks;
mod tablet;
mod xwayland;

use caracal_proto::{
    as_bytes, from_bytes_copy, recv_with_fds, recv_with_fds_nonblock, trailer_offset,
    trailer_write_lock, trailer_write_unlock, validate_hdr, validate_present_meta,
    CtrlDisplayMetrics, CtrlWindowCreate, CtrlWindowId, CtrlWindowResize, InputMsg, MsgHdr,
    PresentDamage, PresentFrame, PresentGpuRef, PresentHello, PresentMeta, PresentRelease,
    PresentTrailer, CARACAL_DMABUF_MOD_MASK, CARACAL_DMABUF_MOD_VENDOR, CARACAL_DMABUF_TOKEN_MASK,
    CTRL_CLIPBOARD_SET, CTRL_DISPLAY_METRICS, CTRL_DND_DROP, CTRL_DND_OUT, CTRL_IME_COMMIT,
    CTRL_IME_DELETE_SURROUNDING, CTRL_IME_PREEDIT, CTRL_MAX_CLIP_BYTES, CTRL_WINDOW_ACTIVATE,
    CTRL_WINDOW_CREATE, CTRL_WINDOW_DESTROY, CTRL_WINDOW_RESIZE, CTRL_WINDOW_TITLE,
    INPUT_AXIS_DEFER_FRAME, INPUT_AXIS_FIXED256, INPUT_BTN_TAP, INPUT_KEY, INPUT_KEY_HAS_MODS,
    INPUT_PTR_AXIS, INPUT_PTR_BUTTON, INPUT_PTR_LEAVE, INPUT_PTR_MOTION, INPUT_PTR_REL_MOTION,
    INPUT_READY, INPUT_TABLET_BUTTON, INPUT_TABLET_DOWN, INPUT_TABLET_MOTION,
    INPUT_TABLET_PROXIMITY_IN, INPUT_TABLET_PROXIMITY_OUT, INPUT_TABLET_UP, INPUT_TOUCH_CANCEL,
    INPUT_TOUCH_DOWN, INPUT_TOUCH_FRAME, INPUT_TOUCH_MOTION, INPUT_TOUCH_UP, MAGIC_CTRL, MAGIC_GPU,
    MAGIC_INPUT, MAGIC_META, MAGIC_TRLR, POINTER_LOCK_CONFINED, POINTER_LOCK_LOCKED, PRESENT_ACK,
    PRESENT_FMT_AHB_ZERO_COPY, PRESENT_FMT_BGRA_PASSTHROUGH, PRESENT_FMT_SLOT_DAMAGE,
    PRESENT_FMT_SWAPCHAIN, PRESENT_FRAME_BGRA, PRESENT_FRAME_GPU_RES, PRESENT_FRAME_HAS_DAMAGE,
    PRESENT_FRAME_MAGIC, PRESENT_FRAME_OPAQUE, PRESENT_HELLO_SWAPCHAIN, PRESENT_RELEASE_MAGIC,
    PRESENT_REL_HAS_FENCE, PRESENT_REL_UNUSABLE, PRESENT_SWAPCHAIN_SLOTS, PROTO_VERSION,
};
use clipboard::{ClipboardState, PendingReadKind};
use ime::ImeState;
use keymap::{create_keymap_memfd, KeyboardModState};
use std::collections::HashMap;
use std::ffi::CString;
use std::io;
use std::mem::{size_of, zeroed};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tablet::{create_tablet_global, handle_tablet_input, TabletState};
use xwayland::{XwaylandManager, XwmEvent};

use protocols::{
    compute_popup_rect, create_extension_globals, BoundRelativePointer, PositionerState,
    PrimarySelectionState,
};
use wayland_protocols::wp::fractional_scale::v1::server::wp_fractional_scale_v1;
use wayland_protocols::wp::linux_dmabuf::zv1::server::{
    zwp_linux_buffer_params_v1, zwp_linux_dmabuf_v1,
};
use wayland_protocols::wp::text_input::zv3::server::zwp_text_input_manager_v3;
use wayland_protocols::xdg::shell::server::{
    xdg_popup, xdg_positioner, xdg_surface, xdg_toplevel, xdg_wm_base,
};
use wayland_server::backend::{ClientData, ClientId, DisconnectReason, ObjectId};
use wayland_server::protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_data_device_manager, wl_keyboard, wl_output,
    wl_pointer, wl_region, wl_seat, wl_shm, wl_shm_pool, wl_subcompositor, wl_subsurface,
    wl_surface, wl_touch,
};
use wayland_server::{
    Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, ListeningSocket, New,
    Resource, WEnum,
};

const TAP_RELEASE_MS: u64 = 80;
const RX_BUF_CAP: usize = (CTRL_MAX_CLIP_BYTES as usize) + 64 * 1024;
const TITLE_MAX: usize = 128;

static SIG_PIPE_WR: AtomicI32 = AtomicI32::new(-1);

extern "C" fn on_signal(_sig: libc::c_int) {
    let fd = SIG_PIPE_WR.load(Ordering::Relaxed);
    if fd >= 0 {
        let b: u8 = 1;
        unsafe {
            let _ = libc::write(fd, (&b as *const u8).cast(), 1);
        }
    }
}

fn last_errno() -> i32 {
    io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EIO)
}

fn env_or(key: &str, default: &str) -> String {
    match std::env::var(key) {
        Ok(v) if !v.is_empty() => v,
        _ => default.to_string(),
    }
}

fn set_nonblock(fd: RawFd) {
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL, 0);
        if flags >= 0 {
            let _ = libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
        }
    }
}

fn connect_unix_sock(dir: &str, name: &str) -> Option<RawFd> {
    let path = format!("{dir}/{name}");
    let bytes = path.as_bytes();
    let mut addr: libc::sockaddr_un = unsafe { zeroed() };
    if bytes.len() >= addr.sun_path.len() {
        return None;
    }
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (i, &b) in bytes.iter().enumerate() {
        addr.sun_path[i] = b as libc::c_char;
    }
    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return None;
    }
    let rc = unsafe {
        libc::connect(
            fd,
            (&addr as *const libc::sockaddr_un).cast(),
            size_of::<libc::sockaddr_un>() as libc::socklen_t,
        )
    };
    if rc != 0 {
        unsafe { libc::close(fd) };
        return None;
    }
    Some(fd)
}

fn send_all_blocking(fd: RawFd, data: &[u8]) -> Result<(), ()> {
    if fd < 0 {
        return Err(());
    }
    let mut sent = 0usize;
    while sent < data.len() {
        let rc = unsafe {
            libc::send(
                fd,
                data[sent..].as_ptr().cast(),
                data.len() - sent,
                libc::MSG_NOSIGNAL,
            )
        };
        if rc < 0 {
            let e = last_errno();
            if e == libc::EINTR {
                continue;
            }
            if e == libc::EAGAIN || e == libc::EWOULDBLOCK {
                std::thread::sleep(Duration::from_millis(1));
                continue;
            }
            return Err(());
        }
        if rc == 0 {
            return Err(());
        }
        sent += rc as usize;
    }
    Ok(())
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
struct DamageRect {
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
}

impl DamageRect {
    fn full(w: u32, h: u32) -> Self {
        Self {
            x0: 0,
            y0: 0,
            x1: w,
            y1: h,
        }
    }

    fn is_empty(&self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }

    fn width(&self) -> u32 {
        self.x1.saturating_sub(self.x0)
    }

    fn height(&self) -> u32 {
        self.y1.saturating_sub(self.y0)
    }

    fn union(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        Self {
            x0: self.x0.min(other.x0),
            y0: self.y0.min(other.y0),
            x1: self.x1.max(other.x1),
            y1: self.y1.max(other.y1),
        }
    }

    fn clamp(self, w: u32, h: u32) -> Self {
        let x0 = self.x0.min(w);
        let y0 = self.y0.min(h);
        let x1 = self.x1.min(w).max(x0);
        let y1 = self.y1.min(h).max(y0);
        Self { x0, y0, x1, y1 }
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    fn from_i32_rect(
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        scale: i32,
        crop_x: u32,
        crop_y: u32,
        eff_w: u32,
        eff_h: u32,
    ) -> Self {
        if w <= 0 || h <= 0 {
            return Self::default();
        }
        let mut raw = None;
        accum_raw_damage(&mut raw, x, y, w, h);
        raw.map_or_else(Self::default, |r| {
            raw_damage_to_rect(r, scale, crop_x, crop_y, eff_w, eff_h)
        })
    }
}

fn accum_raw_damage(dst: &mut Option<(i64, i64, i64, i64)>, x: i32, y: i32, w: i32, h: i32) {
    if w <= 0 || h <= 0 {
        return;
    }
    let nx0 = i64::from(x);
    let ny0 = i64::from(y);
    let nx1 = nx0.saturating_add(i64::from(w));
    let ny1 = ny0.saturating_add(i64::from(h));
    *dst = Some(match *dst {
        Some((ox0, oy0, ox1, oy1)) => (ox0.min(nx0), oy0.min(ny0), ox1.max(nx1), oy1.max(ny1)),
        None => (nx0, ny0, nx1, ny1),
    });
}

fn raw_damage_to_rect(
    raw: (i64, i64, i64, i64),
    scale: i32,
    crop_x: u32,
    crop_y: u32,
    eff_w: u32,
    eff_h: u32,
) -> DamageRect {
    if eff_w == 0 || eff_h == 0 {
        return DamageRect::default();
    }
    let s = i64::from(scale.max(1));
    let bx0 = raw.0.saturating_mul(s);
    let by0 = raw.1.saturating_mul(s);
    let bx1 = raw.2.saturating_mul(s);
    let by1 = raw.3.saturating_mul(s);
    let cx = i64::from(crop_x);
    let cy = i64::from(crop_y);
    let ew = i64::from(eff_w);
    let eh = i64::from(eff_h);
    let rx0 = bx0.saturating_sub(cx).clamp(0, ew) as u32;
    let ry0 = by0.saturating_sub(cy).clamp(0, eh) as u32;
    let rx1 = bx1.saturating_sub(cx).clamp(0, ew) as u32;
    let ry1 = by1.saturating_sub(cy).clamp(0, eh) as u32;
    if rx0 >= rx1 || ry0 >= ry1 {
        DamageRect::default()
    } else {
        DamageRect {
            x0: rx0,
            y0: ry0,
            x1: rx1,
            y1: ry1,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn raw_surface_damage_to_rect(
    raw: (i64, i64, i64, i64),
    scale: i32,
    buf_w: u32,
    buf_h: u32,
    viewport_dst: Option<(u32, u32)>,
    crop_x: u32,
    crop_y: u32,
    eff_w: u32,
    eff_h: u32,
) -> DamageRect {
    if eff_w == 0 || eff_h == 0 {
        return DamageRect::default();
    }
    let Some((dst_w, dst_h)) = viewport_dst.filter(|&(dw, dh)| dw > 0 && dh > 0) else {
        return raw_damage_to_rect(raw, scale, crop_x, crop_y, eff_w, eff_h);
    };
    if buf_w == 0 || buf_h == 0 {
        return raw_damage_to_rect(raw, scale, crop_x, crop_y, eff_w, eff_h);
    }
    let sx = f64::from(buf_w) / f64::from(dst_w);
    let sy = f64::from(buf_h) / f64::from(dst_h);
    let bx0 = (raw.0 as f64 * sx).floor() as i64;
    let by0 = (raw.1 as f64 * sy).floor() as i64;
    let bx1 = (raw.2 as f64 * sx).ceil() as i64;
    let by1 = (raw.3 as f64 * sy).ceil() as i64;
    let cx = i64::from(crop_x);
    let cy = i64::from(crop_y);
    let ew = i64::from(eff_w);
    let eh = i64::from(eff_h);
    let rx0 = bx0.saturating_sub(cx).clamp(0, ew) as u32;
    let ry0 = by0.saturating_sub(cy).clamp(0, eh) as u32;
    let rx1 = bx1.saturating_sub(cx).clamp(0, ew) as u32;
    let ry1 = by1.saturating_sub(cy).clamp(0, eh) as u32;
    if rx0 >= rx1 || ry0 >= ry1 {
        DamageRect::default()
    } else {
        DamageRect {
            x0: rx0,
            y0: ry0,
            x1: rx1,
            y1: ry1,
        }
    }
}

fn plan_slot_update(
    slot_initialized: bool,
    slot_last_fmt: u16,
    slot_dirty: Option<DamageRect>,
    fmt_flags: u16,
    copy_w: u32,
    copy_h: u32,
    unpresented: Option<DamageRect>,
) -> (DamageRect, DamageRect) {
    if !slot_initialized || slot_last_fmt != fmt_flags {
        let full = DamageRect::full(copy_w, copy_h);
        (full, full)
    } else {
        let copy_rect = slot_dirty.unwrap_or_default().clamp(copy_w, copy_h);
        let frame_dmg = unpresented
            .unwrap_or_else(|| DamageRect::full(copy_w, copy_h))
            .clamp(copy_w, copy_h);
        (copy_rect, frame_dmg)
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum ShmPixelFormat {
    Bgra, // Argb8888 (little-endian bytes [B, G, R, A])
    Bgrx, // Xrgb8888 (little-endian bytes [B, G, R, X])
    Rgba, // Abgr8888 (little-endian bytes [R, G, B, A])
    Rgbx, // Xbgr8888 (little-endian bytes [R, G, B, X])
}

fn shm_frame_flags(fmt: ShmPixelFormat, passthrough_bgra: bool) -> u16 {
    let raw_copy = match fmt {
        ShmPixelFormat::Rgba => true,
        ShmPixelFormat::Rgbx | ShmPixelFormat::Bgra | ShmPixelFormat::Bgrx => passthrough_bgra,
    };
    if !raw_copy {
        return 0;
    }
    (if matches!(fmt, ShmPixelFormat::Bgra | ShmPixelFormat::Bgrx) {
        PRESENT_FRAME_BGRA
    } else {
        0
    }) | (if matches!(fmt, ShmPixelFormat::Bgrx | ShmPixelFormat::Rgbx) {
        PRESENT_FRAME_OPAQUE
    } else {
        0
    })
}

fn write_gpu_ref_trailer(
    dst_ptr: *mut u8,
    dst_len: usize,
    tr_off: usize,
    gpu_ref: &PresentGpuRef,
    damage: Option<&PresentDamage>,
) -> Option<u16> {
    if dst_ptr.is_null() || tr_off.saturating_add(size_of::<PresentGpuRef>()) > dst_len {
        return None;
    }
    unsafe {
        ptr::copy_nonoverlapping(
            as_bytes(gpu_ref).as_ptr(),
            dst_ptr.add(tr_off),
            size_of::<PresentGpuRef>(),
        );
    }
    let mut flags = PRESENT_FRAME_GPU_RES | (gpu_ref.flags as u16 & PRESENT_FRAME_OPAQUE);
    if let Some(dmg) = damage {
        let dmg_off = tr_off.saturating_add(size_of::<PresentGpuRef>());
        if dmg_off.saturating_add(size_of::<PresentDamage>()) <= dst_len {
            unsafe {
                ptr::copy_nonoverlapping(
                    as_bytes(dmg).as_ptr(),
                    dst_ptr.add(dmg_off),
                    size_of::<PresentDamage>(),
                );
            }
            flags |= PRESENT_FRAME_HAS_DAMAGE;
        }
    }
    Some(flags)
}

#[allow(clippy::too_many_arguments)]
fn copy_shm_rect(
    src: &[u8],
    src_stride: usize,
    dst: &mut [u8],
    dst_stride: usize,
    x0: usize,
    y0: usize,
    w: usize,
    h: usize,
    fmt: ShmPixelFormat,
    passthrough_bgra: bool,
) -> u16 {
    let fmt_flags = if matches!(fmt, ShmPixelFormat::Bgra | ShmPixelFormat::Bgrx) {
        PRESENT_FRAME_BGRA
    } else {
        0
    } | if matches!(fmt, ShmPixelFormat::Bgrx | ShmPixelFormat::Rgbx) {
        PRESENT_FRAME_OPAQUE
    } else {
        0
    };
    let raw_copy = match fmt {
        ShmPixelFormat::Rgba => true,
        ShmPixelFormat::Rgbx | ShmPixelFormat::Bgra | ShmPixelFormat::Bgrx => passthrough_bgra,
    };
    if w == 0 || h == 0 {
        return if raw_copy { fmt_flags } else { 0 };
    }
    let row_bytes = w * 4;
    let x_byte = x0 * 4;
    let contiguous = x0 == 0 && src_stride == dst_stride && row_bytes == src_stride;
    if raw_copy {
        if contiguous {
            let start = y0 * src_stride;
            let len = h * src_stride;
            dst[start..start + len].copy_from_slice(&src[start..start + len]);
        } else {
            for y in y0..(y0 + h) {
                let s_off = y * src_stride + x_byte;
                let d_off = y * dst_stride + x_byte;
                dst[d_off..d_off + row_bytes].copy_from_slice(&src[s_off..s_off + row_bytes]);
            }
        }
        return fmt_flags;
    }

    if fmt == ShmPixelFormat::Rgbx {
        if contiguous {
            let start = y0 * src_stride;
            let len = h * src_stride;
            let (schunks, _) = src[start..start + len].as_chunks::<4>();
            let (dchunks, _) = dst[start..start + len].as_chunks_mut::<4>();
            for (sp, dp) in schunks.iter().zip(dchunks.iter_mut()) {
                *dp = (u32::from_le_bytes(*sp) | 0xFF00_0000).to_le_bytes();
            }
        } else {
            for y in y0..(y0 + h) {
                let srow = &src[y * src_stride + x_byte..y * src_stride + x_byte + row_bytes];
                let drow = &mut dst[y * dst_stride + x_byte..y * dst_stride + x_byte + row_bytes];
                let (schunks, _) = srow.as_chunks::<4>();
                let (dchunks, _) = drow.as_chunks_mut::<4>();
                for (sp, dp) in schunks.iter().zip(dchunks.iter_mut()) {
                    *dp = (u32::from_le_bytes(*sp) | 0xFF00_0000).to_le_bytes();
                }
            }
        }
        return 0;
    }

    let force_opaque = fmt == ShmPixelFormat::Bgrx;
    if force_opaque {
        if contiguous {
            let start = y0 * src_stride;
            let len = h * src_stride;
            let (schunks, _) = src[start..start + len].as_chunks::<4>();
            let (dchunks, _) = dst[start..start + len].as_chunks_mut::<4>();
            for (sp, dp) in schunks.iter().zip(dchunks.iter_mut()) {
                let px = u32::from_le_bytes(*sp);
                let out = (px & 0xFF00_FF00)
                    | ((px & 0x00FF_0000) >> 16)
                    | ((px & 0x0000_00FF) << 16)
                    | 0xFF00_0000;
                *dp = out.to_le_bytes();
            }
        } else {
            for y in y0..(y0 + h) {
                let srow = &src[y * src_stride + x_byte..y * src_stride + x_byte + row_bytes];
                let drow = &mut dst[y * dst_stride + x_byte..y * dst_stride + x_byte + row_bytes];
                let (schunks, _) = srow.as_chunks::<4>();
                let (dchunks, _) = drow.as_chunks_mut::<4>();
                for (sp, dp) in schunks.iter().zip(dchunks.iter_mut()) {
                    let px = u32::from_le_bytes(*sp);
                    let out = (px & 0xFF00_FF00)
                        | ((px & 0x00FF_0000) >> 16)
                        | ((px & 0x0000_00FF) << 16)
                        | 0xFF00_0000;
                    *dp = out.to_le_bytes();
                }
            }
        }
    } else if contiguous {
        let start = y0 * src_stride;
        let len = h * src_stride;
        let (schunks, _) = src[start..start + len].as_chunks::<4>();
        let (dchunks, _) = dst[start..start + len].as_chunks_mut::<4>();
        for (sp, dp) in schunks.iter().zip(dchunks.iter_mut()) {
            let px = u32::from_le_bytes(*sp);
            let out = (px & 0xFF00_FF00) | ((px & 0x00FF_0000) >> 16) | ((px & 0x0000_00FF) << 16);
            *dp = out.to_le_bytes();
        }
    } else {
        for y in y0..(y0 + h) {
            let srow = &src[y * src_stride + x_byte..y * src_stride + x_byte + row_bytes];
            let drow = &mut dst[y * dst_stride + x_byte..y * dst_stride + x_byte + row_bytes];
            let (schunks, _) = srow.as_chunks::<4>();
            let (dchunks, _) = drow.as_chunks_mut::<4>();
            for (sp, dp) in schunks.iter().zip(dchunks.iter_mut()) {
                let px = u32::from_le_bytes(*sp);
                let out =
                    (px & 0xFF00_FF00) | ((px & 0x00FF_0000) >> 16) | ((px & 0x0000_00FF) << 16);
                *dp = out.to_le_bytes();
            }
        }
    }
    0
}

#[cfg(test)]
fn convert_bgra_to_rgba(
    src: &[u8],
    src_stride: usize,
    dst: &mut [u8],
    dst_stride: usize,
    w: usize,
    h: usize,
    force_opaque: bool,
) {
    let fmt = if force_opaque {
        ShmPixelFormat::Bgrx
    } else {
        ShmPixelFormat::Bgra
    };
    let _ = copy_shm_rect(src, src_stride, dst, dst_stride, 0, 0, w, h, fmt, false);
}

/// Premultiplied Porter-Duff source-over composite of `src` onto `dst` with clipping.
#[allow(clippy::too_many_arguments)]
fn composite_rgba_over(
    dst: &mut [u8],
    dst_w: u32,
    dst_h: u32,
    src: &[u8],
    src_w: u32,
    src_h: u32,
    offset_x: i32,
    offset_y: i32,
) {
    if dst_w == 0 || dst_h == 0 || src_w == 0 || src_h == 0 {
        return;
    }
    let dw = dst_w as i64;
    let dh = dst_h as i64;
    let sw = src_w as i64;
    let sh = src_h as i64;
    let dst_stride = (dst_w as usize) * 4;
    let src_stride = (src_w as usize) * 4;
    if dst.len() < dst_stride * (dst_h as usize) || src.len() < src_stride * (src_h as usize) {
        return;
    }

    let ox = i64::from(offset_x);
    let oy = i64::from(offset_y);
    let sy_start = (-oy).clamp(0, sh) as usize;
    let sy_end = (dh - oy).clamp(0, sh) as usize;
    let sx_start = (-ox).clamp(0, sw) as usize;
    let sx_end = (dw - ox).clamp(0, sw) as usize;
    if sy_start >= sy_end || sx_start >= sx_end {
        return;
    }
    let span = sx_end - sx_start;
    let dx_start = (sx_start as i64 + ox) as usize;

    for sy in sy_start..sy_end {
        let dy = (sy as i64 + oy) as usize;
        let srow = &src[sy * src_stride + sx_start * 4..sy * src_stride + (sx_start + span) * 4];
        let drow =
            &mut dst[dy * dst_stride + dx_start * 4..dy * dst_stride + (dx_start + span) * 4];
        let (schunks, _) = srow.as_chunks::<4>();
        let (dchunks, _) = drow.as_chunks_mut::<4>();
        for (sp, dp) in schunks.iter().zip(dchunks.iter_mut()) {
            let sa = sp[3];
            if sa == 0 {
                continue;
            }
            if sa == 255 {
                *dp = *sp;
            } else {
                let inv = u32::from(255 - sa);
                for c in 0..4 {
                    let s = u32::from(sp[c]);
                    let d = u32::from(dp[c]);
                    let t = d * inv + 128;
                    dp[c] = (s + ((t + (t >> 8)) >> 8)).min(255) as u8;
                }
            }
        }
    }
}

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &[u8] {
    if s.len() <= max_bytes {
        return s.as_bytes();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s.as_bytes()[..end]
}

struct CompClientData;

impl ClientData for CompClientData {
    fn initialized(&self, _client_id: ClientId) {}
    fn disconnected(&self, _client_id: ClientId, _reason: DisconnectReason) {}
}

struct ShmPoolData {
    fd: OwnedFd,
    map: *mut u8,
    len: usize,
}

unsafe impl Send for ShmPoolData {}
unsafe impl Sync for ShmPoolData {}

impl ShmPoolData {
    fn new(fd: OwnedFd, size: i32) -> Result<Self, ()> {
        if size <= 0 {
            return Err(());
        }
        let len = size as usize;
        let ptr = unsafe {
            libc::mmap(
                ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_SHARED,
                fd.as_raw_fd(),
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(());
        }
        Ok(Self {
            fd,
            map: ptr.cast::<u8>(),
            len,
        })
    }

    fn resize(&mut self, new_size: i32) -> Result<(), ()> {
        if new_size <= 0 || (new_size as usize) < self.len {
            return Err(());
        }
        let new_len = new_size as usize;
        if new_len == self.len {
            return Ok(());
        }
        let ptr = unsafe {
            libc::mmap(
                ptr::null_mut(),
                new_len,
                libc::PROT_READ,
                libc::MAP_SHARED,
                self.fd.as_raw_fd(),
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(());
        }
        unsafe {
            libc::munmap(self.map.cast(), self.len);
        }
        self.map = ptr.cast::<u8>();
        self.len = new_len;
        Ok(())
    }
}

impl Drop for ShmPoolData {
    fn drop(&mut self) {
        if !self.map.is_null() && self.len > 0 {
            unsafe {
                libc::munmap(self.map.cast(), self.len);
            }
            self.map = ptr::null_mut();
            self.len = 0;
        }
    }
}

struct ShmBufferData {
    pool: Arc<Mutex<ShmPoolData>>,
    offset: usize,
    width: u32,
    height: u32,
    stride: usize,
    fmt: ShmPixelFormat,
}

const DRM_FORMAT_ARGB8888: u32 = 0x3432_5241;
const DRM_FORMAT_XRGB8888: u32 = 0x3432_5258;
const DRM_FORMAT_ABGR8888: u32 = 0x3432_4241;
const DRM_FORMAT_XBGR8888: u32 = 0x3432_4258;
const DRM_FORMAT_MOD_LINEAR: u64 = 0;
const DRM_FORMAT_MOD_INVALID: u64 = 0x00FF_FFFF_FFFF_FFFF;

fn extract_caracal_ahb_token(modifier: u64) -> Option<u64> {
    if (modifier & CARACAL_DMABUF_MOD_MASK) == CARACAL_DMABUF_MOD_VENDOR {
        let token = modifier & CARACAL_DMABUF_TOKEN_MASK;
        if token != 0 {
            return Some(token);
        }
    }
    None
}

fn drm_format_to_shm(fmt: u32) -> Option<ShmPixelFormat> {
    match fmt {
        DRM_FORMAT_ARGB8888 => Some(ShmPixelFormat::Bgra),
        DRM_FORMAT_XRGB8888 => Some(ShmPixelFormat::Bgrx),
        DRM_FORMAT_ABGR8888 => Some(ShmPixelFormat::Rgba),
        DRM_FORMAT_XBGR8888 => Some(ShmPixelFormat::Rgbx),
        _ => None,
    }
}

struct DmabufBufferData {
    fd: RawFd,
    offset: usize,
    width: u32,
    height: u32,
    stride: usize,
    drm_format: u32,
    shm_fmt: ShmPixelFormat,
    ahb_token: u64,
    map: *mut u8,
    map_len: usize,
}

unsafe impl Send for DmabufBufferData {}
unsafe impl Sync for DmabufBufferData {}

impl DmabufBufferData {
    fn from_plane(
        plane: DmabufPlane,
        width: u32,
        height: u32,
        drm_format: u32,
        shm_fmt: ShmPixelFormat,
    ) -> Result<Self, ()> {
        let ahb_token = extract_caracal_ahb_token(plane.modifier).unwrap_or(0);
        if ahb_token != 0 {
            // Zero-copy Caracal AHB token buffer: never mmap and do not retain the fd.
            drop(plane.fd);
            return Ok(Self {
                fd: -1,
                offset: plane.offset as usize,
                width,
                height,
                stride: plane.stride as usize,
                drm_format,
                shm_fmt,
                ahb_token,
                map: ptr::null_mut(),
                map_len: 0,
            });
        }
        let off_u = plane.offset as usize;
        let stride_u = plane.stride as usize;
        let min_end = stride_u
            .checked_mul((height as usize).saturating_sub(1))
            .and_then(|v| v.checked_add((width as usize).checked_mul(4)?))
            .and_then(|v| v.checked_add(off_u))
            .ok_or(())?;
        let raw_fd = plane.fd.as_raw_fd();
        let mut st: libc::stat = unsafe { zeroed() };
        let map_len = if unsafe { libc::fstat(raw_fd, &mut st) } == 0 && st.st_size > 0 {
            st.st_size as usize
        } else {
            min_end
        };
        if map_len < min_end {
            return Err(());
        }
        let mapped = unsafe {
            libc::mmap(
                ptr::null_mut(),
                map_len,
                libc::PROT_READ,
                libc::MAP_SHARED,
                raw_fd,
                0,
            )
        };
        if mapped == libc::MAP_FAILED {
            return Err(());
        }
        let kept_fd = plane.fd.as_raw_fd();
        std::mem::forget(plane.fd);
        Ok(Self {
            fd: kept_fd,
            offset: off_u,
            width,
            height,
            stride: stride_u,
            drm_format,
            shm_fmt,
            ahb_token: 0,
            map: mapped.cast::<u8>(),
            map_len,
        })
    }
}

impl Drop for DmabufBufferData {
    fn drop(&mut self) {
        if !self.map.is_null() && self.map_len > 0 {
            unsafe { libc::munmap(self.map.cast(), self.map_len) };
            self.map = ptr::null_mut();
            self.map_len = 0;
        }
        if self.fd >= 0 {
            unsafe { libc::close(self.fd) };
            self.fd = -1;
        }
    }
}

struct DmabufPlane {
    fd: OwnedFd,
    offset: u32,
    stride: u32,
    modifier: u64,
}

#[derive(Default)]
struct DmabufParamsState {
    plane0: Option<DmabufPlane>,
    used: bool,
}

enum RetainedPayload {
    Shm(Arc<ShmBufferData>),
    Dmabuf(Arc<DmabufBufferData>),
}

struct RetainedSwapBuffer {
    buffer: wl_buffer::WlBuffer,
    payload: RetainedPayload,
    cx: u32,
    cy: u32,
    eff_w: u32,
    eff_h: u32,
}

struct SeatKeyboard {
    obj_id: ObjectId,
    client_id: ClientId,
    resource: wl_keyboard::WlKeyboard,
}

struct SeatPointer {
    obj_id: ObjectId,
    client_id: ClientId,
    resource: wl_pointer::WlPointer,
}

struct SeatTouch {
    obj_id: ObjectId,
    client_id: ClientId,
    resource: wl_touch::WlTouch,
}

struct TapTimer {
    deadline: Instant,
    win_id: u64,
    button: u32,
}

struct SwapSlot {
    map: *mut u8,
    size: usize,
    in_flight: bool,
    initialized: bool,
    dirty: Option<DamageRect>,
    last_fmt_flags: u16,
    bound_buffer: Option<wl_buffer::WlBuffer>,
}

impl SwapSlot {
    fn empty() -> Self {
        Self {
            map: ptr::null_mut(),
            size: 0,
            in_flight: false,
            initialized: false,
            dirty: None,
            last_fmt_flags: 0,
            bound_buffer: None,
        }
    }

    fn unmap(&mut self) {
        if let Some(buf) = self.bound_buffer.take() {
            buf.release();
        }
        if !self.map.is_null() && self.size > 0 {
            unsafe { libc::munmap(self.map.cast(), self.size) };
            self.map = ptr::null_mut();
            self.size = 0;
        }
        self.in_flight = false;
        self.initialized = false;
        self.dirty = None;
        self.last_fmt_flags = 0;
    }
}

struct WindowState {
    client_id: ClientId,
    surface: wl_surface::WlSurface,
    xdg_surface: Option<xdg_surface::XdgSurface>,
    xdg_toplevel: Option<xdg_toplevel::XdgToplevel>,
    xdg_popup: Option<xdg_popup::XdgPopup>,
    is_xwayland_surface: bool,
    is_subsurface: bool,
    is_popup: bool,
    popup_grab: bool,
    is_cursor: bool,
    toplevel_parent: Option<u64>,
    app_id: String,
    is_maximized: bool,
    is_fullscreen: bool,
    viewport_dst: Option<(u32, u32)>,
    fractional_scales: Vec<wp_fractional_scale_v1::WpFractionalScaleV1>,

    // Subsurface tree & retained base RGBA buffer for compositing.
    parent_win_id: Option<u64>,
    subsurfaces: Vec<u64>,
    sub_x: i32,
    sub_y: i32,
    base_rgba: Vec<u8>,
    base_w: u32,
    base_h: u32,

    pending_buffer: Option<Option<wl_buffer::WlBuffer>>,
    pending_surface_damage: Option<(i64, i64, i64, i64)>,
    pending_buffer_damage: Option<(i64, i64, i64, i64)>,
    pending_damage_seen: bool,
    pending_callbacks: Vec<wl_callback::WlCallback>,
    active_callbacks: Vec<wl_callback::WlCallback>,

    token: u64,
    title: String,
    initial_configure_sent: bool,
    created: bool,
    destroyed_sent: bool,

    width: u32,
    height: u32,
    buffer_scale: i32,
    pending_geom: Option<(i32, i32, i32, i32)>,
    geom: Option<(i32, i32, i32, i32)>,
    resize_retries: u8,

    // Present plane (single-MEMFD or 3-slot swapchain)
    present_fd: RawFd,
    meta_buf: [u8; size_of::<PresentMeta>()],
    meta_got: usize,
    pending_fds: Vec<RawFd>,
    present_ready: bool,
    meta: PresentMeta,
    present_map: *mut u8,
    trailer: *mut PresentTrailer,
    swapchain_mode: bool,
    swapchain_fallback: bool,
    host_supports_bgra: bool,
    host_supports_slot_damage: bool,
    host_supports_ahb_zero_copy: bool,
    swap_slots: [SwapSlot; PRESENT_SWAPCHAIN_SLOTS as usize],
    next_slot: usize,
    release_buf: [u8; size_of::<PresentRelease>()],
    release_got: usize,
    pending_rel_fence: Option<RawFd>,
    retained_swap_buf: Option<RetainedSwapBuffer>,
    memfd_initialized: bool,
    last_crop: (u32, u32, u32, u32),
    unpresented_damage: Option<DamageRect>,
    damage_seq: u32,

    // Staging buffer when commit arrives before present.sock handshake completes
    // or while all 3 swapchain slots are in flight.
    staging_rgba: Vec<u8>,
    staging_w: u32,
    staging_h: u32,
    staging_stride: usize,
    has_staged_frame: bool,
}

impl WindowState {
    fn new(client_id: ClientId, surface: wl_surface::WlSurface) -> Self {
        Self {
            client_id,
            surface,
            xdg_surface: None,
            xdg_toplevel: None,
            xdg_popup: None,
            is_xwayland_surface: false,
            is_subsurface: false,
            is_popup: false,
            popup_grab: false,
            is_cursor: false,
            toplevel_parent: None,
            app_id: String::new(),
            is_maximized: false,
            is_fullscreen: false,
            viewport_dst: None,
            fractional_scales: Vec::new(),
            parent_win_id: None,
            subsurfaces: Vec::new(),
            sub_x: 0,
            sub_y: 0,
            base_rgba: Vec::new(),
            base_w: 0,
            base_h: 0,
            pending_buffer: None,
            pending_surface_damage: None,
            pending_buffer_damage: None,
            pending_damage_seen: false,
            pending_callbacks: Vec::new(),
            active_callbacks: Vec::new(),
            token: 0,
            title: String::new(),
            initial_configure_sent: false,
            created: false,
            destroyed_sent: false,
            width: 0,
            height: 0,
            buffer_scale: 1,
            pending_geom: None,
            geom: None,
            resize_retries: 0,
            present_fd: -1,
            meta_buf: [0u8; size_of::<PresentMeta>()],
            meta_got: 0,
            pending_fds: Vec::new(),
            present_ready: false,
            meta: PresentMeta::default(),
            present_map: ptr::null_mut(),
            trailer: ptr::null_mut(),
            swapchain_mode: false,
            swapchain_fallback: false,
            host_supports_bgra: false,
            host_supports_slot_damage: false,
            host_supports_ahb_zero_copy: false,
            swap_slots: [SwapSlot::empty(), SwapSlot::empty(), SwapSlot::empty()],
            next_slot: 0,
            release_buf: [0u8; size_of::<PresentRelease>()],
            release_got: 0,
            pending_rel_fence: None,
            retained_swap_buf: None,
            memfd_initialized: false,
            last_crop: (0, 0, 0, 0),
            unpresented_damage: None,
            damage_seq: 0,
            staging_rgba: Vec::new(),
            staging_w: 0,
            staging_h: 0,
            staging_stride: 0,
            has_staged_frame: false,
        }
    }

    fn is_presentable(&self, eff_w: u32, eff_h: u32) -> bool {
        is_surface_presentable(
            self.xdg_toplevel.is_some(),
            self.xdg_surface.is_some(),
            self.is_xwayland_surface,
            self.is_subsurface,
            self.is_cursor,
            eff_w,
            eff_h,
        )
    }

    fn close_present(&mut self) {
        if self.present_fd >= 0 {
            unsafe { libc::close(self.present_fd) };
            self.present_fd = -1;
        }
        for fd in self.pending_fds.drain(..) {
            if fd >= 0 {
                unsafe { libc::close(fd) };
            }
        }
        if !self.present_map.is_null() && self.meta.size > 0 {
            unsafe { libc::munmap(self.present_map.cast(), self.meta.size as usize) };
            self.present_map = ptr::null_mut();
        }
        for slot in &mut self.swap_slots {
            slot.unmap();
        }
        self.trailer = ptr::null_mut();
        self.present_ready = false;
        self.swapchain_mode = false;
        self.host_supports_bgra = false;
        self.host_supports_slot_damage = false;
        self.host_supports_ahb_zero_copy = false;
        self.meta_got = 0;
        self.release_got = 0;
        if let Some(fd) = self.pending_rel_fence.take() {
            if fd >= 0 {
                unsafe { libc::close(fd) };
            }
        }
        self.next_slot = 0;
        self.memfd_initialized = false;
        self.last_crop = (0, 0, 0, 0);
        self.unpresented_damage = None;
        self.damage_seq = 0;
        self.release_retained_swap_buf();
    }

    fn record_damage(&mut self, rect: DamageRect) {
        if rect.is_empty() {
            return;
        }
        for slot in &mut self.swap_slots {
            slot.dirty = Some(match slot.dirty {
                Some(prev) => prev.union(rect),
                None => rect,
            });
        }
        self.unpresented_damage = Some(match self.unpresented_damage {
            Some(prev) => prev.union(rect),
            None => rect,
        });
    }

    fn compute_commit_damage(
        &mut self,
        buf_w: u32,
        buf_h: u32,
        cx: u32,
        cy: u32,
        eff_w: u32,
        eff_h: u32,
    ) -> DamageRect {
        let surf_raw = self.pending_surface_damage.take();
        let buf_raw = self.pending_buffer_damage.take();
        let seen = std::mem::replace(&mut self.pending_damage_seen, false);
        let crop_changed = self.last_crop != (cx, cy, eff_w, eff_h);
        self.last_crop = (cx, cy, eff_w, eff_h);
        if !seen || !self.created || crop_changed {
            return DamageRect::full(eff_w, eff_h);
        }
        let mut rect = DamageRect::default();
        if let Some(sr) = surf_raw {
            rect = rect.union(raw_surface_damage_to_rect(
                sr,
                self.buffer_scale,
                buf_w,
                buf_h,
                self.viewport_dst,
                cx,
                cy,
                eff_w,
                eff_h,
            ));
        }
        if let Some(br) = buf_raw {
            rect = rect.union(raw_damage_to_rect(br, 1, cx, cy, eff_w, eff_h));
        }
        rect
    }

    fn write_slot_damage_trailer(&mut self, slot: usize, dmg: DamageRect) -> u16 {
        if !self.host_supports_slot_damage {
            return 0;
        }
        let tr_off = trailer_offset(self.meta.stride_bytes, self.meta.height);
        let dst_ptr = self.swap_slots[slot].map;
        let dst_len = self.swap_slots[slot].size;
        if dst_ptr.is_null() || tr_off.saturating_add(size_of::<PresentDamage>()) > dst_len {
            return 0;
        }
        self.damage_seq = self.damage_seq.wrapping_add(1).max(1);
        let trailer = PresentDamage {
            magic: MAGIC_TRLR,
            seq: self.damage_seq,
            x: dmg.x0,
            y: dmg.y0,
            width: dmg.width(),
            height: dmg.height(),
            reserved: [0; 2],
        };
        unsafe {
            ptr::copy_nonoverlapping(
                as_bytes(&trailer).as_ptr(),
                dst_ptr.add(tr_off),
                size_of::<PresentDamage>(),
            );
        }
        PRESENT_FRAME_HAS_DAMAGE
    }

    fn present_dmabuf_zero_copy(
        &mut self,
        slot: usize,
        buffer: wl_buffer::WlBuffer,
        dmabuf: &DmabufBufferData,
        eff_w: u32,
        eff_h: u32,
        commit_damage: DamageRect,
    ) -> bool {
        if !self.host_supports_ahb_zero_copy || dmabuf.ahb_token == 0 {
            buffer.release();
            return false;
        }
        let tr_off = trailer_offset(self.meta.stride_bytes, self.meta.height);
        let dst_ptr = self.swap_slots[slot].map;
        let dst_len = self.swap_slots[slot].size;
        if dst_ptr.is_null() || tr_off.saturating_add(size_of::<PresentGpuRef>()) > dst_len {
            buffer.release();
            return false;
        }
        let opaque_flag = if matches!(dmabuf.shm_fmt, ShmPixelFormat::Bgrx | ShmPixelFormat::Rgbx) {
            PRESENT_FRAME_OPAQUE
        } else {
            0
        };
        let gpu_ref = PresentGpuRef {
            magic: MAGIC_GPU,
            flags: u32::from(opaque_flag),
            ahb_token: dmabuf.ahb_token,
            width: dmabuf.width.min(eff_w.max(1)),
            height: dmabuf.height.min(eff_h.max(1)),
            format: dmabuf.drm_format,
            stride: (dmabuf.stride / 4) as u32,
        };
        let dmg_trailer = if self.host_supports_slot_damage
            && !commit_damage.is_empty()
            && tr_off.saturating_add(size_of::<PresentGpuRef>() + size_of::<PresentDamage>())
                <= dst_len
        {
            let clamped = commit_damage.clamp(gpu_ref.width, gpu_ref.height);
            if !clamped.is_empty() {
                self.damage_seq = self.damage_seq.wrapping_add(1).max(1);
                Some(PresentDamage {
                    magic: MAGIC_TRLR,
                    seq: self.damage_seq,
                    x: clamped.x0,
                    y: clamped.y0,
                    width: clamped.width(),
                    height: clamped.height(),
                    reserved: [0; 2],
                })
            } else {
                None
            }
        } else {
            None
        };
        let Some(frame_flags) =
            write_gpu_ref_trailer(dst_ptr, dst_len, tr_off, &gpu_ref, dmg_trailer.as_ref())
        else {
            buffer.release();
            return false;
        };
        if self.send_present_frame(slot, frame_flags) {
            if let Some(old) = self.swap_slots[slot].bound_buffer.replace(buffer) {
                old.release();
            }
            // Mark slot uninitialized so any subsequent SHM frame does a full copy.
            self.swap_slots[slot].initialized = false;
            self.swap_slots[slot].dirty = None;
            true
        } else {
            buffer.release();
            false
        }
    }

    fn release_retained_swap_buf(&mut self) {
        if let Some(ret) = self.retained_swap_buf.take() {
            ret.buffer.release();
        }
    }

    fn fire_active_callbacks(&mut self, time_ms: u32) {
        for cb in self.active_callbacks.drain(..) {
            cb.done(time_ms);
        }
    }

    fn acquire_free_swap_slot(&mut self) -> Option<usize> {
        let count = self.swap_slots.len();
        for offset in 0..count {
            let idx = (self.next_slot + offset) % count;
            if !self.swap_slots[idx].map.is_null() && !self.swap_slots[idx].in_flight {
                return Some(idx);
            }
        }
        None
    }

    fn send_present_frame(&mut self, slot: usize, flags: u16) -> bool {
        if self.present_fd < 0 {
            return false;
        }
        let pkt = PresentFrame {
            magic: PRESENT_FRAME_MAGIC,
            slot: slot as u8,
            flags,
        };
        let bytes = as_bytes(&pkt);
        let rc = unsafe {
            libc::send(
                self.present_fd,
                bytes.as_ptr().cast(),
                bytes.len(),
                libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
            )
        };
        if rc == bytes.len() as isize {
            self.swap_slots[slot].in_flight = true;
            self.next_slot = (slot + 1) % self.swap_slots.len();
            true
        } else {
            safe_eprintln!("caracal-compositor: send PresentFrame failed (rc={rc})");
            false
        }
    }

    fn present_rgba_to_shm(&mut self, rgba: &[u8], src_stride: usize, src_w: u32, src_h: u32) {
        if !self.present_ready {
            return;
        }
        if self.swapchain_mode {
            let Some(slot) = self.acquire_free_swap_slot() else {
                // All 3 slots in flight; re-stage latest frame.
                let dst_stride = (src_w as usize) * 4;
                let needed = dst_stride * (src_h as usize);
                if self.staging_rgba.len() < needed {
                    self.staging_rgba.resize(needed, 0);
                }
                for y in 0..(src_h as usize) {
                    let s = &rgba[y * src_stride..y * src_stride + dst_stride];
                    let d = &mut self.staging_rgba[y * dst_stride..y * dst_stride + dst_stride];
                    d.copy_from_slice(s);
                }
                self.staging_w = src_w;
                self.staging_h = src_h;
                self.staging_stride = dst_stride;
                self.has_staged_frame = true;
                return;
            };
            let copy_w = src_w.min(self.meta.width);
            let copy_h = src_h.min(self.meta.height);
            let dst_stride = self.meta.stride_bytes as usize;
            let row_bytes = (copy_w as usize) * 4;
            let dst_ptr = self.swap_slots[slot].map;
            let dst_len = self.swap_slots[slot].size;
            if dst_ptr.is_null() || dst_stride * (copy_h as usize) > dst_len {
                return;
            }
            let full = DamageRect::full(copy_w, copy_h);
            self.record_damage(full);
            unsafe {
                if src_stride == dst_stride && row_bytes == src_stride {
                    ptr::copy_nonoverlapping(rgba.as_ptr(), dst_ptr, row_bytes * (copy_h as usize));
                } else {
                    for y in 0..(copy_h as usize) {
                        ptr::copy_nonoverlapping(
                            rgba.as_ptr().add(y * src_stride),
                            dst_ptr.add(y * dst_stride),
                            row_bytes,
                        );
                    }
                }
            }
            self.swap_slots[slot].initialized = true;
            self.swap_slots[slot].dirty = None;
            self.swap_slots[slot].last_fmt_flags = 0;
            self.unpresented_damage = None;
            let dmg_flag = self.write_slot_damage_trailer(slot, full);
            let _ = self.send_present_frame(slot, dmg_flag);
            return;
        }

        if self.present_map.is_null() || self.trailer.is_null() {
            return;
        }
        let copy_w = src_w.min(self.meta.width);
        let copy_h = src_h.min(self.meta.height);
        let dst_stride = self.meta.stride_bytes as usize;
        let row_bytes = (copy_w as usize) * 4;

        unsafe {
            let _ = trailer_write_lock(self.trailer);
            if src_stride == dst_stride && row_bytes == src_stride {
                ptr::copy_nonoverlapping(
                    rgba.as_ptr(),
                    self.present_map,
                    row_bytes * (copy_h as usize),
                );
            } else {
                for y in 0..(copy_h as usize) {
                    let dst_ptr = self.present_map.add(y * dst_stride);
                    let src_ptr = rgba.as_ptr().add(y * src_stride);
                    ptr::copy_nonoverlapping(src_ptr, dst_ptr, row_bytes);
                }
            }
            (*self.trailer).magic = MAGIC_TRLR;
            (*self.trailer).content_width = copy_w;
            (*self.trailer).content_height = copy_h;
            let seq = core::sync::atomic::AtomicU32::from_ptr(ptr::addr_of_mut!(
                (*self.trailer).compositor_seq
            ));
            seq.fetch_add(1, Ordering::Release);
            trailer_write_unlock(self.trailer);
        }

        if self.present_fd >= 0 {
            let ack = PRESENT_ACK;
            unsafe {
                let _ = libc::send(
                    self.present_fd,
                    (&ack as *const u8).cast(),
                    1,
                    libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
                );
            }
        }
    }

    fn stage_shm_frame(
        &mut self,
        src: &[u8],
        src_stride: usize,
        w: u32,
        h: u32,
        fmt: ShmPixelFormat,
    ) {
        let dst_stride = (w as usize) * 4;
        let needed = dst_stride * (h as usize);
        if self.staging_rgba.len() < needed {
            self.staging_rgba.resize(needed, 0);
        }
        let _ = copy_shm_rect(
            src,
            src_stride,
            &mut self.staging_rgba[..needed],
            dst_stride,
            0,
            0,
            w as usize,
            h as usize,
            fmt,
            false,
        );
        self.staging_w = w;
        self.staging_h = h;
        self.staging_stride = dst_stride;
        self.has_staged_frame = true;
    }

    fn flush_staged_frame(&mut self) {
        if self.has_staged_frame && !self.staging_rgba.is_empty() && self.present_ready {
            let staged = std::mem::take(&mut self.staging_rgba);
            let (sw, sh, ss) = (self.staging_w, self.staging_h, self.staging_stride);
            self.has_staged_frame = false;
            self.present_rgba_to_shm(&staged, ss, sw, sh);
            // Retain allocation only if no newer frame was re-staged during flush.
            if !self.has_staged_frame {
                self.staging_rgba = staged;
            }
        }
    }
}

impl Drop for WindowState {
    fn drop(&mut self) {
        self.close_present();
    }
}

fn scale_xwayland_dimensions(w: u32, h: u32, scale_fixed16: u32) -> (u32, u32) {
    if scale_fixed16 <= 65_536 {
        return (w.max(1), h.max(1));
    }
    let sw = ((u64::from(w) * u64::from(scale_fixed16) + 32_768) / 65_536)
        .clamp(1, u64::from(u32::MAX)) as u32;
    let sh = ((u64::from(h) * u64::from(scale_fixed16) + 32_768) / 65_536)
        .clamp(1, u64::from(u32::MAX)) as u32;
    (sw, sh)
}

fn is_surface_presentable(
    has_xdg_toplevel: bool,
    has_xdg_surface: bool,
    is_xwayland_surface: bool,
    is_subsurface: bool,
    is_cursor: bool,
    eff_w: u32,
    eff_h: u32,
) -> bool {
    has_xdg_toplevel
        || (is_xwayland_surface
            && !is_subsurface
            && !is_cursor
            && !has_xdg_surface
            && eff_w >= 32
            && eff_h >= 32)
}

fn encode_toplevel_states(w: i32, h: i32, is_maximized: bool, is_fullscreen: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(12);
    if w > 0 && h > 0 {
        if is_fullscreen {
            out.extend_from_slice(&(xdg_toplevel::State::Fullscreen as u32).to_le_bytes());
        } else {
            let _ = is_maximized;
            out.extend_from_slice(&(xdg_toplevel::State::Maximized as u32).to_le_bytes());
        }
    }
    out.extend_from_slice(&(xdg_toplevel::State::Activated as u32).to_le_bytes());
    out
}

fn empty_commit_actions(
    initial_configure_sent: bool,
    has_toplevel: bool,
    present_ready: bool,
    created: bool,
) -> (bool, bool) {
    let send_init_cfg = !initial_configure_sent && has_toplevel;
    let fire_callbacks = present_ready || !created;
    (send_init_cfg, fire_callbacks)
}

fn compute_crop_rect(
    buf_w: u32,
    buf_h: u32,
    geom: Option<(i32, i32, i32, i32)>,
    scale: i32,
    viewport_dst: Option<(u32, u32)>,
) -> (u32, u32, u32, u32) {
    let Some((gx, gy, gw, gh)) = geom else {
        return (0, 0, buf_w, buf_h);
    };
    if gw <= 0 || gh <= 0 || buf_w == 0 || buf_h == 0 {
        return (0, 0, buf_w, buf_h);
    }
    let (cx, cy, cw, ch) =
        if let Some((dst_w, dst_h)) = viewport_dst.filter(|&(dw, dh)| dw > 0 && dh > 0) {
            let sx = f64::from(buf_w) / f64::from(dst_w);
            let sy = f64::from(buf_h) / f64::from(dst_h);
            let cx = (f64::from(gx) * sx).round().clamp(0.0, f64::from(buf_w)) as u32;
            let cy = (f64::from(gy) * sy).round().clamp(0.0, f64::from(buf_h)) as u32;
            let max_w = buf_w.saturating_sub(cx);
            let max_h = buf_h.saturating_sub(cy);
            let cw = (f64::from(gw) * sx).round().clamp(0.0, f64::from(max_w)) as u32;
            let ch = (f64::from(gh) * sy).round().clamp(0.0, f64::from(max_h)) as u32;
            (cx, cy, cw, ch)
        } else {
            let s = scale.max(1) as i64;
            let cx = ((gx as i64) * s).clamp(0, buf_w as i64) as u32;
            let cy = ((gy as i64) * s).clamp(0, buf_h as i64) as u32;
            let max_w = buf_w.saturating_sub(cx);
            let max_h = buf_h.saturating_sub(cy);
            let cw = ((gw as i64) * s).clamp(0, max_w as i64) as u32;
            let ch = ((gh as i64) * s).clamp(0, max_h as i64) as u32;
            (cx, cy, cw, ch)
        };
    if cw == 0 || ch == 0 {
        (0, 0, buf_w, buf_h)
    } else {
        (cx, cy, cw, ch)
    }
}

fn send_output_metrics(out: &wl_output::WlOutput, m: &CtrlDisplayMetrics, include_identity: bool) {
    let w = m.width.max(1) as i32;
    let h = m.height.max(1) as i32;
    let dpi = if m.dpi > 0 { m.dpi as f64 } else { 96.0 };
    let phys_w_mm = ((m.width as f64) * 25.4 / dpi).round().max(1.0) as i32;
    let phys_h_mm = ((m.height as f64) * 25.4 / dpi).round().max(1.0) as i32;
    let refresh_mhz = if m.refresh_mhz > 0 {
        m.refresh_mhz as i32
    } else {
        60_000
    };
    let scale_factor = if m.scale_fixed16 > 0 {
        ((m.scale_fixed16 as f64) / 65536.0).round().max(1.0) as i32
    } else {
        1
    };

    out.geometry(
        0,
        0,
        phys_w_mm,
        phys_h_mm,
        wl_output::Subpixel::Unknown,
        "Caracal".to_string(),
        "Virtual Display".to_string(),
        wl_output::Transform::Normal,
    );
    out.mode(
        wl_output::Mode::Current | wl_output::Mode::Preferred,
        w,
        h,
        refresh_mhz,
    );
    if out.version() >= 2 {
        out.scale(scale_factor);
    }
    if include_identity && out.version() >= 4 {
        out.name(format!("CARACAL-{}", m.display_id));
        out.description("Caracal Virtual Display".to_string());
    }
    if out.version() >= 2 {
        out.done();
    }
}

struct PendingReleaseFence {
    fd: RawFd,
    buffer: wl_buffer::WlBuffer,
    deadline: Instant,
}

pub struct CompState {
    dh: DisplayHandle,
    start: Instant,
    host_dir: String,
    use_swapchain: bool,
    ctrl_fd: RawFd,
    input_fd: RawFd,
    ctrl_rx: Vec<u8>,
    input_rx: Vec<u8>,
    serial: u32,
    next_win_id: u64,
    next_token: u64,

    display_metrics: CtrlDisplayMetrics,
    outputs: Vec<wl_output::WlOutput>,

    windows: HashMap<u64, WindowState>,
    window_order: Vec<u64>,

    keyboards: Vec<SeatKeyboard>,
    pointers: Vec<SeatPointer>,
    touches: Vec<SeatTouch>,
    tap_timers: Vec<TapTimer>,

    clipboard: ClipboardState,
    primary_selection: PrimarySelectionState,
    relative_pointers: Vec<BoundRelativePointer>,
    locked_pointers: Vec<protocols::BoundLockedPointer>,
    confined_pointers: Vec<protocols::BoundConfinedPointer>,
    active_popup_grabs: Vec<u64>,
    ime: ImeState,
    tablet: TabletState,
    xwayland: XwaylandManager,

    focused_win: Option<u64>,
    input_ready_sent_for_focus: bool,
    kb_mods: KeyboardModState,
    ptr_entered: bool,
    ptr_target_win: Option<u64>,
    ptr_x: i32,
    ptr_y: i32,

    composite_canvas: Vec<u8>,
    pending_release_fences: Vec<PendingReleaseFence>,

    stop: bool,
}

impl CompState {
    fn defer_or_release_buffer(&mut self, buffer: wl_buffer::WlBuffer, fence_opt: Option<RawFd>) {
        if let Some(fd) = fence_opt.filter(|&f| f >= 0) {
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            let rc = unsafe { libc::poll(&mut pfd, 1, 0) };
            if rc > 0 {
                unsafe { libc::close(fd) };
                buffer.release();
                return;
            }
            self.pending_release_fences.push(PendingReleaseFence {
                fd,
                buffer,
                deadline: Instant::now() + Duration::from_millis(500),
            });
        } else {
            buffer.release();
        }
    }
    fn now_msec(&self) -> u32 {
        self.start.elapsed().as_millis() as u32
    }

    fn next_serial(&mut self) -> u32 {
        self.serial = self.serial.wrapping_add(1);
        if self.serial == 0 {
            self.serial = 1;
        }
        self.serial
    }

    fn send_ctrl_msg(&self, msg_type: u16, payload: &[u8]) {
        if self.ctrl_fd < 0 {
            return;
        }
        let hdr = MsgHdr {
            magic: MAGIC_CTRL,
            version: PROTO_VERSION,
            msg_type,
            payload_len: payload.len() as u32,
            flags: 0,
        };
        if send_all_blocking(self.ctrl_fd, as_bytes(&hdr)).is_err() {
            return;
        }
        if !payload.is_empty() {
            let _ = send_all_blocking(self.ctrl_fd, payload);
        }
    }

    fn send_input_ready(&self) {
        if self.input_fd < 0 {
            return;
        }
        let ready = INPUT_READY;
        unsafe {
            let _ = libc::send(
                self.input_fd,
                (&ready as *const u8).cast(),
                1,
                libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
            );
        }
    }

    fn send_keymap_to(&self, kb: &wl_keyboard::WlKeyboard) {
        if let Some((owned, size)) = create_keymap_memfd(&self.host_dir) {
            kb.keymap(wl_keyboard::KeymapFormat::XkbV1, owned.as_fd(), size);
        } else {
            let path = c"/dev/null";
            let fd = unsafe { libc::open(path.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC) };
            if fd >= 0 {
                let owned = unsafe { OwnedFd::from_raw_fd(fd) };
                kb.keymap(wl_keyboard::KeymapFormat::NoKeymap, owned.as_fd(), 0);
            }
        }
        if kb.version() >= 4 {
            kb.repeat_info(25, 400);
        }
    }

    fn find_win_id_by_token(&self, token: u64) -> Option<u64> {
        self.windows
            .iter()
            .find(|(_, w)| w.token == token)
            .map(|(id, _)| *id)
    }

    fn send_window_create(&mut self, win_id: u64, w: u32, h: u32) {
        let already = self.windows.get(&win_id).is_none_or(|win| win.created);
        if already {
            return;
        }
        let token = self.next_token;
        self.next_token += 1;

        let mut msg = CtrlWindowCreate {
            window_token: token,
            width: w,
            height: h,
            flags: 0,
            reserved: 0,
            title: [0u8; TITLE_MAX],
        };
        if let Some(win) = self.windows.get_mut(&win_id) {
            win.token = token;
            win.width = w;
            win.height = h;
            win.created = true;
            let title_str = if win.title.is_empty() && win.is_xwayland_surface {
                "X11 Window"
            } else {
                win.title.as_str()
            };
            let tb = truncate_utf8_bytes(title_str, TITLE_MAX - 1);
            msg.title[..tb.len()].copy_from_slice(tb);
        }
        self.send_ctrl_msg(CTRL_WINDOW_CREATE, as_bytes(&msg));
        self.start_present_handshake(win_id, token);
    }

    fn start_present_handshake(&mut self, win_id: u64, token: u64) {
        let Some(win) = self.windows.get(&win_id) else {
            return;
        };
        if win.present_fd >= 0 {
            return;
        }
        let want_swapchain = self.use_swapchain && !win.swapchain_fallback;
        let Some(fd) = connect_unix_sock(&self.host_dir, "present.sock") else {
            safe_eprintln!("caracal-compositor: connect present.sock failed");
            return;
        };
        let hello = PresentHello {
            magic: MAGIC_META,
            version: PROTO_VERSION,
            flags: if want_swapchain {
                PRESENT_HELLO_SWAPCHAIN
            } else {
                0
            },
            window_token: token,
        };
        if send_all_blocking(fd, as_bytes(&hello)).is_err() {
            safe_eprintln!("caracal-compositor: send present hello failed");
            unsafe { libc::close(fd) };
            return;
        }
        set_nonblock(fd);
        if let Some(win) = self.windows.get_mut(&win_id) {
            win.present_fd = fd;
            win.meta_got = 0;
            win.release_got = 0;
        }
    }

    fn send_window_resize(&self, token: u64, w: u32, h: u32) {
        let msg = CtrlWindowResize {
            window_token: token,
            width: w,
            height: h,
            scale_fixed16: 0,
            reserved: 0,
        };
        self.send_ctrl_msg(CTRL_WINDOW_RESIZE, as_bytes(&msg));
    }

    fn send_window_destroy(&mut self, win_id: u64) {
        let (token, surf_id) = match self.windows.get_mut(&win_id) {
            Some(win) if win.created && !win.destroyed_sent => {
                win.destroyed_sent = true;
                (win.token, win.surface.id())
            }
            _ => return,
        };
        self.release_pointer_constraints_for_surface(&surf_id);
        let msg = CtrlWindowId {
            window_token: token,
        };
        self.send_ctrl_msg(CTRL_WINDOW_DESTROY, as_bytes(&msg));
    }

    fn send_window_title(&self, win_id: u64) {
        let Some(win) = self.windows.get(&win_id) else {
            return;
        };
        if !win.created || win.destroyed_sent {
            return;
        }
        let tb = truncate_utf8_bytes(&win.title, TITLE_MAX - 1);
        let mut buf = [0u8; size_of::<u64>() + TITLE_MAX];
        buf[..8].copy_from_slice(&win.token.to_le_bytes());
        buf[8..8 + tb.len()].copy_from_slice(tb);
        self.send_ctrl_msg(CTRL_WINDOW_TITLE, &buf[..8 + tb.len() + 1]);
    }

    fn detach_subsurface(&mut self, child_id: u64) -> Option<u64> {
        let parent_id = self
            .windows
            .get_mut(&child_id)
            .and_then(|w| w.parent_win_id.take());
        if let Some(pid) = parent_id {
            if let Some(pwin) = self.windows.get_mut(&pid) {
                pwin.subsurfaces.retain(|&id| id != child_id);
            }
        }
        parent_id
    }

    fn find_root_created_ancestor(&self, win_id: u64) -> Option<u64> {
        let mut cur = win_id;
        for _ in 0..16 {
            let pid = self.windows.get(&cur)?.parent_win_id?;
            cur = pid;
            let win = self.windows.get(&cur)?;
            if win.parent_win_id.is_none() {
                return win.created.then_some(cur);
            }
        }
        None
    }

    fn collect_subsurface_layers(&self, root_id: u64) -> Vec<(u64, i32, i32)> {
        let mut layers = Vec::new();
        let mut stack: Vec<(u64, i32, i32, usize)> = vec![(root_id, 0, 0, 0)];
        while let Some((node_id, ox, oy, depth)) = stack.pop() {
            if depth >= 16 {
                continue;
            }
            let Some(node) = self.windows.get(&node_id) else {
                continue;
            };
            if node_id != root_id {
                layers.push((node_id, ox, oy));
            }
            // Push in reverse so first child is popped and painted first (bottom-to-top).
            for &cid in node.subsurfaces.iter().rev() {
                if cid == node_id || layers.iter().any(|&(id, _, _)| id == cid) {
                    continue;
                }
                if let Some(child) = self.windows.get(&cid) {
                    stack.push((
                        cid,
                        ox.saturating_add(child.sub_x),
                        oy.saturating_add(child.sub_y),
                        depth + 1,
                    ));
                }
            }
        }
        layers
    }

    fn composite_and_present_window(&mut self, root_id: u64) {
        let Some((bw, bh, scale, viewport_dst, has_base)) = self.windows.get(&root_id).map(|w| {
            let w_px = if w.base_w > 0 { w.base_w } else { w.width };
            let h_px = if w.base_h > 0 { w.base_h } else { w.height };
            let ok = w.base_w == w_px
                && w.base_h == h_px
                && !w.base_rgba.is_empty()
                && w.base_rgba.len() >= (w_px as usize) * (h_px as usize) * 4;
            (w_px, h_px, w.buffer_scale.max(1), w.viewport_dst, ok)
        }) else {
            return;
        };
        let scale_offset = |off: i32, buf_dim: u32, dst_dim: Option<u32>| -> i32 {
            if let Some(d) = dst_dim.filter(|&d| d > 0) {
                ((f64::from(off) * f64::from(buf_dim)) / f64::from(d)).round() as i32
            } else {
                off.saturating_mul(scale)
            }
        };
        if bw == 0 || bh == 0 {
            return;
        }
        let needed = (bw as usize) * (bh as usize) * 4;
        let stride = (bw as usize) * 4;
        let layers = self.collect_subsurface_layers(root_id);

        // Fast path: no subsurfaces and valid base buffer — present directly with zero copy.
        if layers.is_empty() && has_base {
            if let Some(root) = self.windows.get_mut(&root_id) {
                if root.present_ready {
                    let base = std::mem::take(&mut root.base_rgba);
                    root.present_rgba_to_shm(&base[..needed], stride, bw, bh);
                    root.base_rgba = base;
                } else {
                    if root.staging_rgba.len() != needed {
                        root.staging_rgba.resize(needed, 0);
                    }
                    root.staging_rgba[..needed].copy_from_slice(&root.base_rgba[..needed]);
                    root.staging_w = bw;
                    root.staging_h = bh;
                    root.staging_stride = stride;
                    root.has_staged_frame = true;
                }
            }
            return;
        }

        // Fast path: composite directly into a free swapchain slot to skip composite_canvas copy.
        let direct_slot = self.windows.get_mut(&root_id).and_then(|root| {
            if root.present_ready
                && root.swapchain_mode
                && root.meta.width == bw
                && root.meta.height == bh
                && (root.meta.stride_bytes as usize) == stride
            {
                root.acquire_free_swap_slot().filter(|&s| {
                    !root.swap_slots[s].map.is_null() && root.swap_slots[s].size >= needed
                })
            } else {
                None
            }
        });
        if let Some(slot) = direct_slot {
            let (slot_ptr, slot_len) = {
                let root = self.windows.get(&root_id).unwrap();
                (root.swap_slots[slot].map, root.swap_slots[slot].size)
            };
            let dst_slice = unsafe { std::slice::from_raw_parts_mut(slot_ptr, slot_len) };
            if has_base {
                let root = self.windows.get(&root_id).unwrap();
                dst_slice[..needed].copy_from_slice(&root.base_rgba[..needed]);
            } else {
                dst_slice[..needed].fill(0);
            }
            for (cid, ox, oy) in layers {
                let Some(child) = self.windows.get(&cid) else {
                    continue;
                };
                if child.base_w == 0 || child.base_h == 0 || child.base_rgba.is_empty() {
                    continue;
                }
                composite_rgba_over(
                    &mut dst_slice[..needed],
                    bw,
                    bh,
                    &child.base_rgba,
                    child.base_w,
                    child.base_h,
                    scale_offset(ox, bw, viewport_dst.map(|(dw, _)| dw)),
                    scale_offset(oy, bh, viewport_dst.map(|(_, dh)| dh)),
                );
            }
            if let Some(root) = self.windows.get_mut(&root_id) {
                let full = DamageRect::full(bw, bh);
                root.record_damage(full);
                root.swap_slots[slot].initialized = true;
                root.swap_slots[slot].dirty = None;
                root.swap_slots[slot].last_fmt_flags = 0;
                root.unpresented_damage = None;
                let dmg_flag = root.write_slot_damage_trailer(slot, full);
                let _ = root.send_present_frame(slot, dmg_flag);
            }
            return;
        }

        let mut canvas = std::mem::take(&mut self.composite_canvas);
        if canvas.len() != needed {
            canvas.resize(needed, 0);
        }
        if has_base {
            let root = self.windows.get(&root_id).unwrap();
            canvas[..needed].copy_from_slice(&root.base_rgba[..needed]);
        } else {
            canvas[..needed].fill(0);
        }

        for (cid, ox, oy) in layers {
            let Some(child) = self.windows.get(&cid) else {
                continue;
            };
            if child.base_w == 0 || child.base_h == 0 || child.base_rgba.is_empty() {
                continue;
            }
            composite_rgba_over(
                &mut canvas[..needed],
                bw,
                bh,
                &child.base_rgba,
                child.base_w,
                child.base_h,
                scale_offset(ox, bw, viewport_dst.map(|(dw, _)| dw)),
                scale_offset(oy, bh, viewport_dst.map(|(_, dh)| dh)),
            );
        }

        if let Some(root) = self.windows.get_mut(&root_id) {
            if root.present_ready {
                root.present_rgba_to_shm(&canvas[..needed], stride, bw, bh);
            } else {
                if root.staging_rgba.len() != needed {
                    root.staging_rgba.resize(needed, 0);
                }
                root.staging_rgba[..needed].copy_from_slice(&canvas[..needed]);
                root.staging_w = bw;
                root.staging_h = bh;
                root.staging_stride = stride;
                root.has_staged_frame = true;
            }
        }
        self.composite_canvas = canvas;
    }

    fn cleanup_window(&mut self, win_id: u64) {
        self.tap_timers.retain(|t| t.win_id != win_id);
        self.active_popup_grabs.retain(|&id| id != win_id);
        if self.ptr_target_win == Some(win_id) {
            self.ptr_target_win = None;
            self.ptr_entered = false;
        }
        let parent_id = self.detach_subsurface(win_id);
        let children: Vec<u64> = self
            .windows
            .get(&win_id)
            .map(|w| w.subsurfaces.clone())
            .unwrap_or_default();
        for cid in children {
            if let Some(cwin) = self.windows.get_mut(&cid) {
                if cwin.parent_win_id == Some(win_id) {
                    cwin.parent_win_id = None;
                }
            }
        }
        self.send_window_destroy(win_id);
        if self.focused_win == Some(win_id) {
            self.focused_win = None;
            self.input_ready_sent_for_focus = false;
        }
        self.window_order.retain(|&id| id != win_id);
        if let Some(mut win) = self.windows.remove(&win_id) {
            win.close_present();
        }
        if let Some(pid) = parent_id {
            if let Some(root_id) = self
                .windows
                .get(&pid)
                .filter(|w| w.created && w.parent_win_id.is_none())
                .map(|_| pid)
                .or_else(|| self.find_root_created_ancestor(pid))
            {
                self.composite_and_present_window(root_id);
            }
        }
    }

    fn hit_test_surface(&self, root_id: u64, x: i32, y: i32) -> (u64, i32, i32) {
        let layers = self.collect_subsurface_layers(root_id);
        for (cid, ox, oy) in layers.into_iter().rev() {
            let Some(child) = self.windows.get(&cid) else {
                continue;
            };
            if !child.is_popup {
                continue;
            }
            let cw = child.width.max(child.base_w) as i32;
            let ch = child.height.max(child.base_h) as i32;
            if cw > 0
                && ch > 0
                && x >= ox
                && x < ox.saturating_add(cw)
                && y >= oy
                && y < oy.saturating_add(ch)
            {
                return (cid, x - ox, y - oy);
            }
        }
        (root_id, x, y)
    }

    fn dismiss_popups(&mut self) {
        let grabs = std::mem::take(&mut self.active_popup_grabs);
        let mut dirty_roots = Vec::new();
        for pid in grabs {
            if let Some(root_id) = self.find_root_created_ancestor(pid) {
                if !dirty_roots.contains(&root_id) {
                    dirty_roots.push(root_id);
                }
            }
            if let Some(win) = self.windows.get_mut(&pid) {
                win.popup_grab = false;
                if let Some(popup) = win.xdg_popup.as_ref() {
                    popup.popup_done();
                }
            }
            self.detach_subsurface(pid);
        }
        for root_id in dirty_roots {
            self.composite_and_present_window(root_id);
        }
    }

    fn send_toplevel_configure(&mut self, win_id: u64, w: i32, h: i32) {
        let serial = self.next_serial();
        let disp_w = self.display_metrics.width as i32;
        let disp_h = self.display_metrics.height as i32;
        let Some(win) = self.windows.get_mut(&win_id) else {
            return;
        };
        let (Some(tl), Some(xs)) = (win.xdg_toplevel.as_ref(), win.xdg_surface.as_ref()) else {
            return;
        };
        let (eff_w, eff_h) = if (win.is_maximized || win.is_fullscreen)
            && (w <= 0 || h <= 0)
            && disp_w > 0
            && disp_h > 0
        {
            (disp_w, disp_h)
        } else {
            (w, h)
        };
        tl.configure(
            eff_w,
            eff_h,
            encode_toplevel_states(eff_w, eff_h, win.is_maximized, win.is_fullscreen),
        );
        xs.configure(serial);
        win.initial_configure_sent = true;
    }

    fn leave_pointer_surface(&mut self, serial: u32, target_id: u64) {
        if let Some((prev_cid, prev_surf)) = self
            .windows
            .get(&target_id)
            .map(|w| (w.client_id.clone(), w.surface.clone()))
        {
            for ptr in &self.pointers {
                if ptr.client_id == prev_cid {
                    ptr.resource.leave(serial, &prev_surf);
                    if ptr.resource.version() >= 5 {
                        ptr.resource.frame();
                    }
                }
            }
            self.release_pointer_constraints_for_surface(&prev_surf.id());
        }
    }

    fn set_focus(&mut self, target: Option<u64>) {
        if self.focused_win == target && self.input_ready_sent_for_focus {
            return;
        }
        let prev = self.focused_win;
        let serial = self.next_serial();

        let prev_ime = prev.and_then(|prev_id| {
            if Some(prev_id) == target {
                None
            } else {
                self.windows
                    .get(&prev_id)
                    .map(|p| (p.client_id.clone(), p.surface.clone()))
            }
        });
        let next_ime = target.and_then(|win_id| {
            self.windows
                .get(&win_id)
                .map(|w| (w.client_id.clone(), w.surface.clone()))
        });

        if let Some(prev_id) = prev {
            if Some(prev_id) != target {
                if let Some(pwin) = self.windows.get(&prev_id) {
                    let cid = pwin.client_id.clone();
                    let surf = pwin.surface.clone();
                    for kb in &self.keyboards {
                        if kb.client_id == cid {
                            kb.resource.leave(serial, &surf);
                        }
                    }
                }
                if self.ptr_entered {
                    self.leave_pointer_surface(serial, self.ptr_target_win.unwrap_or(prev_id));
                }
            }
        }

        self.focused_win = target;
        self.input_ready_sent_for_focus = false;
        self.ptr_entered = false;
        self.ptr_target_win = None;

        if let Some(win_id) = target {
            if let Some(win) = self.windows.get(&win_id) {
                let cid = win.client_id.clone();
                let surf = win.surface.clone();
                let pressed_bytes = self.kb_mods.pressed_keys_bytes();
                for kb in &self.keyboards {
                    if kb.client_id == cid {
                        kb.resource.enter(serial, &surf, pressed_bytes.clone());
                        kb.resource.modifiers(
                            serial,
                            self.kb_mods.depressed,
                            0,
                            self.kb_mods.locked,
                            0,
                        );
                    }
                }
                for ptr in &self.pointers {
                    if ptr.client_id == cid {
                        ptr.resource
                            .enter(serial, &surf, self.ptr_x as f64, self.ptr_y as f64);
                        if ptr.resource.version() >= 5 {
                            ptr.resource.frame();
                        }
                        self.ptr_entered = true;
                    }
                }
                self.ptr_target_win = self.ptr_entered.then_some(win_id);
                if let Some(sel) = self.clipboard.current_selection.as_ref() {
                    for dev in &self.clipboard.devices {
                        if dev.client_id == cid {
                            ClipboardState::send_selection_to_device(&self.dh, &dev.resource, sel);
                        }
                    }
                }
                if let Some(psel) = self.primary_selection.current_selection.as_ref() {
                    for dev in &self.primary_selection.devices {
                        if dev.client_id == cid {
                            PrimarySelectionState::send_selection_to_device(
                                &self.dh,
                                &dev.resource,
                                psel,
                            );
                        }
                    }
                }
                self.send_input_ready();
                self.input_ready_sent_for_focus = true;
            }
        }

        self.ime.on_focus_change(prev_ime, next_ime);
    }

    fn send_ptr_button_to_focus(
        &mut self,
        win_id: u64,
        time_ms: u32,
        button: u32,
        state: wl_pointer::ButtonState,
    ) {
        let Some(cid) = self.windows.get(&win_id).map(|w| w.client_id.clone()) else {
            return;
        };
        let serial = self.next_serial();
        for ptr in &self.pointers {
            if ptr.client_id == cid {
                ptr.resource.button(serial, time_ms, button, state);
                if ptr.resource.version() >= 5 {
                    ptr.resource.frame();
                }
            }
        }
    }

    fn process_tap_timers(&mut self) {
        let now = Instant::now();
        let mut expired = Vec::new();
        let mut i = 0;
        while i < self.tap_timers.len() {
            if self.tap_timers[i].deadline <= now {
                expired.push(self.tap_timers.swap_remove(i));
            } else {
                i += 1;
            }
        }
        let tms = self.now_msec();
        for tt in expired {
            self.send_ptr_button_to_focus(
                tt.win_id,
                tms,
                tt.button,
                wl_pointer::ButtonState::Released,
            );
        }
    }

    fn next_timeout_ms(&self) -> i32 {
        let now = Instant::now();
        let mut best = Duration::from_millis(100);
        for tt in &self.tap_timers {
            if tt.deadline <= now {
                return 0;
            }
            let rem = tt.deadline - now;
            if rem < best {
                best = rem;
            }
        }
        let mut ms = best.as_millis().min(i32::MAX as u128) as i32;
        for pf in &self.pending_release_fences {
            if pf.deadline <= now {
                return 0;
            }
            let rem_ms = (pf.deadline - now).as_millis().min(i32::MAX as u128) as i32;
            ms = ms.min(rem_ms);
        }
        if let Some(clip_ms) = self.clipboard.next_timeout_ms() {
            ms = ms.min(clip_ms);
        }
        ms
    }

    fn fallback_to_single_memfd(&mut self, win_id: u64) {
        let token = {
            let Some(win) = self.windows.get_mut(&win_id) else {
                return;
            };
            if win.swapchain_fallback {
                win.close_present();
                return;
            }
            if let Some(ret) = win.retained_swap_buf.take() {
                if let RetainedPayload::Shm(shm) = ret.payload {
                    let pool_guard = shm.pool.lock().unwrap();
                    let src_off = shm
                        .offset
                        .saturating_add((ret.cy as usize).saturating_mul(shm.stride))
                        .saturating_add((ret.cx as usize).saturating_mul(4));
                    let min_end = src_off
                        .saturating_add(
                            shm.stride
                                .saturating_mul(ret.eff_h.saturating_sub(1) as usize),
                        )
                        .saturating_add((ret.eff_w as usize) * 4);
                    if ret.eff_w > 0 && ret.eff_h > 0 && min_end <= pool_guard.len {
                        let src_slice = unsafe {
                            std::slice::from_raw_parts(
                                pool_guard.map.add(src_off),
                                pool_guard.len - src_off,
                            )
                        };
                        win.stage_shm_frame(src_slice, shm.stride, ret.eff_w, ret.eff_h, shm.fmt);
                    }
                    drop(pool_guard);
                }
                ret.buffer.release();
            }
            safe_eprintln!(
                "caracal-compositor: swapchain unavailable for token={}, falling back to single-MEMFD",
                win.token
            );
            win.swapchain_fallback = true;
            win.close_present();
            win.token
        };
        if token != 0 {
            self.start_present_handshake(win_id, token);
        }
    }

    fn handle_present_readable(&mut self, win_id: u64, revents: i16) {
        let now_ms = self.now_msec();
        let want_fallback = self.use_swapchain;
        let mut trigger_fallback = false;
        let mut trigger_resize_retry: Option<(u64, u32, u32)> = None;
        let mut deferred_releases: Vec<(wl_buffer::WlBuffer, Option<RawFd>)> = Vec::new();
        let mut close_only = false;

        {
            let Some(win) = self.windows.get_mut(&win_id) else {
                return;
            };
            if (revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
                if want_fallback && !win.swapchain_fallback && !win.present_ready {
                    trigger_fallback = true;
                } else {
                    win.close_present();
                    win.fire_active_callbacks(now_ms);
                }
            } else if win.present_ready && win.swapchain_mode {
                loop {
                    let mut fds = [-1 as RawFd; 4];
                    let (n, fd_count) = match recv_with_fds_nonblock(
                        win.present_fd,
                        &mut win.release_buf[win.release_got..],
                        &mut fds,
                    ) {
                        Ok(res) => res,
                        Err(e) if e == -libc::EAGAIN || e == -libc::EWOULDBLOCK => break,
                        Err(_) => {
                            close_only = true;
                            break;
                        }
                    };
                    for &fd in &fds[..fd_count] {
                        if win.pending_rel_fence.is_none() && fd >= 0 {
                            win.pending_rel_fence = Some(fd);
                        } else if fd >= 0 {
                            unsafe { libc::close(fd) };
                        }
                    }
                    if n == 0 {
                        close_only = true;
                        break;
                    }
                    win.release_got += n;
                    if win.release_got == size_of::<PresentRelease>() {
                        win.release_got = 0;
                        let mut rel_fence = win.pending_rel_fence.take();
                        let Some(rel) = from_bytes_copy::<PresentRelease>(&win.release_buf) else {
                            if let Some(fd) = rel_fence.take() {
                                unsafe { libc::close(fd) };
                            }
                            trigger_fallback = true;
                            break;
                        };
                        if (rel.flags & PRESENT_REL_HAS_FENCE) == 0 {
                            if let Some(fd) = rel_fence.take() {
                                unsafe { libc::close(fd) };
                            }
                        }
                        if rel.magic != PRESENT_RELEASE_MAGIC {
                            if let Some(fd) = rel_fence.take() {
                                unsafe { libc::close(fd) };
                            }
                            safe_eprintln!(
                                "caracal-compositor: bad PresentRelease magic=0x{:02x}",
                                rel.magic
                            );
                            trigger_fallback = true;
                            break;
                        }
                        if (rel.flags & PRESENT_REL_UNUSABLE) != 0 {
                            if let Some(fd) = rel_fence.take() {
                                unsafe { libc::close(fd) };
                            }
                            trigger_fallback = true;
                            break;
                        }
                        let slot = rel.slot as usize;
                        if slot < win.swap_slots.len() {
                            win.swap_slots[slot].in_flight = false;
                            if let Some(old_buf) = win.swap_slots[slot].bound_buffer.take() {
                                deferred_releases.push((old_buf, rel_fence.take()));
                            } else if let Some(fd) = rel_fence.take() {
                                unsafe { libc::close(fd) };
                            }
                            if let Some(ret) = win.retained_swap_buf.take() {
                                match ret.payload {
                                    RetainedPayload::Dmabuf(dmabuf) => {
                                        if dmabuf.ahb_token != 0 && win.host_supports_ahb_zero_copy
                                        {
                                            let ret_dmg = DamageRect::full(ret.eff_w, ret.eff_h);
                                            win.present_dmabuf_zero_copy(
                                                slot, ret.buffer, &dmabuf, ret.eff_w, ret.eff_h,
                                                ret_dmg,
                                            );
                                        } else {
                                            ret.buffer.release();
                                        }
                                        win.fire_active_callbacks(now_ms);
                                    }
                                    RetainedPayload::Shm(shm) => {
                                        let pool_guard = shm.pool.lock().unwrap();
                                        let src_off = shm
                                            .offset
                                            .saturating_add(
                                                (ret.cy as usize).saturating_mul(shm.stride),
                                            )
                                            .saturating_add((ret.cx as usize).saturating_mul(4));
                                        let min_end = src_off
                                            .saturating_add(shm.stride.saturating_mul(
                                                ret.eff_h.saturating_sub(1) as usize,
                                            ))
                                            .saturating_add((ret.eff_w as usize) * 4);
                                        let copy_w = ret.eff_w.min(win.meta.width);
                                        let copy_h = ret.eff_h.min(win.meta.height);
                                        let dst_stride = win.meta.stride_bytes as usize;
                                        let dst_len = win.swap_slots[slot].size;
                                        let dst_ptr = win.swap_slots[slot].map;
                                        if ret.eff_w > 0
                                            && ret.eff_h > 0
                                            && min_end <= pool_guard.len
                                            && !dst_ptr.is_null()
                                            && dst_stride * (copy_h as usize) <= dst_len
                                        {
                                            let src_slice = unsafe {
                                                std::slice::from_raw_parts(
                                                    pool_guard.map.add(src_off),
                                                    pool_guard.len - src_off,
                                                )
                                            };
                                            let dst_slice = unsafe {
                                                std::slice::from_raw_parts_mut(dst_ptr, dst_len)
                                            };
                                            let fmt_flags =
                                                shm_frame_flags(shm.fmt, win.host_supports_bgra);
                                            let (copy_rect, frame_dmg) = plan_slot_update(
                                                win.swap_slots[slot].initialized,
                                                win.swap_slots[slot].last_fmt_flags,
                                                win.swap_slots[slot].dirty,
                                                fmt_flags,
                                                copy_w,
                                                copy_h,
                                                win.unpresented_damage,
                                            );
                                            let frame_flags = copy_shm_rect(
                                                src_slice,
                                                shm.stride,
                                                dst_slice,
                                                dst_stride,
                                                copy_rect.x0 as usize,
                                                copy_rect.y0 as usize,
                                                copy_rect.width() as usize,
                                                copy_rect.height() as usize,
                                                shm.fmt,
                                                win.host_supports_bgra,
                                            );
                                            win.swap_slots[slot].initialized = true;
                                            win.swap_slots[slot].dirty = None;
                                            win.swap_slots[slot].last_fmt_flags = frame_flags;
                                            win.unpresented_damage = None;
                                            let dmg_flag =
                                                win.write_slot_damage_trailer(slot, frame_dmg);
                                            let _ = win
                                                .send_present_frame(slot, frame_flags | dmg_flag);
                                        }
                                        drop(pool_guard);
                                        ret.buffer.release();
                                        win.fire_active_callbacks(now_ms);
                                    }
                                }
                            } else {
                                win.flush_staged_frame();
                            }
                        }
                    }
                }
            } else if win.present_ready {
                let mut discard = [0u8; 64];
                let n = unsafe {
                    libc::recv(
                        win.present_fd,
                        discard.as_mut_ptr().cast(),
                        discard.len(),
                        libc::MSG_DONTWAIT,
                    )
                };
                if n == 0 {
                    win.close_present();
                } else if n < 0 {
                    let e = last_errno();
                    if e != libc::EAGAIN && e != libc::EWOULDBLOCK && e != libc::EINTR {
                        win.close_present();
                    }
                }
            } else {
                let mut fds = [-1 as RawFd; 4];
                match recv_with_fds(win.present_fd, &mut win.meta_buf[win.meta_got..], &mut fds) {
                    Ok((n, fd_count)) => {
                        for &fd in &fds[..fd_count] {
                            if win.pending_fds.len() < PRESENT_SWAPCHAIN_SLOTS as usize {
                                win.pending_fds.push(fd);
                            } else if fd >= 0 {
                                unsafe { libc::close(fd) };
                            }
                        }
                        if n == 0 {
                            if want_fallback && !win.swapchain_fallback {
                                trigger_fallback = true;
                            } else {
                                win.close_present();
                                win.fire_active_callbacks(now_ms);
                            }
                        } else {
                            win.meta_got += n;
                            if win.meta_got == size_of::<PresentMeta>() {
                                let Some(meta) = from_bytes_copy::<PresentMeta>(&win.meta_buf)
                                else {
                                    win.close_present();
                                    win.fire_active_callbacks(now_ms);
                                    return;
                                };
                                let is_swapchain = (meta.format & PRESENT_FMT_SWAPCHAIN) != 0;
                                if win.width > 0
                                    && win.height > 0
                                    && (meta.width != win.width || meta.height != win.height)
                                    && win.resize_retries < 3
                                {
                                    for extra in win.pending_fds.drain(..) {
                                        if extra >= 0 {
                                            unsafe { libc::close(extra) };
                                        }
                                    }
                                    win.resize_retries += 1;
                                    trigger_resize_retry = Some((win.token, win.width, win.height));
                                } else if is_swapchain {
                                    let fd_count = win.pending_fds.len() as u32;
                                    if validate_present_meta(&meta, fd_count).is_err() {
                                        safe_eprintln!(
                                            "caracal-compositor: invalid swapchain PresentMeta (token={} fd_count={fd_count})",
                                            win.token
                                        );
                                        trigger_fallback = true;
                                    } else {
                                        let min_bytes = (meta.stride_bytes as usize)
                                            .saturating_mul(meta.height as usize);
                                        let slot_size = (meta.size as usize).max(min_bytes);
                                        let mut mmap_ok = slot_size > 0;
                                        for i in 0..(PRESENT_SWAPCHAIN_SLOTS as usize) {
                                            let fd = win.pending_fds[i];
                                            let mapped = if mmap_ok {
                                                unsafe {
                                                    libc::mmap(
                                                        ptr::null_mut(),
                                                        slot_size,
                                                        libc::PROT_READ | libc::PROT_WRITE,
                                                        libc::MAP_SHARED,
                                                        fd,
                                                        0,
                                                    )
                                                }
                                            } else {
                                                libc::MAP_FAILED
                                            };
                                            unsafe { libc::close(fd) };
                                            win.pending_fds[i] = -1;
                                            if mapped == libc::MAP_FAILED {
                                                mmap_ok = false;
                                            } else {
                                                win.swap_slots[i] = SwapSlot {
                                                    map: mapped.cast::<u8>(),
                                                    size: slot_size,
                                                    in_flight: false,
                                                    initialized: false,
                                                    dirty: None,
                                                    last_fmt_flags: 0,
                                                    bound_buffer: None,
                                                };
                                            }
                                        }
                                        win.pending_fds.clear();
                                        if !mmap_ok {
                                            safe_eprintln!(
                                                "caracal-compositor: mmap swapchain slots failed"
                                            );
                                            trigger_fallback = true;
                                        } else {
                                            win.meta = meta;
                                            win.swapchain_mode = true;
                                            win.host_supports_bgra =
                                                (meta.format & PRESENT_FMT_BGRA_PASSTHROUGH) != 0;
                                            win.host_supports_slot_damage =
                                                (meta.format & PRESENT_FMT_SLOT_DAMAGE) != 0;
                                            win.host_supports_ahb_zero_copy =
                                                (meta.format & PRESENT_FMT_AHB_ZERO_COPY) != 0;
                                            win.present_ready = true;
                                            win.next_slot = 0;
                                            win.release_got = 0;
                                            if win.host_supports_ahb_zero_copy {
                                                if let Some(ret) = win.retained_swap_buf.take() {
                                                    match ret.payload {
                                                        RetainedPayload::Dmabuf(dmabuf) => {
                                                            if let Some(slot) =
                                                                win.acquire_free_swap_slot()
                                                            {
                                                                let ret_dmg = DamageRect::full(
                                                                    ret.eff_w, ret.eff_h,
                                                                );
                                                                win.present_dmabuf_zero_copy(
                                                                    slot, ret.buffer, &dmabuf,
                                                                    ret.eff_w, ret.eff_h, ret_dmg,
                                                                );
                                                            } else {
                                                                win.retained_swap_buf =
                                                                    Some(RetainedSwapBuffer {
                                                                        buffer: ret.buffer,
                                                                        payload:
                                                                            RetainedPayload::Dmabuf(
                                                                                dmabuf,
                                                                            ),
                                                                        cx: ret.cx,
                                                                        cy: ret.cy,
                                                                        eff_w: ret.eff_w,
                                                                        eff_h: ret.eff_h,
                                                                    });
                                                            }
                                                        }
                                                        other => {
                                                            win.retained_swap_buf =
                                                                Some(RetainedSwapBuffer {
                                                                    buffer: ret.buffer,
                                                                    payload: other,
                                                                    cx: ret.cx,
                                                                    cy: ret.cy,
                                                                    eff_w: ret.eff_w,
                                                                    eff_h: ret.eff_h,
                                                                });
                                                        }
                                                    }
                                                }
                                            }
                                            win.flush_staged_frame();
                                            win.fire_active_callbacks(now_ms);
                                        }
                                    }
                                } else {
                                    // Single-MEMFD (also handles host returning single-MEMFD when swapchain requested)
                                    let memfd = if !win.pending_fds.is_empty() {
                                        win.pending_fds.remove(0)
                                    } else {
                                        -1
                                    };
                                    for extra in win.pending_fds.drain(..) {
                                        if extra >= 0 {
                                            unsafe { libc::close(extra) };
                                        }
                                    }
                                    let fd_count = if memfd >= 0 { 1 } else { 0 };
                                    if validate_present_meta(&meta, fd_count).is_err() {
                                        safe_eprintln!(
                                            "caracal-compositor: invalid present_meta (token={} fd_count={fd_count})",
                                            win.token
                                        );
                                        if memfd >= 0 {
                                            unsafe { libc::close(memfd) };
                                        }
                                        win.close_present();
                                        win.fire_active_callbacks(now_ms);
                                        return;
                                    }
                                    let mapped = unsafe {
                                        libc::mmap(
                                            ptr::null_mut(),
                                            meta.size as usize,
                                            libc::PROT_READ | libc::PROT_WRITE,
                                            libc::MAP_SHARED,
                                            memfd,
                                            0,
                                        )
                                    };
                                    unsafe { libc::close(memfd) };
                                    if mapped == libc::MAP_FAILED {
                                        safe_eprintln!(
                                            "caracal-compositor: mmap present memfd failed"
                                        );
                                        win.close_present();
                                        win.fire_active_callbacks(now_ms);
                                        return;
                                    }
                                    let map_ptr = mapped.cast::<u8>();
                                    let tr_off = trailer_offset(meta.stride_bytes, meta.height);
                                    win.meta = meta;
                                    win.present_map = map_ptr;
                                    win.trailer =
                                        unsafe { map_ptr.add(tr_off).cast::<PresentTrailer>() };
                                    win.swapchain_mode = false;
                                    win.present_ready = true;
                                    win.flush_staged_frame();
                                    win.fire_active_callbacks(now_ms);
                                }
                            }
                        }
                    }
                    Err(e)
                        if e == -libc::EAGAIN || e == -libc::EWOULDBLOCK || e == -libc::EINTR => {}
                    Err(_) => {
                        if want_fallback && !win.swapchain_fallback {
                            trigger_fallback = true;
                        } else {
                            win.close_present();
                            win.fire_active_callbacks(now_ms);
                        }
                    }
                }
            }
        }

        for (buf, fence_opt) in deferred_releases {
            self.defer_or_release_buffer(buf, fence_opt);
        }

        if let Some((token, rw, rh)) = trigger_resize_retry {
            if let Some(win) = self.windows.get_mut(&win_id) {
                win.close_present();
            }
            self.send_window_resize(token, rw, rh);
            self.start_present_handshake(win_id, token);
        } else if trigger_fallback {
            self.fallback_to_single_memfd(win_id);
        } else if close_only {
            if let Some(win) = self.windows.get_mut(&win_id) {
                win.close_present();
                win.fire_active_callbacks(now_ms);
            }
        }
    }

    fn handle_primary_selection_read_readable(&mut self, fd: RawFd) {
        let Some(pos) = self
            .primary_selection
            .pending_reads
            .iter()
            .position(|r| r.fd == fd)
        else {
            return;
        };
        let mut finalize = false;
        let max_data = CTRL_MAX_CLIP_BYTES as usize;
        {
            let entry = &mut self.primary_selection.pending_reads[pos];
            let mut tmp = [0u8; 4096];
            loop {
                if entry.buf.len() >= max_data {
                    finalize = true;
                    break;
                }
                let room = max_data - entry.buf.len();
                let n = unsafe { libc::read(fd, tmp.as_mut_ptr().cast(), room.min(tmp.len())) };
                if n == 0 {
                    finalize = true;
                    break;
                }
                if n < 0 {
                    let e = last_errno();
                    if e == libc::EINTR {
                        continue;
                    }
                    if e == libc::EAGAIN || e == libc::EWOULDBLOCK {
                        break;
                    }
                    finalize = true;
                    break;
                }
                entry.buf.extend_from_slice(&tmp[..n as usize]);
            }
        }
        if finalize {
            let mut entry = self.primary_selection.pending_reads.swap_remove(pos);
            let sel = clipboard::ClipboardSelection {
                mime: std::mem::take(&mut entry.mime),
                data: std::mem::take(&mut entry.buf),
            };
            if let Some(fcid) = self
                .focused_win
                .and_then(|wid| self.windows.get(&wid).map(|w| w.client_id.clone()))
            {
                for dev in &self.primary_selection.devices {
                    if dev.client_id == fcid {
                        PrimarySelectionState::send_selection_to_device(
                            &self.dh,
                            &dev.resource,
                            &sel,
                        );
                    }
                }
            }
            self.primary_selection.current_selection = Some(sel);
        }
    }

    fn handle_clipboard_read_readable(&mut self, fd: RawFd) {
        let Some(pos) = self.clipboard.pending_reads.iter().position(|r| r.fd == fd) else {
            return;
        };
        let mut finalize = false;
        let max_total = CTRL_MAX_CLIP_BYTES as usize;
        {
            let entry = &mut self.clipboard.pending_reads[pos];
            let hdr_len = match entry.kind {
                PendingReadKind::Selection => size_of::<caracal_proto::CtrlClipboardHdr>(),
                PendingReadKind::DragOut { .. } => size_of::<caracal_proto::CtrlDndDropHdr>(),
            };
            let max_data = max_total
                .saturating_sub(hdr_len)
                .saturating_sub(entry.mime.len());
            let mut tmp = [0u8; 4096];
            loop {
                if entry.buf.len() >= max_data {
                    finalize = true;
                    break;
                }
                let want = tmp.len().min(max_data - entry.buf.len());
                let n = unsafe { libc::read(entry.fd, tmp.as_mut_ptr().cast(), want) };
                if n == 0 {
                    finalize = true;
                    break;
                }
                if n < 0 {
                    let e = last_errno();
                    if e == libc::EINTR {
                        continue;
                    }
                    if e == libc::EAGAIN || e == libc::EWOULDBLOCK {
                        break;
                    }
                    finalize = true;
                    break;
                }
                entry.buf.extend_from_slice(&tmp[..n as usize]);
            }
        }
        if finalize {
            let mut entry = self.clipboard.pending_reads.swap_remove(pos);
            let mime = std::mem::take(&mut entry.mime);
            let data = std::mem::take(&mut entry.buf);
            let serial = entry.serial;
            match entry.kind {
                PendingReadKind::Selection => {
                    let payload = ClipboardState::encode_ctrl_clipboard(&mime, &data, serial);
                    self.clipboard.current_selection =
                        Some(clipboard::ClipboardSelection { mime, data });
                    self.send_ctrl_msg(CTRL_CLIPBOARD_SET, &payload);
                }
                PendingReadKind::DragOut { window_token } => {
                    let drag_src = self.clipboard.active_drag_source.take();
                    if !data.is_empty() && window_token != 0 {
                        let payload =
                            ClipboardState::encode_ctrl_dnd_out(window_token, &mime, &data);
                        self.send_ctrl_msg(CTRL_DND_OUT, &payload);
                        if let Some(src) = drag_src {
                            if src.version() >= 3 {
                                src.dnd_drop_performed();
                                src.dnd_finished();
                            } else {
                                src.cancelled();
                            }
                        }
                    } else if let Some(src) = drag_src {
                        src.cancelled();
                    }
                }
            }
        }
    }

    fn handle_ctrl_readable(&mut self, revents: i16) {
        if (revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
            self.stop = true;
            return;
        }
        let mut tmp = [0u8; 4096];
        let n = unsafe {
            libc::recv(
                self.ctrl_fd,
                tmp.as_mut_ptr().cast(),
                tmp.len(),
                libc::MSG_DONTWAIT,
            )
        };
        if n == 0 {
            self.stop = true;
            return;
        }
        if n < 0 {
            let e = last_errno();
            if e == libc::EAGAIN || e == libc::EWOULDBLOCK || e == libc::EINTR {
                return;
            }
            self.stop = true;
            return;
        }
        if self.ctrl_rx.len() + (n as usize) > RX_BUF_CAP {
            self.stop = true;
            return;
        }
        self.ctrl_rx.extend_from_slice(&tmp[..n as usize]);

        let mut off = 0usize;
        while self.ctrl_rx.len() - off >= size_of::<MsgHdr>() {
            let hdr = from_bytes_copy::<MsgHdr>(&self.ctrl_rx[off..]).unwrap();
            if validate_hdr(&hdr, MAGIC_CTRL, CTRL_MAX_CLIP_BYTES).is_err() {
                safe_eprintln!("caracal-compositor: invalid ctrl header");
                self.stop = true;
                return;
            }
            let total = size_of::<MsgHdr>() + hdr.payload_len as usize;
            if self.ctrl_rx.len() - off < total {
                break;
            }
            let payload = self.ctrl_rx[off + size_of::<MsgHdr>()..off + total].to_vec();
            self.handle_ctrl_msg(hdr.msg_type, &payload);
            off += total;
        }
        if off > 0 {
            self.ctrl_rx.drain(..off);
        }
    }

    fn handle_ctrl_msg(&mut self, msg_type: u16, payload: &[u8]) {
        match msg_type {
            CTRL_WINDOW_RESIZE => {
                if let Some(r) = from_bytes_copy::<CtrlWindowResize>(payload) {
                    if r.scale_fixed16 > 0 {
                        let scale_120 = protocols::fractional_scale_120(r.scale_fixed16);
                        if let Some(win_id) = self.find_win_id_by_token(r.window_token) {
                            if let Some(win) = self.windows.get(&win_id) {
                                for fs in &win.fractional_scales {
                                    fs.preferred_scale(scale_120);
                                }
                            }
                        }
                    }
                    if let Some(win_id) = self.find_win_id_by_token(r.window_token) {
                        let xw_surface_id = self
                            .windows
                            .get(&win_id)
                            .filter(|w| w.is_xwayland_surface && w.xdg_toplevel.is_none())
                            .map(|w| w.surface.id().protocol_id());
                        if let Some(sid) = xw_surface_id {
                            let scale_q16 = if r.scale_fixed16 > 0 {
                                r.scale_fixed16
                            } else {
                                self.display_metrics.scale_fixed16
                            };
                            let (xw_w, xw_h) =
                                scale_xwayland_dimensions(r.width, r.height, scale_q16);
                            self.xwayland.configure_window_size(sid, xw_w, xw_h);
                        } else {
                            self.send_toplevel_configure(win_id, r.width as i32, r.height as i32);
                        }
                    }
                }
            }
            CTRL_WINDOW_ACTIVATE => {
                if let Some(wid) = from_bytes_copy::<CtrlWindowId>(payload) {
                    if let Some(win_id) = self.find_win_id_by_token(wid.window_token) {
                        self.set_focus(Some(win_id));
                    }
                }
            }
            CTRL_DISPLAY_METRICS => {
                if payload.len() == size_of::<CtrlDisplayMetrics>() {
                    if let Some(m) = from_bytes_copy::<CtrlDisplayMetrics>(payload) {
                        if m.width > 0 && m.height > 0 {
                            self.display_metrics = m;
                            for out in &self.outputs {
                                send_output_metrics(out, &self.display_metrics, false);
                            }
                            self.broadcast_preferred_scale(m.scale_fixed16);
                        }
                    }
                }
            }
            CTRL_CLIPBOARD_SET => {
                if let Some(sel) = ClipboardState::parse_ctrl_clipboard(payload) {
                    let focused_cid = self
                        .focused_win
                        .and_then(|wid| self.windows.get(&wid))
                        .map(|w| w.client_id.clone());
                    for dev in &self.clipboard.devices {
                        let should_send =
                            focused_cid.as_ref().is_none_or(|cid| &dev.client_id == cid);
                        if should_send {
                            ClipboardState::send_selection_to_device(&self.dh, &dev.resource, &sel);
                        }
                    }
                    self.clipboard.current_selection = Some(sel);
                }
            }
            CTRL_IME_COMMIT => {
                if let Some(text) = ImeState::parse_ctrl_ime_commit(payload) {
                    self.ime.forward_commit_string(&text);
                    self.xwayland.forward_ime_commit(&text);
                }
            }
            CTRL_IME_PREEDIT => {
                if let Some((text, begin, end)) = ImeState::parse_ctrl_ime_preedit(payload) {
                    self.ime.forward_preedit_string(&text, begin, end);
                }
            }
            CTRL_IME_DELETE_SURROUNDING => {
                if let Some((before, after)) = ImeState::parse_ctrl_ime_delete_surrounding(payload)
                {
                    self.ime.forward_delete_surrounding(before, after);
                }
            }
            CTRL_DND_DROP => {
                if let Some((token, x, y, mime, data)) =
                    ClipboardState::parse_ctrl_dnd_drop(payload)
                {
                    if let Some(win_id) = self.find_win_id_by_token(token).or(self.focused_win) {
                        if let Some((cid, surf)) = self
                            .windows
                            .get(&win_id)
                            .map(|w| (w.client_id.clone(), w.surface.clone()))
                        {
                            let serial = self.next_serial();
                            if let Some(dev) = self
                                .clipboard
                                .devices
                                .iter()
                                .find(|d| d.client_id == cid)
                                .map(|d| d.resource.clone())
                            {
                                ClipboardState::send_drop_to_device(
                                    &self.dh, &dev, &surf, serial, x, y, mime, data,
                                );
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn close_input(&mut self) {
        if self.input_fd >= 0 {
            unsafe { libc::close(self.input_fd) };
            self.input_fd = -1;
        }
    }

    fn handle_input_readable(&mut self, revents: i16) {
        if (revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
            self.close_input();
            return;
        }
        let mut tmp = [0u8; 4096];
        let n = unsafe {
            libc::recv(
                self.input_fd,
                tmp.as_mut_ptr().cast(),
                tmp.len(),
                libc::MSG_DONTWAIT,
            )
        };
        if n == 0 {
            self.close_input();
            return;
        }
        if n < 0 {
            let e = last_errno();
            if e == libc::EAGAIN || e == libc::EWOULDBLOCK || e == libc::EINTR {
                return;
            }
            self.close_input();
            return;
        }
        if self.input_rx.len() + (n as usize) <= RX_BUF_CAP {
            self.input_rx.extend_from_slice(&tmp[..n as usize]);
        }

        let mut off = 0usize;
        while self.input_rx.len() - off >= size_of::<InputMsg>() {
            let msg = from_bytes_copy::<InputMsg>(&self.input_rx[off..]).unwrap();
            self.dispatch_input_msg(&msg);
            off += size_of::<InputMsg>();
        }
        if off > 0 {
            self.input_rx.drain(..off);
        }
    }

    fn dispatch_input_msg(&mut self, msg: &InputMsg) {
        if msg.magic != MAGIC_INPUT || msg.version != PROTO_VERSION {
            return;
        }
        let mut win_id = self.focused_win;
        if win_id.is_none() {
            if let Some(&first) = self.window_order.first() {
                self.set_focus(Some(first));
                win_id = Some(first);
            }
        }
        let Some(win_id) = win_id else {
            return;
        };
        let Some((cid, surf, geom_off)) = self.windows.get(&win_id).map(|w| {
            let off = w.geom.map(|(gx, gy, _, _)| (gx, gy)).unwrap_or((0, 0));
            (w.client_id.clone(), w.surface.clone(), off)
        }) else {
            return;
        };

        let tms = if msg.time_ms != 0 {
            msg.time_ms
        } else {
            self.now_msec()
        };

        match msg.input_type {
            INPUT_KEY => {
                let pressed = msg.value_x != 0;
                let state = if pressed {
                    wl_keyboard::KeyState::Pressed
                } else {
                    wl_keyboard::KeyState::Released
                };
                let host_mods = if (msg.flags & INPUT_KEY_HAS_MODS) != 0 {
                    Some(msg.aux0)
                } else {
                    None
                };
                let mods_changed = self.kb_mods.on_key(msg.code, pressed, host_mods);
                let serial = self.next_serial();
                for kb in &self.keyboards {
                    if kb.client_id == cid {
                        kb.resource.key(serial, tms, msg.code, state);
                    }
                }
                if mods_changed {
                    let mod_serial = self.next_serial();
                    for kb in &self.keyboards {
                        if kb.client_id == cid {
                            kb.resource.modifiers(
                                mod_serial,
                                self.kb_mods.depressed,
                                0,
                                self.kb_mods.locked,
                                0,
                            );
                        }
                    }
                }
            }
            INPUT_PTR_MOTION => {
                let px = msg.value_x + geom_off.0;
                let py = msg.value_y + geom_off.1;
                let dx = (px - self.ptr_x) as f64;
                let dy = (py - self.ptr_y) as f64;
                let (target_id, raw_lx, raw_ly) = self.hit_test_surface(win_id, px, py);
                let (target_surf, target_w, target_h) = self
                    .windows
                    .get(&target_id)
                    .map(|w| (w.surface.clone(), w.width, w.height))
                    .unwrap_or_else(|| (surf.clone(), 0, 0));
                let lock_mode = self.surface_pointer_lock_mode(&target_surf.id());
                if lock_mode == POINTER_LOCK_LOCKED {
                    if dx != 0.0 || dy != 0.0 {
                        self.send_relative_motion(&cid, tms, dx, dy);
                    }
                    return;
                }
                let (local_x, local_y) = if lock_mode == POINTER_LOCK_CONFINED {
                    let (cx, cy) =
                        protocols::clamp_confined_coords(raw_lx, raw_ly, target_w, target_h);
                    self.ptr_x = cx + geom_off.0;
                    self.ptr_y = cy + geom_off.1;
                    (cx, cy)
                } else {
                    self.ptr_x = px;
                    self.ptr_y = py;
                    (raw_lx, raw_ly)
                };
                if !self.ptr_entered || self.ptr_target_win != Some(target_id) {
                    let serial = self.next_serial();
                    if self.ptr_entered {
                        if let Some(prev_id) = self.ptr_target_win {
                            self.leave_pointer_surface(serial, prev_id);
                        }
                    }
                    let target_cid = self
                        .windows
                        .get(&target_id)
                        .map(|w| w.client_id.clone())
                        .unwrap_or_else(|| cid.clone());
                    for ptr in &self.pointers {
                        if ptr.client_id == target_cid {
                            ptr.resource.enter(
                                serial,
                                &target_surf,
                                local_x as f64,
                                local_y as f64,
                            );
                            self.ptr_entered = true;
                        }
                    }
                    self.ptr_target_win = Some(target_id);
                }
                for ptr in &self.pointers {
                    if ptr.client_id == cid {
                        ptr.resource.motion(tms, local_x as f64, local_y as f64);
                        if ptr.resource.version() >= 5 {
                            ptr.resource.frame();
                        }
                    }
                }
                if dx != 0.0 || dy != 0.0 {
                    self.send_relative_motion(&cid, tms, dx, dy);
                }
            }
            INPUT_PTR_REL_MOTION => {
                let (dx, dy) = protocols::decode_fixed256_delta(msg.value_x, msg.value_y);
                if dx != 0.0 || dy != 0.0 {
                    self.send_relative_motion(&cid, tms, dx, dy);
                }
                let lock_mode = self.surface_pointer_lock_mode(&surf.id());
                if lock_mode != POINTER_LOCK_LOCKED {
                    let (w, h) = self
                        .windows
                        .get(&win_id)
                        .map(|win| (win.width, win.height))
                        .unwrap_or((0, 0));
                    let next_x = (self.ptr_x as f64 + dx).round() as i32;
                    let next_y = (self.ptr_y as f64 + dy).round() as i32;
                    let (cx, cy) = protocols::clamp_confined_coords(next_x, next_y, w, h);
                    self.ptr_x = cx;
                    self.ptr_y = cy;
                    for ptr in &self.pointers {
                        if ptr.client_id == cid {
                            ptr.resource.motion(tms, cx as f64, cy as f64);
                            if ptr.resource.version() >= 5 {
                                ptr.resource.frame();
                            }
                        }
                    }
                }
            }
            INPUT_PTR_LEAVE => {
                if self.ptr_entered {
                    let serial = self.next_serial();
                    self.leave_pointer_surface(serial, self.ptr_target_win.unwrap_or(win_id));
                    self.ptr_entered = false;
                    self.ptr_target_win = None;
                }
            }
            INPUT_PTR_BUTTON => {
                let (target_id, local_x, local_y) =
                    self.hit_test_surface(win_id, self.ptr_x, self.ptr_y);
                let target_surf = self
                    .windows
                    .get(&target_id)
                    .map(|w| w.surface.clone())
                    .unwrap_or_else(|| surf.clone());
                let is_tap = (msg.code & INPUT_BTN_TAP) != 0;
                let btn = msg.code & !INPUT_BTN_TAP;
                let state = if msg.value_x != 0 {
                    wl_pointer::ButtonState::Pressed
                } else {
                    wl_pointer::ButtonState::Released
                };
                if state == wl_pointer::ButtonState::Pressed
                    && !self.active_popup_grabs.is_empty()
                    && !self.active_popup_grabs.contains(&target_id)
                {
                    self.dismiss_popups();
                }
                if !self.ptr_entered || self.ptr_target_win != Some(target_id) {
                    let enter_serial = self.next_serial();
                    if self.ptr_entered {
                        if let Some(prev_id) = self.ptr_target_win {
                            self.leave_pointer_surface(enter_serial, prev_id);
                        }
                    }
                    let target_cid = self
                        .windows
                        .get(&target_id)
                        .map(|w| w.client_id.clone())
                        .unwrap_or_else(|| cid.clone());
                    for ptr in &self.pointers {
                        if ptr.client_id == target_cid {
                            ptr.resource.enter(
                                enter_serial,
                                &target_surf,
                                local_x as f64,
                                local_y as f64,
                            );
                            self.ptr_entered = true;
                        }
                    }
                    self.ptr_target_win = Some(target_id);
                }
                self.send_ptr_button_to_focus(target_id, tms, btn, state);
                if is_tap && state == wl_pointer::ButtonState::Pressed {
                    self.tap_timers.push(TapTimer {
                        deadline: Instant::now() + Duration::from_millis(TAP_RELEASE_MS),
                        win_id: target_id,
                        button: btn,
                    });
                }
            }
            INPUT_PTR_AXIS => {
                let defer = (msg.flags & INPUT_AXIS_DEFER_FRAME) != 0;
                let (dx, dy, discrete_x, discrete_y) = if (msg.flags & INPUT_AXIS_FIXED256) != 0 {
                    (
                        msg.value_x as f64 / 256.0,
                        msg.value_y as f64 / 256.0,
                        msg.aux0 as i32,
                        msg.aux1 as i32,
                    )
                } else {
                    (msg.value_x as f64, msg.value_y as f64, 0, 0)
                };
                let has_axis = dx != 0.0 || dy != 0.0;
                for ptr in &self.pointers {
                    if ptr.client_id == cid {
                        if has_axis && ptr.resource.version() >= 5 {
                            ptr.resource.axis_source(wl_pointer::AxisSource::Wheel);
                        }
                        if dy != 0.0 {
                            if ptr.resource.version() >= 5 && discrete_y != 0 {
                                ptr.resource
                                    .axis_discrete(wl_pointer::Axis::VerticalScroll, discrete_y);
                            }
                            ptr.resource.axis(tms, wl_pointer::Axis::VerticalScroll, dy);
                        }
                        if dx != 0.0 {
                            if ptr.resource.version() >= 5 && discrete_x != 0 {
                                ptr.resource
                                    .axis_discrete(wl_pointer::Axis::HorizontalScroll, discrete_x);
                            }
                            ptr.resource
                                .axis(tms, wl_pointer::Axis::HorizontalScroll, dx);
                        }
                        if !defer && ptr.resource.version() >= 5 {
                            ptr.resource.frame();
                        }
                    }
                }
            }
            INPUT_TOUCH_DOWN => {
                let serial = self.next_serial();
                for t in &self.touches {
                    if t.client_id == cid {
                        t.resource.down(
                            serial,
                            tms,
                            &surf,
                            msg.code as i32,
                            msg.value_x as f64,
                            msg.value_y as f64,
                        );
                    }
                }
            }
            INPUT_TOUCH_UP => {
                let serial = self.next_serial();
                for t in &self.touches {
                    if t.client_id == cid {
                        t.resource.up(serial, tms, msg.code as i32);
                    }
                }
            }
            INPUT_TOUCH_MOTION => {
                for t in &self.touches {
                    if t.client_id == cid {
                        t.resource.motion(
                            tms,
                            msg.code as i32,
                            msg.value_x as f64,
                            msg.value_y as f64,
                        );
                    }
                }
            }
            INPUT_TOUCH_CANCEL => {
                for t in &self.touches {
                    if t.client_id == cid {
                        t.resource.cancel();
                    }
                }
            }
            INPUT_TOUCH_FRAME => {
                for t in &self.touches {
                    if t.client_id == cid {
                        t.resource.frame();
                    }
                }
            }
            INPUT_TABLET_PROXIMITY_IN
            | INPUT_TABLET_PROXIMITY_OUT
            | INPUT_TABLET_DOWN
            | INPUT_TABLET_UP
            | INPUT_TABLET_MOTION
            | INPUT_TABLET_BUTTON => {
                handle_tablet_input(self, &cid, &surf, msg);
            }
            _ => {}
        }
    }
}

// ---- wl_compositor / wl_surface / wl_region / wl_callback ----
impl GlobalDispatch<wl_compositor::WlCompositor, ()> for CompState {
    fn bind(
        _state: &mut Self,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<wl_compositor::WlCompositor>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<wl_compositor::WlCompositor, ()> for CompState {
    fn request(
        state: &mut Self,
        client: &Client,
        _resource: &wl_compositor::WlCompositor,
        request: wl_compositor::Request,
        _data: &(),
        dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_compositor::Request::CreateSurface { id } => {
                let win_id = state.next_win_id;
                state.next_win_id += 1;
                let surf = data_init.init(id, win_id);
                let mut win = WindowState::new(client.id(), surf);
                if let Some(xw_pid) = state.xwayland.child_pid() {
                    if client
                        .get_credentials(dh)
                        .ok()
                        .is_some_and(|c| c.pid as u32 == xw_pid)
                    {
                        win.is_xwayland_surface = true;
                    }
                }
                state.windows.insert(win_id, win);
                state.window_order.push(win_id);
            }
            wl_compositor::Request::CreateRegion { id } => {
                data_init.init(id, ());
            }
            _ => {}
        }
    }
}

impl GlobalDispatch<wl_subcompositor::WlSubcompositor, ()> for CompState {
    fn bind(
        _state: &mut Self,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<wl_subcompositor::WlSubcompositor>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<wl_subcompositor::WlSubcompositor, ()> for CompState {
    fn request(
        state: &mut Self,
        _client: &Client,
        _resource: &wl_subcompositor::WlSubcompositor,
        request: wl_subcompositor::Request,
        _data: &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let wl_subcompositor::Request::GetSubsurface {
            id,
            surface,
            parent,
        } = request
        {
            let child_id = surface.data::<u64>().copied();
            let parent_id = parent.data::<u64>().copied();
            if let (Some(cid), Some(pid)) = (child_id, parent_id) {
                if cid != pid {
                    if let Some(win) = state.windows.get_mut(&cid) {
                        win.is_subsurface = true;
                        win.parent_win_id = Some(pid);
                    }
                    if let Some(pwin) = state.windows.get_mut(&pid) {
                        if !pwin.subsurfaces.contains(&cid) {
                            pwin.subsurfaces.push(cid);
                        }
                    }
                }
            }
            data_init.init(id, child_id.unwrap_or(0));
        }
    }
}

impl Dispatch<wl_subsurface::WlSubsurface, u64> for CompState {
    fn request(
        state: &mut Self,
        _client: &Client,
        _resource: &wl_subsurface::WlSubsurface,
        request: wl_subsurface::Request,
        &child_id: &u64,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_subsurface::Request::SetPosition { x, y } => {
                let mut changed = false;
                if let Some(win) = state.windows.get_mut(&child_id) {
                    if win.sub_x != x || win.sub_y != y {
                        win.sub_x = x;
                        win.sub_y = y;
                        changed = !win.base_rgba.is_empty();
                    }
                }
                if changed {
                    if let Some(root_id) = state.find_root_created_ancestor(child_id) {
                        state.composite_and_present_window(root_id);
                    }
                }
            }
            wl_subsurface::Request::PlaceAbove { sibling } => {
                let Some(sib_id) = sibling.data::<u64>().copied() else {
                    return;
                };
                let Some(pid) = state.windows.get(&child_id).and_then(|w| w.parent_win_id) else {
                    return;
                };
                if let Some(pwin) = state.windows.get_mut(&pid) {
                    pwin.subsurfaces.retain(|&id| id != child_id);
                    if sib_id == pid {
                        pwin.subsurfaces.insert(0, child_id);
                    } else if let Some(pos) = pwin.subsurfaces.iter().position(|&id| id == sib_id) {
                        pwin.subsurfaces.insert(pos + 1, child_id);
                    } else {
                        pwin.subsurfaces.push(child_id);
                    }
                }
            }
            wl_subsurface::Request::PlaceBelow { sibling } => {
                let Some(sib_id) = sibling.data::<u64>().copied() else {
                    return;
                };
                let Some(pid) = state.windows.get(&child_id).and_then(|w| w.parent_win_id) else {
                    return;
                };
                if let Some(pwin) = state.windows.get_mut(&pid) {
                    pwin.subsurfaces.retain(|&id| id != child_id);
                    if sib_id == pid {
                        pwin.subsurfaces.insert(0, child_id);
                    } else if let Some(pos) = pwin.subsurfaces.iter().position(|&id| id == sib_id) {
                        pwin.subsurfaces.insert(pos, child_id);
                    } else {
                        pwin.subsurfaces.insert(0, child_id);
                    }
                }
            }
            wl_subsurface::Request::Destroy => {
                if let Some(pid) = state.detach_subsurface(child_id) {
                    let root = state
                        .windows
                        .get(&pid)
                        .filter(|w| w.created && w.parent_win_id.is_none())
                        .map(|_| pid)
                        .or_else(|| state.find_root_created_ancestor(pid));
                    if let Some(root_id) = root {
                        state.composite_and_present_window(root_id);
                    }
                }
            }
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _client: ClientId,
        _resource: &wl_subsurface::WlSubsurface,
        &child_id: &u64,
    ) {
        if let Some(pid) = state.detach_subsurface(child_id) {
            let root = state
                .windows
                .get(&pid)
                .filter(|w| w.created && w.parent_win_id.is_none())
                .map(|_| pid)
                .or_else(|| state.find_root_created_ancestor(pid));
            if let Some(root_id) = root {
                state.composite_and_present_window(root_id);
            }
        }
    }
}

impl Dispatch<wl_region::WlRegion, ()> for CompState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &wl_region::WlRegion,
        _request: wl_region::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for CompState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &wl_callback::WlCallback,
        _request: wl_callback::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
    }
}

impl Dispatch<wl_surface::WlSurface, u64> for CompState {
    fn request(
        state: &mut Self,
        _client: &Client,
        _resource: &wl_surface::WlSurface,
        request: wl_surface::Request,
        &win_id: &u64,
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_surface::Request::Attach { buffer, .. } => {
                if let Some(win) = state.windows.get_mut(&win_id) {
                    win.pending_buffer = Some(buffer);
                }
            }
            wl_surface::Request::Damage {
                x,
                y,
                width,
                height,
            } => {
                if let Some(win) = state.windows.get_mut(&win_id) {
                    accum_raw_damage(&mut win.pending_surface_damage, x, y, width, height);
                    win.pending_damage_seen = true;
                }
            }
            wl_surface::Request::DamageBuffer {
                x,
                y,
                width,
                height,
            } => {
                if let Some(win) = state.windows.get_mut(&win_id) {
                    accum_raw_damage(&mut win.pending_buffer_damage, x, y, width, height);
                    win.pending_damage_seen = true;
                }
            }
            wl_surface::Request::SetBufferScale { scale } => {
                if scale >= 1 {
                    if let Some(win) = state.windows.get_mut(&win_id) {
                        win.buffer_scale = scale;
                    }
                }
            }
            wl_surface::Request::Frame { callback } => {
                let cb = data_init.init(callback, ());
                if let Some(win) = state.windows.get_mut(&win_id) {
                    win.pending_callbacks.push(cb);
                } else {
                    cb.done(state.now_msec());
                }
            }
            wl_surface::Request::Commit => {
                let now_ms = state.now_msec();
                let (pending_buf, should_send_init_cfg, should_fire_empty) = {
                    let Some(win) = state.windows.get_mut(&win_id) else {
                        return;
                    };
                    let mut p = std::mem::take(&mut win.pending_callbacks);
                    win.active_callbacks.append(&mut p);
                    let pb = win.pending_buffer.take();
                    match pb {
                        None => {
                            let (init_cfg, fire_empty) = empty_commit_actions(
                                win.initial_configure_sent,
                                win.xdg_toplevel.is_some(),
                                win.present_ready,
                                win.created,
                            );
                            (None, init_cfg, fire_empty)
                        }
                        Some(None) => {
                            let (init_cfg, fire_empty) = empty_commit_actions(
                                win.initial_configure_sent,
                                win.xdg_toplevel.is_some(),
                                win.present_ready,
                                win.created,
                            );
                            (Some(None), init_cfg, fire_empty)
                        }
                        Some(b) => (Some(b), false, false),
                    }
                };

                if pending_buf.is_none() {
                    if should_send_init_cfg {
                        state.send_toplevel_configure(win_id, 0, 0);
                    }
                    if should_fire_empty {
                        if let Some(win) = state.windows.get_mut(&win_id) {
                            win.fire_active_callbacks(now_ms);
                        }
                    }
                    return;
                }

                let is_sub = state
                    .windows
                    .get(&win_id)
                    .is_some_and(|win| win.is_subsurface || win.is_popup);
                if is_sub {
                    let Some(buffer) = pending_buf.unwrap() else {
                        if let Some(win) = state.windows.get_mut(&win_id) {
                            win.base_rgba.clear();
                            win.base_w = 0;
                            win.base_h = 0;
                            win.fire_active_callbacks(now_ms);
                        }
                        if let Some(root_id) = state.find_root_created_ancestor(win_id) {
                            state.composite_and_present_window(root_id);
                        }
                        return;
                    };
                    let Some(shm_data) = buffer.data::<Arc<ShmBufferData>>().cloned() else {
                        buffer.release();
                        if let Some(win) = state.windows.get_mut(&win_id) {
                            win.fire_active_callbacks(now_ms);
                        }
                        return;
                    };
                    let (sw, sh) = (shm_data.width, shm_data.height);
                    let updated = if let Some(win) = state.windows.get_mut(&win_id) {
                        let pool_guard = shm_data.pool.lock().unwrap();
                        let min_end = shm_data
                            .offset
                            .saturating_add(
                                shm_data
                                    .stride
                                    .saturating_mul(sh.saturating_sub(1) as usize),
                            )
                            .saturating_add((sw as usize) * 4);
                        let ok = sw > 0 && sh > 0 && min_end <= pool_guard.len;
                        if ok {
                            let src_slice = unsafe {
                                std::slice::from_raw_parts(
                                    pool_guard.map.add(shm_data.offset),
                                    pool_guard.len - shm_data.offset,
                                )
                            };
                            let dst_stride = (sw as usize) * 4;
                            let needed = dst_stride * (sh as usize);
                            if win.base_rgba.len() != needed {
                                win.base_rgba.resize(needed, 0);
                            }
                            let _ = copy_shm_rect(
                                src_slice,
                                shm_data.stride,
                                &mut win.base_rgba[..needed],
                                dst_stride,
                                0,
                                0,
                                sw as usize,
                                sh as usize,
                                shm_data.fmt,
                                false,
                            );
                            win.base_w = sw;
                            win.base_h = sh;
                            win.width = sw;
                            win.height = sh;
                        }
                        drop(pool_guard);
                        buffer.release();
                        win.fire_active_callbacks(now_ms);
                        ok
                    } else {
                        buffer.release();
                        false
                    };
                    if updated {
                        if let Some(root_id) = state.find_root_created_ancestor(win_id) {
                            state.composite_and_present_window(root_id);
                        }
                    }
                    return;
                }

                let Some(buffer) = pending_buf.unwrap() else {
                    if should_send_init_cfg {
                        state.send_toplevel_configure(win_id, 0, 0);
                    }
                    let unmap_xw = state.windows.get(&win_id).is_some_and(|win| {
                        win.is_xwayland_surface && win.xdg_toplevel.is_none() && win.created
                    });
                    if unmap_xw {
                        if let Some(win) = state.windows.get_mut(&win_id) {
                            win.close_present();
                        }
                        state.send_window_destroy(win_id);
                        if let Some(win) = state.windows.get_mut(&win_id) {
                            win.created = false;
                            win.destroyed_sent = false;
                        }
                    }
                    if should_fire_empty || unmap_xw {
                        if let Some(win) = state.windows.get_mut(&win_id) {
                            win.fire_active_callbacks(now_ms);
                        }
                    }
                    return;
                };

                let dmabuf_opt = buffer.data::<Arc<DmabufBufferData>>().cloned();
                let shm_opt = if dmabuf_opt.is_none() {
                    buffer.data::<Arc<ShmBufferData>>().cloned()
                } else {
                    None
                };
                let Some((w, h)) = dmabuf_opt
                    .as_ref()
                    .map(|d| (d.width, d.height))
                    .or_else(|| shm_opt.as_ref().map(|s| (s.width, s.height)))
                else {
                    buffer.release();
                    if let Some(win) = state.windows.get_mut(&win_id) {
                        win.fire_active_callbacks(now_ms);
                    }
                    return;
                };
                let (cx, cy, eff_w, eff_h) = {
                    let Some(win) = state.windows.get_mut(&win_id) else {
                        buffer.release();
                        return;
                    };
                    if let Some(g) = win.pending_geom.take() {
                        win.geom = Some(g);
                    }
                    compute_crop_rect(w, h, win.geom, win.buffer_scale, win.viewport_dst)
                };
                let (need_create, is_rootless_xw_create) = match state.windows.get(&win_id) {
                    Some(win) if !win.created && win.is_presentable(eff_w, eff_h) => {
                        (true, win.xdg_toplevel.is_none() && win.is_xwayland_surface)
                    }
                    _ => (false, false),
                };
                if need_create {
                    if is_rootless_xw_create {
                        let proto_id = state
                            .windows
                            .get(&win_id)
                            .map(|w| w.surface.id().protocol_id());
                        let cached_title = proto_id
                            .and_then(|sid| state.xwayland.title_for_surface(sid))
                            .map(str::to_string);
                        if let Some(win) = state.windows.get_mut(&win_id) {
                            if win.title.is_empty() {
                                win.title =
                                    cached_title.unwrap_or_else(|| "X11 Window".to_string());
                            }
                            let cid = win.client_id.clone();
                            let surf = win.surface.clone();
                            for out in &state.outputs {
                                if state.dh.get_client(out.id()).is_ok_and(|c| c.id() == cid) {
                                    surf.enter(out);
                                }
                            }
                        }
                    }
                    state.send_window_create(win_id, eff_w, eff_h);
                } else if state
                    .windows
                    .get(&win_id)
                    .is_some_and(|win| win.is_xwayland_surface && !win.created)
                {
                    buffer.release();
                    if let Some(win) = state.windows.get_mut(&win_id) {
                        win.fire_active_callbacks(now_ms);
                    }
                    return;
                }

                let mut should_set_focus = false;
                let mut resize_req: Option<(u64, u32, u32)> = None;
                let mut zc_resize_notify: Option<(u64, u32, u32)> = None;
                let mut reconnect_token: Option<u64> = None;
                let mut need_composite = false;
                if let Some(dmabuf) = dmabuf_opt {
                    if let Some(win) = state.windows.get_mut(&win_id) {
                        let commit_damage = win.compute_commit_damage(w, h, cx, cy, eff_w, eff_h);
                        let need_resize = win.created
                            && (win.present_ready || win.present_fd >= 0)
                            && (eff_w != win.width
                                || eff_h != win.height
                                || (win.present_ready
                                    && (eff_w != win.meta.width || eff_h != win.meta.height)));
                        if dmabuf.ahb_token != 0 {
                            if win.present_ready
                                && win.swapchain_mode
                                && win.host_supports_ahb_zero_copy
                            {
                                // Seamless zero-copy resize: keep swapchain alive and notify host dims.
                                let eff_dmg = if eff_w != win.width || eff_h != win.height {
                                    zc_resize_notify = Some((win.token, eff_w, eff_h));
                                    DamageRect::full(eff_w, eff_h)
                                } else {
                                    commit_damage
                                };
                                win.width = eff_w;
                                win.height = eff_h;
                                if let Some(slot) = win.acquire_free_swap_slot() {
                                    win.release_retained_swap_buf();
                                    win.present_dmabuf_zero_copy(
                                        slot, buffer, &dmabuf, eff_w, eff_h, eff_dmg,
                                    );
                                    win.fire_active_callbacks(now_ms);
                                } else {
                                    let retained = RetainedSwapBuffer {
                                        buffer,
                                        payload: RetainedPayload::Dmabuf(dmabuf),
                                        cx,
                                        cy,
                                        eff_w,
                                        eff_h,
                                    };
                                    if let Some(old) = win.retained_swap_buf.replace(retained) {
                                        old.buffer.release();
                                    }
                                }
                            } else if need_resize {
                                win.release_retained_swap_buf();
                                win.width = eff_w;
                                win.height = eff_h;
                                win.resize_retries = 0;
                                let token = win.token;
                                win.close_present();
                                win.retained_swap_buf = Some(RetainedSwapBuffer {
                                    buffer,
                                    payload: RetainedPayload::Dmabuf(dmabuf),
                                    cx,
                                    cy,
                                    eff_w,
                                    eff_h,
                                });
                                resize_req = Some((token, eff_w, eff_h));
                            } else if !win.present_ready && win.present_fd >= 0 {
                                let retained = RetainedSwapBuffer {
                                    buffer,
                                    payload: RetainedPayload::Dmabuf(dmabuf),
                                    cx,
                                    cy,
                                    eff_w,
                                    eff_h,
                                };
                                if let Some(old) = win.retained_swap_buf.replace(retained) {
                                    old.buffer.release();
                                }
                            } else if !win.present_ready
                                && win.present_fd < 0
                                && win.created
                                && !win.destroyed_sent
                            {
                                let retained = RetainedSwapBuffer {
                                    buffer,
                                    payload: RetainedPayload::Dmabuf(dmabuf),
                                    cx,
                                    cy,
                                    eff_w,
                                    eff_h,
                                };
                                if let Some(old) = win.retained_swap_buf.replace(retained) {
                                    old.buffer.release();
                                }
                                reconnect_token = Some(win.token);
                            } else {
                                buffer.release();
                                win.fire_active_callbacks(now_ms);
                            }
                            win.width = eff_w;
                            win.height = eff_h;
                            should_set_focus = true;
                        } else if !dmabuf.map.is_null() {
                            let src_off = dmabuf
                                .offset
                                .saturating_add((cy as usize).saturating_mul(dmabuf.stride))
                                .saturating_add((cx as usize).saturating_mul(4));
                            let min_end = src_off
                                .saturating_add(dmabuf.stride.saturating_mul(eff_h as usize - 1))
                                .saturating_add((eff_w as usize) * 4);
                            if min_end <= dmabuf.map_len {
                                let src_slice = unsafe {
                                    std::slice::from_raw_parts(
                                        dmabuf.map.add(src_off),
                                        dmabuf.map_len - src_off,
                                    )
                                };
                                if win.present_ready && win.swapchain_mode {
                                    win.record_damage(commit_damage);
                                    if let Some(slot) = win.acquire_free_swap_slot() {
                                        win.release_retained_swap_buf();
                                        let copy_w = eff_w.min(win.meta.width);
                                        let copy_h = eff_h.min(win.meta.height);
                                        let dst_stride = win.meta.stride_bytes as usize;
                                        let dst_len = win.swap_slots[slot].size;
                                        let dst_ptr = win.swap_slots[slot].map;
                                        if !dst_ptr.is_null()
                                            && dst_stride * (copy_h as usize) <= dst_len
                                        {
                                            let dst_slice = unsafe {
                                                std::slice::from_raw_parts_mut(dst_ptr, dst_len)
                                            };
                                            let fmt_flags = shm_frame_flags(
                                                dmabuf.shm_fmt,
                                                win.host_supports_bgra,
                                            );
                                            let (copy_rect, frame_dmg) = plan_slot_update(
                                                win.swap_slots[slot].initialized,
                                                win.swap_slots[slot].last_fmt_flags,
                                                win.swap_slots[slot].dirty,
                                                fmt_flags,
                                                copy_w,
                                                copy_h,
                                                win.unpresented_damage,
                                            );
                                            let frame_flags = copy_shm_rect(
                                                src_slice,
                                                dmabuf.stride,
                                                dst_slice,
                                                dst_stride,
                                                copy_rect.x0 as usize,
                                                copy_rect.y0 as usize,
                                                copy_rect.width() as usize,
                                                copy_rect.height() as usize,
                                                dmabuf.shm_fmt,
                                                win.host_supports_bgra,
                                            );
                                            win.swap_slots[slot].initialized = true;
                                            win.swap_slots[slot].dirty = None;
                                            win.swap_slots[slot].last_fmt_flags = frame_flags;
                                            win.unpresented_damage = None;
                                            let dmg_flag =
                                                win.write_slot_damage_trailer(slot, frame_dmg);
                                            let _ = win
                                                .send_present_frame(slot, frame_flags | dmg_flag);
                                        }
                                    }
                                } else {
                                    win.stage_shm_frame(
                                        src_slice,
                                        dmabuf.stride,
                                        eff_w,
                                        eff_h,
                                        dmabuf.shm_fmt,
                                    );
                                }
                            }
                            buffer.release();
                            win.fire_active_callbacks(now_ms);
                            win.width = eff_w;
                            win.height = eff_h;
                            should_set_focus = true;
                        } else {
                            buffer.release();
                            win.fire_active_callbacks(now_ms);
                        }
                    }
                } else if let (Some(shm_data), Some(win)) =
                    (shm_opt, state.windows.get_mut(&win_id))
                {
                    let commit_damage = win.compute_commit_damage(w, h, cx, cy, eff_w, eff_h);
                    let has_subsurfaces = !win.subsurfaces.is_empty();
                    let pool_guard = shm_data.pool.lock().unwrap();
                    let src_off = shm_data
                        .offset
                        .saturating_add((cy as usize).saturating_mul(shm_data.stride))
                        .saturating_add((cx as usize).saturating_mul(4));
                    let min_end = src_off
                        .saturating_add(shm_data.stride.saturating_mul(eff_h as usize - 1))
                        .saturating_add((eff_w as usize) * 4);
                    if min_end <= pool_guard.len {
                        let src_slice = unsafe {
                            std::slice::from_raw_parts(
                                pool_guard.map.add(src_off),
                                pool_guard.len - src_off,
                            )
                        };
                        let need_resize = win.created
                            && (win.present_ready || win.present_fd >= 0)
                            && (eff_w != win.width
                                || eff_h != win.height
                                || (win.present_ready
                                    && (eff_w != win.meta.width || eff_h != win.meta.height)));
                        if has_subsurfaces {
                            win.release_retained_swap_buf();
                            let dst_stride = (eff_w as usize) * 4;
                            let needed = dst_stride * (eff_h as usize);
                            if win.base_rgba.len() != needed {
                                win.base_rgba.resize(needed, 0);
                            }
                            let _ = copy_shm_rect(
                                src_slice,
                                shm_data.stride,
                                &mut win.base_rgba[..needed],
                                dst_stride,
                                0,
                                0,
                                eff_w as usize,
                                eff_h as usize,
                                shm_data.fmt,
                                false,
                            );
                            win.base_w = eff_w;
                            win.base_h = eff_h;
                            if need_resize {
                                win.width = eff_w;
                                win.height = eff_h;
                                win.resize_retries = 0;
                                let token = win.token;
                                win.close_present();
                                resize_req = Some((token, eff_w, eff_h));
                            }
                            need_composite = true;
                            buffer.release();
                            win.fire_active_callbacks(now_ms);
                        } else if need_resize {
                            win.release_retained_swap_buf();
                            win.width = eff_w;
                            win.height = eff_h;
                            win.resize_retries = 0;
                            win.stage_shm_frame(
                                src_slice,
                                shm_data.stride,
                                eff_w,
                                eff_h,
                                shm_data.fmt,
                            );
                            let token = win.token;
                            win.close_present();
                            resize_req = Some((token, eff_w, eff_h));
                            buffer.release();
                            win.fire_active_callbacks(now_ms);
                        } else if win.present_ready
                            && !win.swapchain_mode
                            && !win.present_map.is_null()
                            && !win.trailer.is_null()
                        {
                            let copy_w = eff_w.min(win.meta.width);
                            let copy_h = eff_h.min(win.meta.height);
                            let dst_stride = win.meta.stride_bytes as usize;
                            let dst_len = dst_stride * (win.meta.height as usize);
                            unsafe {
                                let _ = trailer_write_lock(win.trailer);
                                let dst_slice =
                                    std::slice::from_raw_parts_mut(win.present_map, dst_len);
                                let copy_rect = if !win.memfd_initialized {
                                    win.memfd_initialized = true;
                                    DamageRect::full(copy_w, copy_h)
                                } else {
                                    commit_damage.clamp(copy_w, copy_h)
                                };
                                let _ = copy_shm_rect(
                                    src_slice,
                                    shm_data.stride,
                                    dst_slice,
                                    dst_stride,
                                    copy_rect.x0 as usize,
                                    copy_rect.y0 as usize,
                                    copy_rect.width() as usize,
                                    copy_rect.height() as usize,
                                    shm_data.fmt,
                                    false,
                                );
                                (*win.trailer).magic = MAGIC_TRLR;
                                (*win.trailer).content_width = copy_w;
                                (*win.trailer).content_height = copy_h;
                                let seq = core::sync::atomic::AtomicU32::from_ptr(
                                    ptr::addr_of_mut!((*win.trailer).compositor_seq),
                                );
                                seq.fetch_add(1, Ordering::Release);
                                trailer_write_unlock(win.trailer);

                                if win.present_fd >= 0 {
                                    let ack = PRESENT_ACK;
                                    let _ = libc::send(
                                        win.present_fd,
                                        (&ack as *const u8).cast(),
                                        1,
                                        libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
                                    );
                                }
                            }
                            buffer.release();
                            win.fire_active_callbacks(now_ms);
                        } else if win.present_ready && win.swapchain_mode {
                            win.record_damage(commit_damage);
                            if let Some(slot) = win.acquire_free_swap_slot() {
                                win.release_retained_swap_buf();
                                let copy_w = eff_w.min(win.meta.width);
                                let copy_h = eff_h.min(win.meta.height);
                                let dst_stride = win.meta.stride_bytes as usize;
                                let dst_len = win.swap_slots[slot].size;
                                let dst_ptr = win.swap_slots[slot].map;
                                if !dst_ptr.is_null() && dst_stride * (copy_h as usize) <= dst_len {
                                    let dst_slice =
                                        unsafe { std::slice::from_raw_parts_mut(dst_ptr, dst_len) };
                                    let fmt_flags =
                                        shm_frame_flags(shm_data.fmt, win.host_supports_bgra);
                                    let (copy_rect, frame_dmg) = plan_slot_update(
                                        win.swap_slots[slot].initialized,
                                        win.swap_slots[slot].last_fmt_flags,
                                        win.swap_slots[slot].dirty,
                                        fmt_flags,
                                        copy_w,
                                        copy_h,
                                        win.unpresented_damage,
                                    );
                                    let frame_flags = copy_shm_rect(
                                        src_slice,
                                        shm_data.stride,
                                        dst_slice,
                                        dst_stride,
                                        copy_rect.x0 as usize,
                                        copy_rect.y0 as usize,
                                        copy_rect.width() as usize,
                                        copy_rect.height() as usize,
                                        shm_data.fmt,
                                        win.host_supports_bgra,
                                    );
                                    win.swap_slots[slot].initialized = true;
                                    win.swap_slots[slot].dirty = None;
                                    win.swap_slots[slot].last_fmt_flags = frame_flags;
                                    win.unpresented_damage = None;
                                    let dmg_flag = win.write_slot_damage_trailer(slot, frame_dmg);
                                    let _ = win.send_present_frame(slot, frame_flags | dmg_flag);
                                }
                                buffer.release();
                                win.fire_active_callbacks(now_ms);
                            } else {
                                // All 3 slots in flight; retain latest wl_buffer without copying.
                                drop(pool_guard);
                                let retained = RetainedSwapBuffer {
                                    buffer,
                                    payload: RetainedPayload::Shm(shm_data),
                                    cx,
                                    cy,
                                    eff_w,
                                    eff_h,
                                };
                                if let Some(old) = win.retained_swap_buf.replace(retained) {
                                    old.buffer.release();
                                }
                                win.width = eff_w;
                                win.height = eff_h;
                                should_set_focus = true;
                                if should_set_focus && state.focused_win.is_none() {
                                    state.set_focus(Some(win_id));
                                }
                                return;
                            }
                        } else {
                            win.stage_shm_frame(
                                src_slice,
                                shm_data.stride,
                                eff_w,
                                eff_h,
                                shm_data.fmt,
                            );
                            buffer.release();
                            if win.created
                                && !win.destroyed_sent
                                && !win.present_ready
                                && win.present_fd < 0
                            {
                                reconnect_token = Some(win.token);
                            }
                            if win.present_fd < 0 {
                                win.fire_active_callbacks(now_ms);
                            }
                        }
                        should_set_focus = true;
                    } else {
                        buffer.release();
                        win.fire_active_callbacks(now_ms);
                    }
                    drop(pool_guard);
                    win.width = eff_w;
                    win.height = eff_h;
                }

                if need_composite {
                    state.composite_and_present_window(win_id);
                }

                if let Some((token, rw, rh)) = zc_resize_notify {
                    state.send_window_resize(token, rw, rh);
                }

                if let Some((token, rw, rh)) = resize_req {
                    state.send_window_resize(token, rw, rh);
                    state.start_present_handshake(win_id, token);
                } else if let Some(token) = reconnect_token {
                    state.start_present_handshake(win_id, token);
                }

                if should_set_focus && state.focused_win.is_none() {
                    state.set_focus(Some(win_id));
                }
            }
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _client: ClientId,
        _resource: &wl_surface::WlSurface,
        &win_id: &u64,
    ) {
        state.cleanup_window(win_id);
    }
}

// ---- wl_shm / wl_shm_pool / wl_buffer ----
impl GlobalDispatch<wl_shm::WlShm, ()> for CompState {
    fn bind(
        _state: &mut Self,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<wl_shm::WlShm>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let shm = data_init.init(resource, ());
        shm.format(wl_shm::Format::Argb8888);
        shm.format(wl_shm::Format::Xrgb8888);
        shm.format(wl_shm::Format::Abgr8888);
        shm.format(wl_shm::Format::Xbgr8888);
    }
}

impl Dispatch<wl_shm::WlShm, ()> for CompState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        shm: &wl_shm::WlShm,
        request: wl_shm::Request,
        _data: &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let wl_shm::Request::CreatePool { id, fd, size } = request {
            match ShmPoolData::new(fd, size) {
                Ok(pool) => {
                    data_init.init(id, Arc::new(Mutex::new(pool)));
                }
                Err(()) => {
                    shm.post_error(wl_shm::Error::InvalidFd, "invalid shm pool fd or size");
                }
            }
        }
    }
}

impl Dispatch<wl_shm_pool::WlShmPool, Arc<Mutex<ShmPoolData>>> for CompState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        pool_res: &wl_shm_pool::WlShmPool,
        request: wl_shm_pool::Request,
        pool_arc: &Arc<Mutex<ShmPoolData>>,
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_shm_pool::Request::CreateBuffer {
                id,
                offset,
                width,
                height,
                stride,
                format,
            } => {
                let fmt = match format {
                    WEnum::Value(wl_shm::Format::Argb8888) => ShmPixelFormat::Bgra,
                    WEnum::Value(wl_shm::Format::Xrgb8888) => ShmPixelFormat::Bgrx,
                    WEnum::Value(wl_shm::Format::Abgr8888) => ShmPixelFormat::Rgba,
                    WEnum::Value(wl_shm::Format::Xbgr8888) => ShmPixelFormat::Rgbx,
                    _ => {
                        pool_res
                            .post_error(wl_shm::Error::InvalidFormat, "unsupported wl_shm format");
                        return;
                    }
                };
                if width <= 0 || height <= 0 || offset < 0 || stride < width * 4 {
                    pool_res.post_error(wl_shm::Error::InvalidStride, "invalid buffer geometry");
                    return;
                }
                let off_u = offset as usize;
                let w_u = width as usize;
                let h_u = height as usize;
                let s_u = stride as usize;
                let min_end = s_u
                    .checked_mul(h_u - 1)
                    .and_then(|v| v.checked_add(w_u.checked_mul(4)?))
                    .and_then(|v| v.checked_add(off_u));
                let pool_len = pool_arc.lock().unwrap().len;
                let Some(end) = min_end else {
                    pool_res.post_error(wl_shm::Error::InvalidStride, "buffer size overflow");
                    return;
                };
                if end > pool_len {
                    pool_res
                        .post_error(wl_shm::Error::InvalidStride, "buffer exceeds shm pool size");
                    return;
                }
                let buf_data = Arc::new(ShmBufferData {
                    pool: Arc::clone(pool_arc),
                    offset: off_u,
                    width: width as u32,
                    height: height as u32,
                    stride: s_u,
                    fmt,
                });
                data_init.init(id, buf_data);
            }
            wl_shm_pool::Request::Resize { size }
                if pool_arc.lock().unwrap().resize(size).is_err() =>
            {
                pool_res.post_error(wl_shm::Error::InvalidFd, "invalid shm pool resize");
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, Arc<ShmBufferData>> for CompState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &wl_buffer::WlBuffer,
        _request: wl_buffer::Request,
        _data: &Arc<ShmBufferData>,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
    }
}

// ---- zwp_linux_dmabuf_v1 / zwp_linux_buffer_params_v1 ----
impl GlobalDispatch<zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1, ()> for CompState {
    fn bind(
        _state: &mut Self,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let dmabuf = data_init.init(resource, ());
        let fmts = [
            DRM_FORMAT_ABGR8888,
            DRM_FORMAT_XBGR8888,
            DRM_FORMAT_ARGB8888,
            DRM_FORMAT_XRGB8888,
        ];
        let mods = [
            DRM_FORMAT_MOD_LINEAR,
            DRM_FORMAT_MOD_INVALID,
            CARACAL_DMABUF_MOD_VENDOR,
        ];
        for fmt in fmts {
            dmabuf.format(fmt);
            if dmabuf.version() >= 3 {
                for m in mods {
                    dmabuf.modifier(fmt, (m >> 32) as u32, m as u32);
                }
            }
        }
    }
}

impl Dispatch<zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1, ()> for CompState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
        request: zwp_linux_dmabuf_v1::Request,
        _data: &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_linux_dmabuf_v1::Request::CreateParams { params_id } = request {
            data_init.init(
                params_id,
                Arc::new(Mutex::new(DmabufParamsState::default())),
            );
        }
    }
}

impl Dispatch<zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1, Arc<Mutex<DmabufParamsState>>>
    for CompState
{
    fn request(
        _state: &mut Self,
        client: &Client,
        params: &zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1,
        request: zwp_linux_buffer_params_v1::Request,
        params_arc: &Arc<Mutex<DmabufParamsState>>,
        dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            zwp_linux_buffer_params_v1::Request::Add {
                fd,
                plane_idx,
                offset,
                stride,
                modifier_hi,
                modifier_lo,
            } => {
                let mut guard = params_arc.lock().unwrap();
                if guard.used {
                    params.post_error(
                        zwp_linux_buffer_params_v1::Error::AlreadyUsed,
                        "dmabuf params already used",
                    );
                    return;
                }
                if plane_idx == 0 {
                    let modifier = ((modifier_hi as u64) << 32) | (modifier_lo as u64);
                    guard.plane0 = Some(DmabufPlane {
                        fd,
                        offset,
                        stride,
                        modifier,
                    });
                } else {
                    drop(fd);
                }
            }
            zwp_linux_buffer_params_v1::Request::Create {
                width,
                height,
                format,
                ..
            } => {
                let plane = {
                    let mut guard = params_arc.lock().unwrap();
                    if guard.used {
                        params.post_error(
                            zwp_linux_buffer_params_v1::Error::AlreadyUsed,
                            "dmabuf params already used",
                        );
                        return;
                    }
                    guard.used = true;
                    guard.plane0.take()
                };
                let (Some(plane), Some(shm_fmt)) = (plane, drm_format_to_shm(format)) else {
                    params.failed();
                    return;
                };
                if width <= 0 || height <= 0 || plane.stride < (width as u32) * 4 {
                    params.failed();
                    return;
                }
                let Ok(buf_data) = DmabufBufferData::from_plane(
                    plane,
                    width as u32,
                    height as u32,
                    format,
                    shm_fmt,
                ) else {
                    params.failed();
                    return;
                };
                let Ok(buf) = client
                    .create_resource::<wl_buffer::WlBuffer, Arc<DmabufBufferData>, CompState>(
                        dh,
                        1,
                        Arc::new(buf_data),
                    )
                else {
                    params.failed();
                    return;
                };
                params.created(&buf);
            }
            zwp_linux_buffer_params_v1::Request::CreateImmed {
                buffer_id,
                width,
                height,
                format,
                ..
            } => {
                let plane = {
                    let mut guard = params_arc.lock().unwrap();
                    if guard.used {
                        params.post_error(
                            zwp_linux_buffer_params_v1::Error::AlreadyUsed,
                            "dmabuf params already used",
                        );
                        return;
                    }
                    guard.used = true;
                    guard.plane0.take()
                };
                let (Some(plane), Some(shm_fmt)) = (plane, drm_format_to_shm(format)) else {
                    params.post_error(
                        zwp_linux_buffer_params_v1::Error::InvalidFormat,
                        "unsupported dmabuf format",
                    );
                    return;
                };
                if width <= 0 || height <= 0 || plane.stride < (width as u32) * 4 {
                    params.post_error(
                        zwp_linux_buffer_params_v1::Error::InvalidDimensions,
                        "invalid dmabuf geometry",
                    );
                    return;
                }
                let Ok(buf_data) = DmabufBufferData::from_plane(
                    plane,
                    width as u32,
                    height as u32,
                    format,
                    shm_fmt,
                ) else {
                    params.post_error(
                        zwp_linux_buffer_params_v1::Error::InvalidWlBuffer,
                        "failed to import dmabuf",
                    );
                    return;
                };
                data_init.init(buffer_id, Arc::new(buf_data));
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, Arc<DmabufBufferData>> for CompState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &wl_buffer::WlBuffer,
        _request: wl_buffer::Request,
        _data: &Arc<DmabufBufferData>,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
    }
}

// ---- xdg_wm_base / xdg_positioner / xdg_surface / xdg_toplevel ----
impl GlobalDispatch<xdg_wm_base::XdgWmBase, ()> for CompState {
    fn bind(
        _state: &mut Self,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<xdg_wm_base::XdgWmBase>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for CompState {
    fn request(
        state: &mut Self,
        _client: &Client,
        _resource: &xdg_wm_base::XdgWmBase,
        request: xdg_wm_base::Request,
        _data: &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            xdg_wm_base::Request::CreatePositioner { id } => {
                data_init.init(id, Mutex::new(PositionerState::default()));
            }
            xdg_wm_base::Request::GetXdgSurface { id, surface } => {
                let win_id = surface.data::<u64>().copied().unwrap_or(0);
                let xs = data_init.init(id, win_id);
                if let Some(win) = state.windows.get_mut(&win_id) {
                    win.xdg_surface = Some(xs);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<xdg_positioner::XdgPositioner, Mutex<PositionerState>> for CompState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &xdg_positioner::XdgPositioner,
        request: xdg_positioner::Request,
        data: &Mutex<PositionerState>,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        let mut p = data.lock().unwrap();
        match request {
            xdg_positioner::Request::SetSize { width, height } => {
                p.width = width;
                p.height = height;
            }
            xdg_positioner::Request::SetAnchorRect {
                x,
                y,
                width,
                height,
            } => {
                p.anchor_x = x;
                p.anchor_y = y;
                p.anchor_w = width;
                p.anchor_h = height;
            }
            xdg_positioner::Request::SetAnchor {
                anchor: WEnum::Value(a),
            } => {
                p.anchor = a as u32;
            }
            xdg_positioner::Request::SetGravity {
                gravity: WEnum::Value(g),
            } => {
                p.gravity = g as u32;
            }
            xdg_positioner::Request::SetConstraintAdjustment {
                constraint_adjustment: WEnum::Value(c),
            } => {
                p.constraint_adj = c.bits();
            }
            xdg_positioner::Request::SetOffset { x, y } => {
                p.offset_x = x;
                p.offset_y = y;
            }
            _ => {}
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, u64> for CompState {
    fn request(
        state: &mut Self,
        _client: &Client,
        _resource: &xdg_surface::XdgSurface,
        request: xdg_surface::Request,
        &win_id: &u64,
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            xdg_surface::Request::GetToplevel { id } => {
                let tl = data_init.init(id, win_id);
                if let Some(win) = state.windows.get_mut(&win_id) {
                    win.xdg_toplevel = Some(tl);
                    let cid = win.client_id.clone();
                    let surf = win.surface.clone();
                    for out in &state.outputs {
                        if state.dh.get_client(out.id()).is_ok_and(|c| c.id() == cid) {
                            surf.enter(out);
                        }
                    }
                }
            }
            xdg_surface::Request::GetPopup {
                id,
                parent,
                positioner,
            } => {
                let popup = data_init.init(id, win_id);
                let pos = positioner
                    .data::<Mutex<PositionerState>>()
                    .map(|m| *m.lock().unwrap())
                    .unwrap_or_default();
                let parent_id = parent
                    .and_then(|p| p.data::<u64>().copied())
                    .or(state.focused_win);
                let (pw_parent, ph_parent) = parent_id
                    .and_then(|pid| state.windows.get(&pid))
                    .map(|w| (w.width as i32, w.height as i32))
                    .unwrap_or((
                        state.display_metrics.width as i32,
                        state.display_metrics.height as i32,
                    ));
                let (px, py, pw, ph) = compute_popup_rect(&pos, pw_parent, ph_parent);
                let serial = state.next_serial();
                if let Some(pid) = parent_id {
                    if pid != win_id {
                        if let Some(win) = state.windows.get_mut(&win_id) {
                            win.xdg_popup = Some(popup.clone());
                            win.is_popup = true;
                            win.parent_win_id = Some(pid);
                            win.sub_x = px;
                            win.sub_y = py;
                            win.width = pw as u32;
                            win.height = ph as u32;
                        }
                        if let Some(pwin) = state.windows.get_mut(&pid) {
                            if !pwin.subsurfaces.contains(&win_id) {
                                pwin.subsurfaces.push(win_id);
                            }
                        }
                    }
                } else if let Some(win) = state.windows.get_mut(&win_id) {
                    win.xdg_popup = Some(popup.clone());
                    win.is_popup = true;
                }
                popup.configure(px, py, pw, ph);
                if let Some(xs) = state
                    .windows
                    .get(&win_id)
                    .and_then(|w| w.xdg_surface.as_ref())
                {
                    xs.configure(serial);
                }
                if let Some(win) = state.windows.get_mut(&win_id) {
                    win.initial_configure_sent = true;
                }
            }
            xdg_surface::Request::SetWindowGeometry {
                x,
                y,
                width,
                height,
            } if width > 0 && height > 0 => {
                if let Some(win) = state.windows.get_mut(&win_id) {
                    win.pending_geom = Some((x, y, width, height));
                }
            }
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _client: ClientId,
        _resource: &xdg_surface::XdgSurface,
        &win_id: &u64,
    ) {
        if let Some(win) = state.windows.get_mut(&win_id) {
            win.xdg_surface = None;
        }
    }
}

impl Dispatch<xdg_popup::XdgPopup, u64> for CompState {
    fn request(
        state: &mut Self,
        _client: &Client,
        resource: &xdg_popup::XdgPopup,
        request: xdg_popup::Request,
        &win_id: &u64,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            xdg_popup::Request::Grab { .. } => {
                if let Some(win) = state.windows.get_mut(&win_id) {
                    win.popup_grab = true;
                }
                if !state.active_popup_grabs.contains(&win_id) {
                    state.active_popup_grabs.push(win_id);
                }
            }
            xdg_popup::Request::Reposition { positioner, token } => {
                let pos = positioner
                    .data::<Mutex<PositionerState>>()
                    .map(|m| *m.lock().unwrap())
                    .unwrap_or_default();
                let parent_id = state.windows.get(&win_id).and_then(|w| w.parent_win_id);
                let (pw_parent, ph_parent) = parent_id
                    .and_then(|pid| state.windows.get(&pid))
                    .map(|w| (w.width as i32, w.height as i32))
                    .unwrap_or((
                        state.display_metrics.width as i32,
                        state.display_metrics.height as i32,
                    ));
                let (px, py, pw, ph) = compute_popup_rect(&pos, pw_parent, ph_parent);
                let serial = state.next_serial();
                if let Some(win) = state.windows.get_mut(&win_id) {
                    win.sub_x = px;
                    win.sub_y = py;
                    win.width = pw as u32;
                    win.height = ph as u32;
                }
                if resource.version() >= 3 {
                    resource.repositioned(token);
                }
                resource.configure(px, py, pw, ph);
                if let Some(xs) = state
                    .windows
                    .get(&win_id)
                    .and_then(|w| w.xdg_surface.as_ref())
                {
                    xs.configure(serial);
                }
                if let Some(root_id) = state.find_root_created_ancestor(win_id) {
                    state.composite_and_present_window(root_id);
                }
            }
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _client: ClientId,
        _resource: &xdg_popup::XdgPopup,
        &win_id: &u64,
    ) {
        state.active_popup_grabs.retain(|&id| id != win_id);
        let root_id = state.find_root_created_ancestor(win_id);
        if let Some(win) = state.windows.get_mut(&win_id) {
            win.xdg_popup = None;
            win.is_popup = false;
            win.popup_grab = false;
            win.base_rgba.clear();
            win.base_w = 0;
            win.base_h = 0;
        }
        state.detach_subsurface(win_id);
        if let Some(rid) = root_id {
            state.composite_and_present_window(rid);
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, u64> for CompState {
    fn request(
        state: &mut Self,
        _client: &Client,
        _resource: &xdg_toplevel::XdgToplevel,
        request: xdg_toplevel::Request,
        &win_id: &u64,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            xdg_toplevel::Request::SetTitle { title } => {
                if let Some(win) = state.windows.get_mut(&win_id) {
                    win.title = title;
                }
                state.send_window_title(win_id);
            }
            xdg_toplevel::Request::SetAppId { app_id } => {
                if let Some(win) = state.windows.get_mut(&win_id) {
                    win.app_id = app_id;
                }
            }
            xdg_toplevel::Request::SetParent { parent } => {
                let pid = parent.and_then(|p| p.data::<u64>().copied());
                if let Some(win) = state.windows.get_mut(&win_id) {
                    win.toplevel_parent = pid;
                }
            }
            xdg_toplevel::Request::SetMaximized => {
                let (w, h) = state
                    .windows
                    .get_mut(&win_id)
                    .map(|w| {
                        w.is_maximized = true;
                        if w.width == 0 || w.height == 0 {
                            (
                                state.display_metrics.width as i32,
                                state.display_metrics.height as i32,
                            )
                        } else {
                            (w.width as i32, w.height as i32)
                        }
                    })
                    .unwrap_or((0, 0));
                state.send_toplevel_configure(win_id, w, h);
            }
            xdg_toplevel::Request::UnsetMaximized => {
                let (w, h) = state
                    .windows
                    .get_mut(&win_id)
                    .map(|w| {
                        w.is_maximized = false;
                        (w.width as i32, w.height as i32)
                    })
                    .unwrap_or((0, 0));
                state.send_toplevel_configure(win_id, w, h);
            }
            xdg_toplevel::Request::SetFullscreen { .. } => {
                let (w, h) = state
                    .windows
                    .get_mut(&win_id)
                    .map(|w| {
                        w.is_fullscreen = true;
                        (
                            state.display_metrics.width.max(w.width) as i32,
                            state.display_metrics.height.max(w.height) as i32,
                        )
                    })
                    .unwrap_or((0, 0));
                state.send_toplevel_configure(win_id, w, h);
            }
            xdg_toplevel::Request::UnsetFullscreen => {
                let (w, h) = state
                    .windows
                    .get_mut(&win_id)
                    .map(|w| {
                        w.is_fullscreen = false;
                        (w.width as i32, w.height as i32)
                    })
                    .unwrap_or((0, 0));
                state.send_toplevel_configure(win_id, w, h);
            }
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _client: ClientId,
        _resource: &xdg_toplevel::XdgToplevel,
        &win_id: &u64,
    ) {
        if let Some(win) = state.windows.get_mut(&win_id) {
            win.xdg_toplevel = None;
            win.close_present();
        }
        state.send_window_destroy(win_id);
    }
}

// ---- wl_seat / wl_keyboard / wl_pointer / wl_touch ----
impl GlobalDispatch<wl_seat::WlSeat, ()> for CompState {
    fn bind(
        _state: &mut Self,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<wl_seat::WlSeat>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let seat = data_init.init(resource, ());
        seat.capabilities(
            wl_seat::Capability::Pointer
                | wl_seat::Capability::Keyboard
                | wl_seat::Capability::Touch,
        );
        if seat.version() >= 2 {
            seat.name("seat0".to_string());
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for CompState {
    fn request(
        state: &mut Self,
        client: &Client,
        _resource: &wl_seat::WlSeat,
        request: wl_seat::Request,
        _data: &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let cid = client.id();
        match request {
            wl_seat::Request::GetPointer { id } => {
                let pr = data_init.init(id, ());
                let focus_surf = state.focused_win.and_then(|wid| {
                    state
                        .windows
                        .get(&wid)
                        .filter(|w| w.client_id == cid)
                        .map(|w| w.surface.clone())
                });
                if let Some(surf) = focus_surf {
                    let serial = state.next_serial();
                    pr.enter(serial, &surf, state.ptr_x as f64, state.ptr_y as f64);
                    if pr.version() >= 5 {
                        pr.frame();
                    }
                }
                state.pointers.push(SeatPointer {
                    obj_id: pr.id(),
                    client_id: cid,
                    resource: pr,
                });
            }
            wl_seat::Request::GetKeyboard { id } => {
                let kr = data_init.init(id, ());
                state.send_keymap_to(&kr);
                let focus_surf = state.focused_win.and_then(|wid| {
                    state
                        .windows
                        .get(&wid)
                        .filter(|w| w.client_id == cid)
                        .map(|w| w.surface.clone())
                });
                if let Some(surf) = focus_surf {
                    let serial = state.next_serial();
                    kr.enter(serial, &surf, state.kb_mods.pressed_keys_bytes());
                    kr.modifiers(serial, state.kb_mods.depressed, 0, state.kb_mods.locked, 0);
                }
                state.keyboards.push(SeatKeyboard {
                    obj_id: kr.id(),
                    client_id: cid,
                    resource: kr,
                });
            }
            wl_seat::Request::GetTouch { id } => {
                let tr = data_init.init(id, ());
                state.touches.push(SeatTouch {
                    obj_id: tr.id(),
                    client_id: cid,
                    resource: tr,
                });
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for CompState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &wl_keyboard::WlKeyboard,
        _request: wl_keyboard::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(
        state: &mut Self,
        _client: ClientId,
        resource: &wl_keyboard::WlKeyboard,
        _data: &(),
    ) {
        let oid = resource.id();
        state.keyboards.retain(|k| k.obj_id != oid);
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for CompState {
    fn request(
        state: &mut Self,
        _client: &Client,
        _resource: &wl_pointer::WlPointer,
        request: wl_pointer::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        if let wl_pointer::Request::SetCursor {
            surface: Some(surf),
            ..
        } = request
        {
            if let Some(win_id) = surf.data::<u64>().copied() {
                if let Some(win) = state.windows.get_mut(&win_id) {
                    win.is_cursor = true;
                }
            }
        }
    }

    fn destroyed(
        state: &mut Self,
        _client: ClientId,
        resource: &wl_pointer::WlPointer,
        _data: &(),
    ) {
        let oid = resource.id();
        state.pointers.retain(|p| p.obj_id != oid);
    }
}

impl Dispatch<wl_touch::WlTouch, ()> for CompState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &wl_touch::WlTouch,
        _request: wl_touch::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(state: &mut Self, _client: ClientId, resource: &wl_touch::WlTouch, _data: &()) {
        let oid = resource.id();
        state.touches.retain(|t| t.obj_id != oid);
    }
}

// ---- wl_output v4 ----
impl GlobalDispatch<wl_output::WlOutput, ()> for CompState {
    fn bind(
        state: &mut Self,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<wl_output::WlOutput>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let out = data_init.init(resource, ());
        send_output_metrics(&out, &state.display_metrics, true);
        let cid = _client.id();
        for win in state.windows.values() {
            if win.client_id == cid
                && (win.xdg_toplevel.is_some() || (win.is_xwayland_surface && win.created))
            {
                win.surface.enter(&out);
            }
        }
        state.outputs.push(out);
    }
}

impl Dispatch<wl_output::WlOutput, ()> for CompState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &wl_output::WlOutput,
        _request: wl_output::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(state: &mut Self, _client: ClientId, resource: &wl_output::WlOutput, _data: &()) {
        let oid = resource.id();
        state.outputs.retain(|o| o.id() != oid);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 2 {
        match args[1].as_str() {
            "--version-json" => {
                let abi = if cfg!(target_arch = "aarch64") {
                    "arm64"
                } else if cfg!(target_arch = "x86_64") {
                    "amd64"
                } else {
                    "other"
                };
                let mut out = std::io::stdout().lock();
                let _ = std::io::Write::write_fmt(
                    &mut out,
                    format_args!(
                        "{{\"component\":\"caracal-compositor\",\"protoVersion\":{PROTO_VERSION},\"minProtoVersion\":{PROTO_VERSION},\"maxProtoVersion\":{PROTO_VERSION},\"abi\":\"{abi}\"}}\n"
                    ),
                );
                return;
            }
            "--list-quirks" => {
                quirks::print_all_quirks();
                return;
            }
            "--quirk-env" => {
                let Some(app) = args.get(2) else {
                    safe_eprintln!("usage: caracal-compositor --quirk-env <app>");
                    std::process::exit(1);
                };
                if !quirks::print_quirk_env(app) {
                    safe_eprintln!("caracal-compositor: unknown quirk profile '{app}'");
                    std::process::exit(1);
                }
                return;
            }
            _ => {}
        }
    }

    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }

    let mut sig_pipe = [-1 as RawFd; 2];
    if unsafe { libc::pipe2(sig_pipe.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) } != 0 {
        safe_eprintln!("caracal-compositor: pipe2 failed");
        std::process::exit(1);
    }
    SIG_PIPE_WR.store(sig_pipe[1], Ordering::Relaxed);
    unsafe {
        libc::signal(libc::SIGINT, on_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGTERM, on_signal as *const () as libc::sighandler_t);
    }

    let host_dir = env_or("CARACAL_HOST_DIR", "/run/caracal-host/session");
    let xdg_dir = env_or("XDG_RUNTIME_DIR", "/run/xdg");
    let wayland_display = env_or("WAYLAND_DISPLAY", "wayland-0");
    let use_swapchain = std::env::var("CARACAL_PRESENT_SWAPCHAIN").is_ok_and(|v| v == "1");

    if let Ok(c_xdg) = CString::new(Path::new(&xdg_dir).as_os_str().as_bytes()) {
        unsafe {
            let _ = libc::mkdir(c_xdg.as_ptr(), 0o700);
        }
    }
    std::env::set_var("XDG_RUNTIME_DIR", &xdg_dir);

    let mut display: Display<CompState> = match Display::new() {
        Ok(d) => d,
        Err(e) => {
            safe_eprintln!("caracal-compositor: Display::new failed: {e}");
            std::process::exit(1);
        }
    };
    let mut dh = display.handle();

    dh.create_global::<CompState, wl_compositor::WlCompositor, ()>(4, ());
    dh.create_global::<CompState, wl_subcompositor::WlSubcompositor, ()>(1, ());
    dh.create_global::<CompState, wl_shm::WlShm, ()>(1, ());
    dh.create_global::<CompState, zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1, ()>(3, ());
    dh.create_global::<CompState, xdg_wm_base::XdgWmBase, ()>(3, ());
    dh.create_global::<CompState, wl_seat::WlSeat, ()>(5, ());
    dh.create_global::<CompState, wl_output::WlOutput, ()>(4, ());
    dh.create_global::<CompState, wl_data_device_manager::WlDataDeviceManager, ()>(3, ());
    dh.create_global::<CompState, zwp_text_input_manager_v3::ZwpTextInputManagerV3, ()>(1, ());
    create_extension_globals(&mut dh);
    create_tablet_global(&mut dh);

    let listener = match ListeningSocket::bind(&wayland_display) {
        Ok(l) => l,
        Err(e) => {
            safe_eprintln!(
                "caracal-compositor: ListeningSocket::bind({xdg_dir}/{wayland_display}) failed: {e}"
            );
            std::process::exit(1);
        }
    };

    let ctrl_fd = match connect_unix_sock(&host_dir, "ctrl.sock") {
        Some(fd) => {
            set_nonblock(fd);
            fd
        }
        None => {
            safe_eprintln!("caracal-compositor: warning: ctrl.sock unavailable at {host_dir}");
            -1
        }
    };
    let input_fd = match connect_unix_sock(&host_dir, "input.sock") {
        Some(fd) => {
            set_nonblock(fd);
            fd
        }
        None => {
            safe_eprintln!("caracal-compositor: warning: input.sock unavailable at {host_dir}");
            -1
        }
    };

    let xwayland = XwaylandManager::start(&host_dir, &wayland_display);

    let mut state = CompState {
        dh: dh.clone(),
        start: Instant::now(),
        host_dir,
        use_swapchain,
        ctrl_fd,
        input_fd,
        ctrl_rx: Vec::with_capacity(4096),
        input_rx: Vec::with_capacity(4096),
        serial: 0,
        next_win_id: 1,
        next_token: 1,
        display_metrics: CtrlDisplayMetrics {
            width: 1280,
            height: 720,
            dpi: 160,
            scale_fixed16: 0x10000,
            refresh_mhz: 60_000,
            display_id: 0,
        },
        outputs: Vec::new(),
        windows: HashMap::new(),
        window_order: Vec::new(),
        keyboards: Vec::new(),
        pointers: Vec::new(),
        touches: Vec::new(),
        tap_timers: Vec::new(),
        clipboard: ClipboardState::new(),
        primary_selection: PrimarySelectionState::new(),
        relative_pointers: Vec::new(),
        locked_pointers: Vec::new(),
        confined_pointers: Vec::new(),
        active_popup_grabs: Vec::new(),
        ime: ImeState::new(),
        tablet: TabletState::new(),
        xwayland,
        focused_win: None,
        input_ready_sent_for_focus: false,
        kb_mods: KeyboardModState::new(),
        ptr_entered: false,
        ptr_target_win: None,
        ptr_x: 0,
        ptr_y: 0,
        composite_canvas: Vec::new(),
        pending_release_fences: Vec::new(),
        stop: false,
    };

    let wl_backend_fd =
        unsafe { BorrowedFd::borrow_raw(display.backend().poll_fd().as_raw_fd()) }.as_raw_fd();
    let listener_fd = listener.as_raw_fd();
    let sig_rd = sig_pipe[0];

    let mut pfds: Vec<libc::pollfd> = Vec::with_capacity(24);
    let mut present_poll_ids: Vec<(usize, u64)> = Vec::new();
    let mut clip_poll_fds: Vec<(usize, RawFd)> = Vec::new();
    let mut x11_ime_poll_fds: Vec<(usize, RawFd)> = Vec::new();
    let mut fence_poll_ids: Vec<(usize, usize)> = Vec::new();

    while !state.stop {
        let _ = display.flush_clients();
        state.process_tap_timers();
        state.clipboard.reap_expired_reads();
        state.primary_selection.reap_expired_reads();

        pfds.clear();
        present_poll_ids.clear();
        clip_poll_fds.clear();
        x11_ime_poll_fds.clear();

        let idx_sig = pfds.len();
        pfds.push(libc::pollfd {
            fd: sig_rd,
            events: libc::POLLIN,
            revents: 0,
        });

        let idx_listen = pfds.len();
        pfds.push(libc::pollfd {
            fd: listener_fd,
            events: libc::POLLIN,
            revents: 0,
        });

        let idx_wl = pfds.len();
        pfds.push(libc::pollfd {
            fd: wl_backend_fd,
            events: libc::POLLIN,
            revents: 0,
        });

        let idx_ctrl = if state.ctrl_fd >= 0 {
            let idx = pfds.len();
            pfds.push(libc::pollfd {
                fd: state.ctrl_fd,
                events: libc::POLLIN,
                revents: 0,
            });
            Some(idx)
        } else {
            None
        };

        let idx_input = if state.input_fd >= 0 {
            let idx = pfds.len();
            pfds.push(libc::pollfd {
                fd: state.input_fd,
                events: libc::POLLIN,
                revents: 0,
            });
            Some(idx)
        } else {
            None
        };

        let idx_x11_ime_listen = if state.xwayland.ime_listen_fd() >= 0 {
            let idx = pfds.len();
            pfds.push(libc::pollfd {
                fd: state.xwayland.ime_listen_fd(),
                events: libc::POLLIN,
                revents: 0,
            });
            Some(idx)
        } else {
            None
        };

        let idx_x11_wm = if state.xwayland.wm_fd() >= 0 {
            let idx = pfds.len();
            let evs = libc::POLLIN
                | if state.xwayland.has_wm_pending_write() {
                    libc::POLLOUT
                } else {
                    0
                };
            pfds.push(libc::pollfd {
                fd: state.xwayland.wm_fd(),
                events: evs,
                revents: 0,
            });
            Some(idx)
        } else {
            None
        };

        for &cfd in state.xwayland.ime_clients() {
            let idx = pfds.len();
            pfds.push(libc::pollfd {
                fd: cfd,
                events: libc::POLLIN,
                revents: 0,
            });
            x11_ime_poll_fds.push((idx, cfd));
        }

        for r in &state.clipboard.pending_reads {
            if r.fd >= 0 {
                let idx = pfds.len();
                pfds.push(libc::pollfd {
                    fd: r.fd,
                    events: libc::POLLIN,
                    revents: 0,
                });
                clip_poll_fds.push((idx, r.fd));
            }
        }

        for r in &state.primary_selection.pending_reads {
            if r.fd >= 0 {
                let idx = pfds.len();
                pfds.push(libc::pollfd {
                    fd: r.fd,
                    events: libc::POLLIN,
                    revents: 0,
                });
                clip_poll_fds.push((idx, r.fd));
            }
        }

        for (&win_id, win) in &state.windows {
            if win.present_fd >= 0 {
                let idx = pfds.len();
                pfds.push(libc::pollfd {
                    fd: win.present_fd,
                    events: libc::POLLIN,
                    revents: 0,
                });
                present_poll_ids.push((idx, win_id));
            }
        }

        fence_poll_ids.clear();
        for (fi, entry) in state.pending_release_fences.iter().enumerate() {
            if entry.fd >= 0 {
                let idx = pfds.len();
                pfds.push(libc::pollfd {
                    fd: entry.fd,
                    events: libc::POLLIN,
                    revents: 0,
                });
                fence_poll_ids.push((idx, fi));
            }
        }

        let timeout_ms = state.next_timeout_ms();
        let rc = unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as libc::nfds_t, timeout_ms) };
        if rc < 0 {
            if last_errno() == libc::EINTR {
                continue;
            }
            break;
        }

        if (pfds[idx_sig].revents & libc::POLLIN) != 0 {
            break;
        }

        if (pfds[idx_listen].revents & libc::POLLIN) != 0 {
            while let Ok(Some(stream)) = listener.accept() {
                let _ = dh.insert_client(stream, Arc::new(CompClientData));
            }
        }

        if (pfds[idx_wl].revents & (libc::POLLIN | libc::POLLERR | libc::POLLHUP)) != 0 {
            let _ = display.dispatch_clients(&mut state);
        }

        if let Some(i) = idx_x11_ime_listen {
            if (pfds[i].revents & libc::POLLIN) != 0 {
                state.xwayland.accept_ime_clients();
            }
        }

        if let Some(i) = idx_x11_wm {
            if pfds[i].revents != 0 {
                for ev in state.xwayland.poll_wm() {
                    let (surface_id, new_title) = match ev {
                        XwmEvent::SurfaceLinked { surface_id, .. } => {
                            let t = state
                                .xwayland
                                .title_for_surface(surface_id)
                                .map(str::to_string);
                            (surface_id, t)
                        }
                        XwmEvent::TitleChanged { surface_id, title } => (surface_id, Some(title)),
                    };
                    if let Some(title) = new_title {
                        let matched = state.windows.iter().find_map(|(&wid, w)| {
                            (w.is_xwayland_surface && w.surface.id().protocol_id() == surface_id)
                                .then_some(wid)
                        });
                        if let Some(win_id) = matched {
                            let send_title = if let Some(w) = state.windows.get_mut(&win_id) {
                                w.title = title;
                                w.created
                            } else {
                                false
                            };
                            if send_title {
                                state.send_window_title(win_id);
                            }
                        }
                    }
                }
            }
        }

        if let Some(i) = idx_ctrl {
            let re = pfds[i].revents;
            if re != 0 {
                state.handle_ctrl_readable(re);
            }
        }

        if let Some(i) = idx_input {
            let re = pfds[i].revents;
            if re != 0 {
                state.handle_input_readable(re);
            }
        }

        for (idx, cfd) in x11_ime_poll_fds.drain(..) {
            let re = pfds[idx].revents;
            if re != 0 {
                state.xwayland.handle_ime_client_event(cfd, re);
            }
        }

        for (idx, rfd) in clip_poll_fds.drain(..) {
            let re = pfds[idx].revents;
            if re != 0 {
                state.handle_clipboard_read_readable(rfd);
                state.handle_primary_selection_read_readable(rfd);
            }
        }

        for (idx, win_id) in present_poll_ids.drain(..) {
            let re = pfds[idx].revents;
            if re != 0 {
                state.handle_present_readable(win_id, re);
            }
        }

        if !state.pending_release_fences.is_empty() {
            let now = Instant::now();
            let mut ready = vec![false; state.pending_release_fences.len()];
            for (pfd_idx, fi) in fence_poll_ids.drain(..) {
                if pfds[pfd_idx].revents != 0 {
                    ready[fi] = true;
                }
            }
            let mut i = 0;
            while i < state.pending_release_fences.len() {
                if ready[i] || state.pending_release_fences[i].deadline <= now {
                    let entry = state.pending_release_fences.swap_remove(i);
                    let last_ready = ready.swap_remove(i);
                    let _ = last_ready;
                    if entry.fd >= 0 {
                        unsafe { libc::close(entry.fd) };
                    }
                    entry.buffer.release();
                } else {
                    i += 1;
                }
            }
        }
    }

    for entry in state.pending_release_fences.drain(..) {
        if entry.fd >= 0 {
            unsafe { libc::close(entry.fd) };
        }
        entry.buffer.release();
    }

    state.tap_timers.clear();
    let remaining: Vec<u64> = state.windows.keys().copied().collect();
    for win_id in remaining {
        state.cleanup_window(win_id);
    }

    state.close_input();
    if state.ctrl_fd >= 0 {
        unsafe { libc::close(state.ctrl_fd) };
        state.ctrl_fd = -1;
    }

    SIG_PIPE_WR.store(-1, Ordering::Relaxed);
    unsafe {
        libc::close(sig_pipe[0]);
        libc::close(sig_pipe[1]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toplevel_states_encode_maximized_and_activated() {
        let initial = encode_toplevel_states(0, 0, false, false);
        assert_eq!(initial.len(), 4);
        assert_eq!(
            u32::from_le_bytes(initial[0..4].try_into().unwrap()),
            xdg_toplevel::State::Activated as u32
        );

        let sized = encode_toplevel_states(1134, 414, false, false);
        assert_eq!(sized.len(), 8);
        assert_eq!(
            u32::from_le_bytes(sized[0..4].try_into().unwrap()),
            xdg_toplevel::State::Maximized as u32
        );
        assert_eq!(
            u32::from_le_bytes(sized[4..8].try_into().unwrap()),
            xdg_toplevel::State::Activated as u32
        );

        let fs = encode_toplevel_states(1440, 888, false, true);
        assert_eq!(fs.len(), 8);
        assert_eq!(
            u32::from_le_bytes(fs[0..4].try_into().unwrap()),
            xdg_toplevel::State::Fullscreen as u32
        );
        assert_eq!(
            u32::from_le_bytes(fs[4..8].try_into().unwrap()),
            xdg_toplevel::State::Activated as u32
        );

        for (max_flag, fs_flag) in [(true, false), (false, true)] {
            let zero = encode_toplevel_states(0, 0, max_flag, fs_flag);
            assert_eq!(zero.len(), 4);
            assert_eq!(
                u32::from_le_bytes(zero[0..4].try_into().unwrap()),
                xdg_toplevel::State::Activated as u32
            );
        }
    }

    #[test]
    fn crop_rect_handles_none_scale_and_clamping() {
        assert_eq!(compute_crop_rect(800, 600, None, 1, None), (0, 0, 800, 600));
        assert_eq!(
            compute_crop_rect(1000, 800, Some((26, 23, 948, 750)), 1, None),
            (26, 23, 948, 750)
        );
        assert_eq!(
            compute_crop_rect(1600, 1200, Some((10, 20, 780, 560)), 2, None),
            (20, 40, 1560, 1120)
        );
        assert_eq!(
            compute_crop_rect(500, 400, Some((400, 300, 300, 250)), 1, None),
            (400, 300, 100, 100)
        );
        assert_eq!(
            compute_crop_rect(500, 400, Some((600, 500, 100, 100)), 1, None),
            (0, 0, 500, 400)
        );
        assert_eq!(
            compute_crop_rect(500, 400, Some((0, 0, 0, 100)), 1, None),
            (0, 0, 500, 400)
        );
        // wp_viewport destination scaling (fractional scale 1.5x with buffer_scale=1).
        assert_eq!(
            compute_crop_rect(480, 690, Some((0, 0, 320, 460)), 1, Some((320, 460))),
            (0, 0, 480, 690)
        );
        assert_eq!(
            compute_crop_rect(1440, 888, Some((0, 0, 960, 592)), 1, Some((960, 592))),
            (0, 0, 1440, 888)
        );
        assert_eq!(
            compute_crop_rect(510, 720, Some((10, 10, 320, 460)), 1, Some((340, 480))),
            (15, 15, 480, 690)
        );
        // Surface damage mapped through wp_viewport destination.
        assert_eq!(
            raw_surface_damage_to_rect(
                (10, 20, 110, 120),
                1,
                480,
                690,
                Some((320, 460)),
                0,
                0,
                480,
                690,
            ),
            DamageRect {
                x0: 15,
                y0: 30,
                x1: 165,
                y1: 180,
            }
        );
    }

    #[test]
    fn scale_xwayland_dimensions_converts_logical_to_physical() {
        assert_eq!(scale_xwayland_dimensions(800, 600, 0), (800, 600));
        assert_eq!(scale_xwayland_dimensions(800, 600, 65_536), (800, 600));
        // 393x726 at 2.75x (180_224) -> 1081x1997
        assert_eq!(scale_xwayland_dimensions(393, 726, 180_224), (1081, 1997));
        assert_eq!(scale_xwayland_dimensions(0, 0, 131_072), (1, 1));
    }

    #[test]
    fn surface_presentable_policy_filters_xwayland_helpers() {
        assert!(is_surface_presentable(
            true, true, false, false, false, 1, 1
        ));
        assert!(is_surface_presentable(
            false, false, true, false, false, 640, 480
        ));
        assert!(!is_surface_presentable(
            false, false, true, false, false, 1, 1
        ));
        assert!(!is_surface_presentable(
            false, false, true, true, false, 640, 480
        ));
        assert!(!is_surface_presentable(
            false, false, true, false, true, 64, 64
        ));
        assert!(!is_surface_presentable(
            false, true, true, false, false, 640, 480
        ));
        assert!(!is_surface_presentable(
            false, false, false, false, false, 640, 480
        ));
    }

    #[test]
    fn composite_rgba_over_blends_clips_and_handles_empty() {
        // 4x4 opaque black background
        let mut dst = vec![0u8; 4 * 4 * 4];
        for px in dst.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[10, 20, 30, 255]);
        }
        // 2x2 opaque red source at (1, 1)
        let mut src = vec![0u8; 2 * 2 * 4];
        for px in src.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[200, 0, 0, 255]);
        }
        composite_rgba_over(&mut dst, 4, 4, &src, 2, 2, 1, 1);
        assert_eq!(&dst[0..4], &[10, 20, 30, 255]);
        let idx = (4 + 1) * 4;
        assert_eq!(&dst[idx..idx + 4], &[200, 0, 0, 255]);
        let idx2 = (2 * 4 + 2) * 4;
        assert_eq!(&dst[idx2..idx2 + 4], &[200, 0, 0, 255]);

        // Transparent source pixel leaves destination intact
        let trans = [0u8, 255, 0, 0];
        composite_rgba_over(&mut dst, 4, 4, &trans, 1, 1, 0, 0);
        assert_eq!(&dst[0..4], &[10, 20, 30, 255]);

        // Half-alpha premultiplied blend at (0, 0)
        let semi = [100u8, 0, 0, 128];
        composite_rgba_over(&mut dst, 4, 4, &semi, 1, 1, 0, 0);
        assert_eq!(dst[0], 105); // 100 + (10 * 127 + 127) / 255 = 105
        assert_eq!(dst[1], 10); // 0 + (20 * 127 + 127) / 255 = 10
        assert_eq!(dst[3], 255);

        // Clipping negative and overflowing offsets does not panic
        composite_rgba_over(&mut dst, 4, 4, &src, 2, 2, -1, -1);
        assert_eq!(&dst[0..4], &[200, 0, 0, 255]);
        composite_rgba_over(&mut dst, 4, 4, &src, 2, 2, 3, 3);
        let br = (3 * 4 + 3) * 4;
        assert_eq!(&dst[br..br + 4], &[200, 0, 0, 255]);
        composite_rgba_over(&mut dst, 4, 4, &src, 2, 2, 10, 10);
        composite_rgba_over(&mut dst, 4, 4, &[], 0, 0, 0, 0);
    }

    #[test]
    fn convert_bgra_to_rgba_swizzles_with_padded_strides() {
        // 2x2 BGRA with padded source stride (12) and padded dst stride (16).
        let src: [u8; 24] = [
            10, 20, 30, 40, 50, 60, 70, 80, 0xEE, 0xEE, 0xEE, 0xEE, // row 0 + pad
            11, 22, 33, 44, 55, 66, 77, 88, 0xEE, 0xEE, 0xEE, 0xEE, // row 1 + pad
        ];
        let mut dst = [0xAAu8; 32];
        convert_bgra_to_rgba(&src, 12, &mut dst, 16, 2, 2, false);
        assert_eq!(&dst[0..8], &[30, 20, 10, 40, 70, 60, 50, 80]);
        assert_eq!(&dst[16..24], &[33, 22, 11, 44, 77, 66, 55, 88]);
        assert_eq!(dst[8], 0xAA);

        convert_bgra_to_rgba(&src, 12, &mut dst, 16, 2, 2, true);
        assert_eq!(&dst[0..8], &[30, 20, 10, 255, 70, 60, 50, 255]);
        assert_eq!(&dst[16..24], &[33, 22, 11, 255, 77, 66, 55, 255]);
    }

    #[test]
    fn copy_shm_rect_handles_all_formats_passthrough_and_subrects() {
        let src: [u8; 16] = [
            10, 20, 30, 40, 50, 60, 70, 80, // row 0
            11, 22, 33, 44, 55, 66, 77, 88, // row 1
        ];
        let mut dst = [0x99u8; 16];

        // Rgba contiguous copy always returns 0 flags and preserves bytes.
        let f = copy_shm_rect(
            &src,
            8,
            &mut dst,
            8,
            0,
            0,
            2,
            2,
            ShmPixelFormat::Rgba,
            false,
        );
        assert_eq!(f, 0);
        assert_eq!(dst, src);

        // Rgbx CPU copy forces alpha=255 without swapping R and B.
        dst.fill(0);
        let f = copy_shm_rect(
            &src,
            8,
            &mut dst,
            8,
            0,
            0,
            2,
            2,
            ShmPixelFormat::Rgbx,
            false,
        );
        assert_eq!(f, 0);
        assert_eq!(&dst[0..8], &[10, 20, 30, 255, 50, 60, 70, 255]);
        assert_eq!(&dst[8..16], &[11, 22, 33, 255, 55, 66, 77, 255]);

        // Rgbx passthrough skips CPU loop and reports OPAQUE flag.
        dst.fill(0);
        let f = copy_shm_rect(&src, 8, &mut dst, 8, 0, 0, 2, 2, ShmPixelFormat::Rgbx, true);
        assert_eq!(f, PRESENT_FRAME_OPAQUE);
        assert_eq!(dst, src);

        // Bgra passthrough reports BGRA flag and copies raw bytes.
        dst.fill(0);
        let f = copy_shm_rect(&src, 8, &mut dst, 8, 0, 0, 2, 2, ShmPixelFormat::Bgra, true);
        assert_eq!(f, PRESENT_FRAME_BGRA);
        assert_eq!(dst, src);

        // Bgrx passthrough reports BGRA | OPAQUE.
        dst.fill(0);
        let f = copy_shm_rect(&src, 8, &mut dst, 8, 0, 0, 2, 2, ShmPixelFormat::Bgrx, true);
        assert_eq!(f, PRESENT_FRAME_BGRA | PRESENT_FRAME_OPAQUE);
        assert_eq!(dst, src);

        // Bgrx contiguous full-row CPU conversion swaps R/B and forces alpha=255.
        dst.fill(0);
        let f = copy_shm_rect(
            &src,
            8,
            &mut dst,
            8,
            0,
            0,
            2,
            2,
            ShmPixelFormat::Bgrx,
            false,
        );
        assert_eq!(f, 0);
        assert_eq!(&dst[0..8], &[30, 20, 10, 255, 70, 60, 50, 255]);
        assert_eq!(&dst[8..16], &[33, 22, 11, 255, 77, 66, 55, 255]);

        // Bgra contiguous full-row CPU conversion swaps R/B and preserves alpha.
        dst.fill(0);
        let f = copy_shm_rect(
            &src,
            8,
            &mut dst,
            8,
            0,
            0,
            2,
            2,
            ShmPixelFormat::Bgra,
            false,
        );
        assert_eq!(f, 0);
        assert_eq!(&dst[0..8], &[30, 20, 10, 40, 70, 60, 50, 80]);
        assert_eq!(&dst[8..16], &[33, 22, 11, 44, 77, 66, 55, 88]);

        // Rgbx strided sub-rect matches per-pixel opaque conversion.
        dst.fill(0xAA);
        let f = copy_shm_rect(
            &src,
            8,
            &mut dst,
            8,
            1,
            0,
            1,
            2,
            ShmPixelFormat::Rgbx,
            false,
        );
        assert_eq!(f, 0);
        assert_eq!(&dst[0..4], &[0xAA; 4]);
        assert_eq!(&dst[4..8], &[50, 60, 70, 255]);
        assert_eq!(&dst[8..12], &[0xAA; 4]);
        assert_eq!(&dst[12..16], &[55, 66, 77, 255]);

        // Partial sub-rect leaves untouched exterior bytes intact.
        dst.fill(0xAA);
        let f = copy_shm_rect(
            &src,
            8,
            &mut dst,
            8,
            1,
            1,
            1,
            1,
            ShmPixelFormat::Bgra,
            false,
        );
        assert_eq!(f, 0);
        assert_eq!(&dst[0..12], &[0xAA; 12]);
        assert_eq!(&dst[12..16], &[77, 66, 55, 88]);
    }

    #[test]
    fn damage_rect_handles_overflow_negative_scale_and_crop() {
        assert_eq!(
            DamageRect::from_i32_rect(0, 0, i32::MAX, i32::MAX, 1, 0, 0, 800, 600),
            DamageRect::full(800, 600)
        );
        assert_eq!(
            DamageRect::from_i32_rect(-5, -10, 30, 40, 2, 10, 20, 100, 100),
            DamageRect {
                x0: 0,
                y0: 0,
                x1: 40,
                y1: 40,
            }
        );
        assert!(DamageRect::from_i32_rect(200, 200, 10, 10, 1, 0, 0, 100, 100).is_empty());
        assert!(DamageRect::from_i32_rect(10, 10, 0, 20, 1, 0, 0, 100, 100).is_empty());
    }

    #[test]
    fn swapchain_buffer_age_simulation_matches_reference() {
        let w = 8u32;
        let h = 8u32;
        let stride = (w * 4) as usize;
        let bytes = stride * (h as usize);
        let mut reference = vec![0u8; bytes];
        let mut slots = [vec![0u8; bytes], vec![0u8; bytes], vec![0u8; bytes]];
        let mut init = [false; 3];
        let mut dirty: [Option<DamageRect>; 3] = [None; 3];
        let mut last_fmt = [0u16; 3];
        let mut unpresented: Option<DamageRect> = None;

        let updates = [
            (
                0usize,
                DamageRect {
                    x0: 0,
                    y0: 0,
                    x1: 2,
                    y1: 2,
                },
                10u8,
            ),
            (
                1usize,
                DamageRect {
                    x0: 2,
                    y0: 0,
                    x1: 4,
                    y1: 2,
                },
                20u8,
            ),
            (
                2usize,
                DamageRect {
                    x0: 4,
                    y0: 4,
                    x1: 6,
                    y1: 6,
                },
                30u8,
            ),
            (
                0usize,
                DamageRect {
                    x0: 6,
                    y0: 6,
                    x1: 8,
                    y1: 8,
                },
                40u8,
            ),
        ];

        for (step, &(slot, dmg, color)) in updates.iter().enumerate() {
            for y in dmg.y0..dmg.y1 {
                for x in dmg.x0..dmg.x1 {
                    let o = (y as usize) * stride + (x as usize) * 4;
                    reference[o..o + 4].copy_from_slice(&[color, color + 1, color + 2, 255]);
                }
            }
            for d in &mut dirty {
                *d = Some(d.map_or(dmg, |p| p.union(dmg)));
            }
            unpresented = Some(unpresented.map_or(dmg, |p| p.union(dmg)));

            let (copy_rect, frame_dmg) = plan_slot_update(
                init[slot],
                last_fmt[slot],
                dirty[slot],
                0,
                w,
                h,
                unpresented,
            );
            if step == 3 {
                // Slot 0 reused: must receive union of frames 2, 3, and 4 (not frame 1).
                let expected_copy = DamageRect {
                    x0: 2,
                    y0: 0,
                    x1: 8,
                    y1: 8,
                };
                assert_eq!(copy_rect, expected_copy);
                assert_eq!(frame_dmg, dmg);
            }
            let _ = copy_shm_rect(
                &reference,
                stride,
                &mut slots[slot],
                stride,
                copy_rect.x0 as usize,
                copy_rect.y0 as usize,
                copy_rect.width() as usize,
                copy_rect.height() as usize,
                ShmPixelFormat::Rgba,
                false,
            );
            init[slot] = true;
            dirty[slot] = None;
            last_fmt[slot] = 0;
            unpresented = None;
            assert_eq!(slots[slot], reference);
        }
    }

    #[test]
    fn dmabuf_token_and_format_helpers() {
        assert_eq!(
            extract_caracal_ahb_token(CARACAL_DMABUF_MOD_VENDOR | 0x42),
            Some(0x42)
        );
        assert_eq!(extract_caracal_ahb_token(CARACAL_DMABUF_MOD_VENDOR), None);
        assert_eq!(extract_caracal_ahb_token(DRM_FORMAT_MOD_LINEAR), None);
        assert_eq!(extract_caracal_ahb_token(DRM_FORMAT_MOD_INVALID), None);
        assert_eq!(extract_caracal_ahb_token(0x0100_0000_0000_0042), None);

        assert_eq!(
            drm_format_to_shm(DRM_FORMAT_ARGB8888),
            Some(ShmPixelFormat::Bgra)
        );
        assert_eq!(
            drm_format_to_shm(DRM_FORMAT_XRGB8888),
            Some(ShmPixelFormat::Bgrx)
        );
        assert_eq!(
            drm_format_to_shm(DRM_FORMAT_ABGR8888),
            Some(ShmPixelFormat::Rgba)
        );
        assert_eq!(
            drm_format_to_shm(DRM_FORMAT_XBGR8888),
            Some(ShmPixelFormat::Rgbx)
        );
        assert_eq!(drm_format_to_shm(0xDEAD_BEEF), None);
    }

    #[test]
    fn shm_frame_flags_and_gpu_ref_damage_trailer_packing() {
        assert_eq!(shm_frame_flags(ShmPixelFormat::Rgba, false), 0);
        assert_eq!(shm_frame_flags(ShmPixelFormat::Rgba, true), 0);
        assert_eq!(shm_frame_flags(ShmPixelFormat::Bgra, false), 0);
        assert_eq!(
            shm_frame_flags(ShmPixelFormat::Bgra, true),
            PRESENT_FRAME_BGRA
        );
        assert_eq!(
            shm_frame_flags(ShmPixelFormat::Bgrx, true),
            PRESENT_FRAME_BGRA | PRESENT_FRAME_OPAQUE
        );
        assert_eq!(
            shm_frame_flags(ShmPixelFormat::Rgbx, true),
            PRESENT_FRAME_OPAQUE
        );

        let mut buf = [0u8; 96];
        let gpu_ref = PresentGpuRef {
            magic: MAGIC_GPU,
            flags: u32::from(PRESENT_FRAME_OPAQUE),
            ahb_token: 0x0001_0203_0405_0607,
            width: 320,
            height: 240,
            format: DRM_FORMAT_ABGR8888,
            stride: 320,
        };
        let dmg = PresentDamage {
            magic: MAGIC_TRLR,
            seq: 5,
            x: 16,
            y: 24,
            width: 48,
            height: 64,
            reserved: [0; 2],
        };
        let flags =
            write_gpu_ref_trailer(buf.as_mut_ptr(), buf.len(), 32, &gpu_ref, Some(&dmg)).unwrap();
        assert_eq!(
            flags,
            PRESENT_FRAME_GPU_RES | PRESENT_FRAME_OPAQUE | PRESENT_FRAME_HAS_DAMAGE
        );
        assert_eq!(
            from_bytes_copy::<PresentGpuRef>(&buf[32..64]),
            Some(gpu_ref)
        );
        assert_eq!(from_bytes_copy::<PresentDamage>(&buf[64..96]), Some(dmg));
    }

    #[test]
    fn empty_commit_actions_cover_initial_configure_and_pre_first_frame_callbacks() {
        // Before initial configure on a toplevel: send configure and fire callbacks.
        assert_eq!(
            empty_commit_actions(false, true, false, false),
            (true, true)
        );
        // Already configured, not yet created: do not resend configure, still fire callbacks.
        assert_eq!(
            empty_commit_actions(true, true, false, false),
            (false, true)
        );
        // Created but waiting for present.sock handshake: defer callbacks until present_ready.
        assert_eq!(
            empty_commit_actions(true, true, false, true),
            (false, false)
        );
        // Created and present_ready: fire callbacks immediately.
        assert_eq!(empty_commit_actions(true, true, true, true), (false, true));
        // Non-toplevel uncreated surface: never send toplevel configure, still fire callbacks.
        assert_eq!(
            empty_commit_actions(false, false, false, false),
            (false, true)
        );
    }
}
