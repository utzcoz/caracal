use std::cell::UnsafeCell;
use std::ffi::CString;
use std::mem::{size_of, zeroed, MaybeUninit};
use std::os::unix::io::RawFd;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use caracal_proto::{
    as_bytes, check_peercred, from_bytes_copy, recv_with_fds, send_with_fds, trailer_offset,
    trailer_read_lock, trailer_read_unlock, validate_hdr, CtrlClipboardHdr, CtrlCursorShape,
    CtrlDisplayMetrics, CtrlDndDropHdr, CtrlImeCommitHdr, CtrlImeDeleteSurrounding,
    CtrlPointerLock, CtrlWindowCreate, CtrlWindowIconHdr, CtrlWindowId, CtrlWindowResize, InputMsg,
    MsgHdr, PresentDamage, PresentFrame, PresentGpuRef, PresentHello, PresentMeta, PresentRelease,
    PresentTrailer, CTRL_CLIPBOARD_SET, CTRL_CURSOR_SHAPE, CTRL_DISPLAY_METRICS, CTRL_DND_DROP,
    CTRL_DND_OUT, CTRL_IME_COMMIT, CTRL_IME_DELETE_SURROUNDING, CTRL_IME_PREEDIT,
    CTRL_MAX_CLIP_BYTES, CTRL_MAX_ICON_DIM, CTRL_POINTER_LOCK, CTRL_WINDOW_ACTIVATE,
    CTRL_WINDOW_CREATE, CTRL_WINDOW_DESTROY, CTRL_WINDOW_ICON, CTRL_WINDOW_RESIZE,
    CTRL_WINDOW_TITLE, IME_PREEDIT_HAS_CURSOR, MAGIC_CTRL, MAGIC_GPU, MAGIC_INPUT, MAGIC_META,
    MAGIC_TRLR, PRESENT_ACK, PRESENT_FMT_AHB_ZERO_COPY, PRESENT_FMT_BGRA_PASSTHROUGH,
    PRESENT_FMT_RGBA8888, PRESENT_FMT_SLOT_DAMAGE, PRESENT_FMT_SWAPCHAIN, PRESENT_FRAME_BGRA,
    PRESENT_FRAME_GPU_RES, PRESENT_FRAME_HAS_DAMAGE, PRESENT_FRAME_HAS_FENCE, PRESENT_FRAME_MAGIC,
    PRESENT_FRAME_OPAQUE, PRESENT_HELLO_SWAPCHAIN, PRESENT_RELEASE_MAGIC, PRESENT_REL_HAS_FENCE,
    PRESENT_REL_UNUSABLE, PRESENT_SWAPCHAIN_SLOTS, PRESENT_TRAILER_BYTES, PROTO_VERSION,
};

use crate::gl_presenter::{
    gl_ahb_import_available, gl_present_available, pixel_to_rgba, swizzle_buffer_to_rgba,
    swizzle_row_to_rgba, GlPresenter, PresentParams,
};
use crate::surface_control::{surface_control_available, AhbImportCache, SurfaceControlPresenter};

use crate::{log_error, log_info, log_warn};

pub const MAX_WINDOWS: usize = 16;
pub const CTRL_MAX_MIME_BYTES: usize = 256;
pub const PRESENT_MODE_NONE: i32 = 0;
pub const PRESENT_MODE_MEMFD: i32 = 1;
pub const PRESENT_MODE_SWAPCHAIN: i32 = 2;

const MAX_PRESENT_CLIENTS: usize = 16;
const MAX_DIM: u32 = 4096;
const DEFAULT_W: u32 = 640;
const DEFAULT_H: u32 = 480;
const MFD_CLOEXEC: libc::c_uint = 0x0001;
const SWAPCHAIN_SLOTS: usize = PRESENT_SWAPCHAIN_SLOTS as usize;
const CTRL_MAX_FRAME_PAYLOAD: u32 =
    size_of::<CtrlDndDropHdr>() as u32 + CTRL_MAX_MIME_BYTES as u32 + CTRL_MAX_CLIP_BYTES;
const FENCE_WAIT_TIMEOUT_MS: libc::c_int = 250;

// Android NDK ANativeWindow FFI types and constants.
#[repr(C)]
pub struct ANativeWindow {
    _private: [u8; 0],
}

#[repr(C)]
pub struct ANativeWindowBuffer {
    pub width: i32,
    pub height: i32,
    pub stride: i32,
    pub format: i32,
    pub bits: *mut libc::c_void,
    pub reserved: [u32; 6],
}

#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ARect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

const WINDOW_FORMAT_RGBA_8888: i32 = 1;

#[cfg(target_os = "android")]
#[link(name = "android")]
extern "C" {
    pub fn ANativeWindow_fromSurface(
        env: *mut crate::JNIEnv,
        surface: crate::JObject,
    ) -> *mut ANativeWindow;
    pub fn ANativeWindow_acquire(window: *mut ANativeWindow);
    pub fn ANativeWindow_release(window: *mut ANativeWindow);
    pub fn ANativeWindow_setBuffersGeometry(
        window: *mut ANativeWindow,
        width: i32,
        height: i32,
        format: i32,
    ) -> i32;
    pub fn ANativeWindow_lock(
        window: *mut ANativeWindow,
        out_buffer: *mut ANativeWindowBuffer,
        in_out_dirty_bounds: *mut ARect,
    ) -> i32;
    pub fn ANativeWindow_unlockAndPost(window: *mut ANativeWindow) -> i32;
}

#[cfg(not(target_os = "android"))]
#[allow(non_snake_case)]
pub unsafe fn ANativeWindow_fromSurface(
    _env: *mut crate::JNIEnv,
    _surface: crate::JObject,
) -> *mut ANativeWindow {
    ptr::null_mut()
}

#[cfg(not(target_os = "android"))]
#[allow(non_snake_case)]
pub unsafe fn ANativeWindow_acquire(_window: *mut ANativeWindow) {}

#[cfg(not(target_os = "android"))]
#[allow(non_snake_case)]
pub unsafe fn ANativeWindow_release(_window: *mut ANativeWindow) {}

#[cfg(not(target_os = "android"))]
#[allow(non_snake_case)]
pub unsafe fn ANativeWindow_setBuffersGeometry(
    _window: *mut ANativeWindow,
    _width: i32,
    _height: i32,
    _format: i32,
) -> i32 {
    -libc::ENOSYS
}

#[cfg(not(target_os = "android"))]
#[allow(non_snake_case)]
pub unsafe fn ANativeWindow_lock(
    _window: *mut ANativeWindow,
    _out_buffer: *mut ANativeWindowBuffer,
    _in_out_dirty_bounds: *mut ARect,
) -> i32 {
    -libc::ENOSYS
}

#[cfg(not(target_os = "android"))]
#[allow(non_snake_case)]
pub unsafe fn ANativeWindow_unlockAndPost(_window: *mut ANativeWindow) -> i32 {
    -libc::ENOSYS
}

pub type OnClipboardChangedFn =
    unsafe extern "C" fn(*const u8, usize, *const u8, usize, *mut libc::c_void);

pub type OnCursorShapeChangedFn = unsafe extern "C" fn(u64, u32, *mut libc::c_void);
pub type OnPointerLockChangedFn = unsafe extern "C" fn(u64, u32, *mut libc::c_void);

pub type OnWindowIconChangedFn =
    unsafe extern "C" fn(u64, u32, u32, *const u8, usize, *const u8, usize, *mut libc::c_void);

pub type OnDragOutRequestedFn =
    unsafe extern "C" fn(u64, *const u8, usize, *const u8, usize, *mut libc::c_void);

pub type FrameUpscaleFn =
    unsafe extern "C" fn(*const u8, u32, u32, usize, *mut u8, u32, u32, usize) -> bool;

#[derive(Copy, Clone)]
pub struct BrokerCallbacks {
    pub on_window_created:
        Option<unsafe extern "C" fn(u64, u32, u32, *const u8, *mut libc::c_void)>,
    pub on_window_destroyed: Option<unsafe extern "C" fn(u64, *mut libc::c_void)>,
    pub on_clipboard_changed: Option<OnClipboardChangedFn>,
    pub on_cursor_shape_changed: Option<OnCursorShapeChangedFn>,
    pub on_pointer_lock_changed: Option<OnPointerLockChangedFn>,
    pub on_window_icon_changed: Option<OnWindowIconChangedFn>,
    pub on_drag_out_requested: Option<OnDragOutRequestedFn>,
    pub user_data: *mut libc::c_void,
}

unsafe impl Send for BrokerCallbacks {}
unsafe impl Sync for BrokerCallbacks {}

impl BrokerCallbacks {
    pub const fn empty() -> Self {
        Self {
            on_window_created: None,
            on_window_destroyed: None,
            on_clipboard_changed: None,
            on_cursor_shape_changed: None,
            on_pointer_lock_changed: None,
            on_window_icon_changed: None,
            on_drag_out_requested: None,
            user_data: ptr::null_mut(),
        }
    }
}

use crate::upscaler::{
    compute_contain_rect, compute_upscale_dims, scale_rgba_fit, upscale_rgba_cas,
};

#[derive(Copy, Clone)]
struct BrokerWindow {
    in_use: bool,
    token: u64,
    width: u32,
    height: u32,
    output_width: u32,
    output_height: u32,
    title: [u8; 129],
    native_win: *mut ANativeWindow,
    frame_count: u64,
    last_pixel_rgba: u32,
    present_mode: i32,
}

unsafe impl Send for BrokerWindow {}

impl BrokerWindow {
    const fn empty() -> Self {
        Self {
            in_use: false,
            token: 0,
            width: 0,
            height: 0,
            output_width: 0,
            output_height: 0,
            title: [0u8; 129],
            native_win: ptr::null_mut(),
            frame_count: 0,
            last_pixel_rgba: 0,
            present_mode: PRESENT_MODE_NONE,
        }
    }
}

struct BrokerState {
    session_dir: String,
    cbs: BrokerCallbacks,
    ctrl_listen_fd: RawFd,
    input_listen_fd: RawFd,
    present_listen_fd: RawFd,
    ctrl_thread: Option<JoinHandle<()>>,
    input_thread: Option<JoinHandle<()>>,
    present_thread: Option<JoinHandle<()>>,
}

impl BrokerState {
    const fn new() -> Self {
        Self {
            session_dir: String::new(),
            cbs: BrokerCallbacks::empty(),
            ctrl_listen_fd: -1,
            input_listen_fd: -1,
            present_listen_fd: -1,
            ctrl_thread: None,
            input_thread: None,
            present_thread: None,
        }
    }
}

struct PresentClients {
    active_count: usize,
    fds: [RawFd; MAX_PRESENT_CLIENTS],
}

impl PresentClients {
    const fn new() -> Self {
        Self {
            active_count: 0,
            fds: [-1; MAX_PRESENT_CLIENTS],
        }
    }
}

struct CbsCell(UnsafeCell<BrokerCallbacks>);
unsafe impl Sync for CbsCell {}

static RUNNING: AtomicBool = AtomicBool::new(false);
static UPSCALE_ENABLED: AtomicBool = AtomicBool::new(false);
static FRAME_UPSCALER: Mutex<Option<FrameUpscaleFn>> = Mutex::new(None);
static CTRL_CONNECTED: AtomicBool = AtomicBool::new(false);
static CLIP_SERIAL: AtomicU32 = AtomicU32::new(1);
static STATE: Mutex<BrokerState> = Mutex::new(BrokerState::new());
static CBS: CbsCell = CbsCell(UnsafeCell::new(BrokerCallbacks::empty()));
static CTRL_SEND_FD: Mutex<RawFd> = Mutex::new(-1);
static INPUT_SEND_FD: Mutex<RawFd> = Mutex::new(-1);
static WINDOWS: Mutex<[BrokerWindow; MAX_WINDOWS]> =
    Mutex::new([BrokerWindow::empty(); MAX_WINDOWS]);
// Lock order: always acquire SURFACE_BLIT_LOCKS[idx] before WINDOWS.
static SURFACE_BLIT_LOCKS: [Mutex<BlitGeomCache>; MAX_WINDOWS] =
    [const { Mutex::new(BlitGeomCache::empty()) }; MAX_WINDOWS];
static PRESENT_CLIENTS: Mutex<PresentClients> = Mutex::new(PresentClients::new());
static PRESENT_COND: Condvar = Condvar::new();

#[inline]
fn last_errno() -> i32 {
    std::io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EIO)
}

#[inline]
pub(crate) fn monotonic_ns() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe {
        libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts);
    }
    (ts.tv_sec as u64)
        .saturating_mul(1_000_000_000)
        .saturating_add(ts.tv_nsec as u64)
}

fn lock_unpoison<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn get_callbacks() -> BrokerCallbacks {
    let _g = lock_unpoison(&STATE);
    unsafe { *CBS.0.get() }
}

fn mkdir_p(path: &str, mode: libc::mode_t) -> Result<(), i32> {
    if path.is_empty() || path.len() >= libc::PATH_MAX as usize {
        return Err(-libc::ENAMETOOLONG);
    }
    let trimmed = if path.len() > 1 {
        path.trim_end_matches('/')
    } else {
        path
    };
    let bytes = trimmed.as_bytes();
    let mut buf = Vec::with_capacity(bytes.len() + 1);
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && b == b'/' {
            buf.push(0);
            let rc = unsafe { libc::mkdir(buf.as_ptr().cast(), mode) };
            if rc != 0 && last_errno() != libc::EEXIST {
                return Err(-last_errno());
            }
            buf.pop();
        }
        buf.push(b);
    }
    buf.push(0);
    let rc = unsafe { libc::mkdir(buf.as_ptr().cast(), mode) };
    if rc != 0 && last_errno() != libc::EEXIST {
        return Err(-last_errno());
    }
    unsafe {
        libc::chmod(buf.as_ptr().cast(), mode);
    }
    Ok(())
}

pub(crate) fn listen_unix(dir: &str, name: &str) -> Result<RawFd, i32> {
    let full = format!("{dir}/{name}");
    let mut addr: libc::sockaddr_un = unsafe { zeroed() };
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    if full.len() >= addr.sun_path.len() {
        return Err(-libc::ENAMETOOLONG);
    }
    let path_c = CString::new(full.as_str()).map_err(|_| -libc::EINVAL)?;
    unsafe {
        ptr::copy_nonoverlapping(path_c.as_ptr(), addr.sun_path.as_mut_ptr(), full.len() + 1);
        libc::unlink(path_c.as_ptr());
    }

    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(-last_errno());
    }

    let bind_rc = unsafe {
        libc::bind(
            fd,
            (&addr as *const libc::sockaddr_un).cast(),
            size_of::<libc::sockaddr_un>() as libc::socklen_t,
        )
    };
    if bind_rc != 0 {
        let err = -last_errno();
        unsafe {
            libc::close(fd);
        }
        return Err(err);
    }

    unsafe {
        libc::chmod(path_c.as_ptr(), 0o600);
    }

    if unsafe { libc::listen(fd, 16) } != 0 {
        let err = -last_errno();
        unsafe {
            libc::close(fd);
        }
        return Err(err);
    }
    Ok(fd)
}

pub(crate) fn accept_peer(listen_fd: RawFd, running: &AtomicBool) -> Result<RawFd, i32> {
    let self_uid = unsafe { libc::getuid() };
    while running.load(Ordering::Acquire) {
        let mut pfd = libc::pollfd {
            fd: listen_fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let pr = unsafe { libc::poll(&mut pfd, 1, 200) };
        if pr < 0 {
            let err = last_errno();
            if err == libc::EINTR {
                continue;
            }
            return Err(-err);
        }
        if pr == 0 {
            continue;
        }
        if (pfd.revents & (libc::POLLERR | libc::POLLNVAL)) != 0 {
            return Err(-libc::EIO);
        }
        if (pfd.revents & libc::POLLIN) == 0 {
            continue;
        }

        let cfd = unsafe {
            libc::accept4(
                listen_fd,
                ptr::null_mut(),
                ptr::null_mut(),
                libc::SOCK_CLOEXEC,
            )
        };
        if cfd < 0 {
            let err = last_errno();
            if err == libc::EINTR || err == libc::EAGAIN || err == libc::EWOULDBLOCK {
                continue;
            }
            return Err(-err);
        }

        if let Err(cred_rc) = check_peercred(cfd, self_uid) {
            log_warn(&format!(
                "CaracalBroker: rejected peer fd={cfd} due to SO_PEERCRED rc={cred_rc}"
            ));
            unsafe {
                libc::close(cfd);
            }
            continue;
        }
        return Ok(cfd);
    }
    Err(-libc::ESHUTDOWN)
}

fn set_sock_timeout_us(fd: RawFd, optname: libc::c_int, timeout_us: i64) {
    let tv = libc::timeval {
        tv_sec: (timeout_us / 1_000_000) as _,
        tv_usec: (timeout_us % 1_000_000) as _,
    };
    unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            optname,
            (&tv as *const libc::timeval).cast(),
            size_of::<libc::timeval>() as libc::socklen_t,
        );
    }
}

fn recv_full(fd: RawFd, buf: &mut [u8], running: &AtomicBool) -> Result<(), i32> {
    let mut got = 0usize;
    while got < buf.len() {
        if !running.load(Ordering::Acquire) {
            return Err(-libc::ESHUTDOWN);
        }
        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let pr = unsafe { libc::poll(&mut pfd, 1, 200) };
        if pr < 0 {
            let err = last_errno();
            if err == libc::EINTR {
                continue;
            }
            return Err(-err);
        }
        if pr == 0 {
            continue;
        }
        let n = unsafe { libc::recv(fd, buf.as_mut_ptr().add(got).cast(), buf.len() - got, 0) };
        if n < 0 {
            let err = last_errno();
            if err == libc::EINTR {
                continue;
            }
            return Err(-err);
        }
        if n == 0 {
            return Err(-libc::ECONNRESET);
        }
        got += n as usize;
    }
    Ok(())
}

fn drain_bytes(fd: RawFd, len: usize, running: &AtomicBool) -> Result<(), i32> {
    let mut scratch = [0u8; 1024];
    let mut rem = len;
    while rem > 0 {
        let chunk = rem.min(scratch.len());
        recv_full(fd, &mut scratch[..chunk], running)?;
        rem -= chunk;
    }
    Ok(())
}

fn send_full(fd: RawFd, buf: &[u8]) -> Result<(), i32> {
    let mut sent = 0usize;
    while sent < buf.len() {
        let n = unsafe {
            libc::send(
                fd,
                buf.as_ptr().add(sent).cast(),
                buf.len() - sent,
                libc::MSG_NOSIGNAL,
            )
        };
        if n < 0 {
            let err = last_errno();
            if err == libc::EINTR {
                continue;
            }
            return Err(-err);
        }
        if n == 0 {
            return Err(-libc::EPIPE);
        }
        sent += n as usize;
    }
    Ok(())
}

fn create_shm_fd(session_dir: &str, size: usize) -> Result<RawFd, i32> {
    let mut fd: RawFd = unsafe {
        libc::syscall(libc::SYS_memfd_create, c"caracal_win".as_ptr(), MFD_CLOEXEC) as RawFd
    };
    if fd < 0 {
        let tmpl = format!("{session_dir}/caracal_win_XXXXXX");
        let c_tmpl = CString::new(tmpl).map_err(|_| -libc::ENAMETOOLONG)?;
        let mut bytes = c_tmpl.into_bytes_with_nul();
        fd = unsafe { libc::mkostemp(bytes.as_mut_ptr().cast(), libc::O_CLOEXEC) };
        if fd < 0 {
            return Err(-last_errno());
        }
        unsafe {
            libc::unlink(bytes.as_ptr().cast());
        }
    }
    if unsafe { libc::ftruncate(fd, size as libc::off_t) } != 0 {
        let err = -last_errno();
        unsafe {
            libc::close(fd);
        }
        return Err(err);
    }
    Ok(fd)
}

fn copy_title_into(dst: &mut [u8; 129], src: &[u8]) {
    dst.fill(0);
    let mut i = 0usize;
    while i < src.len() && i < 128 && src[i] != 0 {
        dst[i] = src[i];
        i += 1;
    }
    dst[i] = 0;
}

fn register_window_slot(token: u64, width: u32, height: u32, title: &[u8]) {
    let mut wins = lock_unpoison(&WINDOWS);
    let idx = wins
        .iter()
        .position(|w| w.in_use && w.token == token)
        .or_else(|| {
            wins.iter().position(|w| !w.in_use).inspect(|&i| {
                wins[i] = BrokerWindow::empty();
                wins[i].in_use = true;
                wins[i].token = token;
            })
        });
    if let Some(i) = idx {
        wins[i].width = width;
        wins[i].height = height;
        copy_title_into(&mut wins[i].title, title);
    } else {
        log_warn(&format!(
            "CaracalBroker: window table full ({MAX_WINDOWS}), dropping token=0x{token:x}"
        ));
    }
}

fn destroy_window_slot(token: u64, invoke_cb: bool) {
    let (slot_idx_opt, old_win) = {
        let mut wins = lock_unpoison(&WINDOWS);
        if let Some((idx, slot)) = wins
            .iter_mut()
            .enumerate()
            .find(|(_, w)| w.in_use && w.token == token)
        {
            let w = slot.native_win;
            *slot = BrokerWindow::empty();
            (Some(idx), w)
        } else {
            (None, ptr::null_mut())
        }
    };

    if let Some(slot_idx) = slot_idx_opt {
        let mut geom = lock_unpoison(&SURFACE_BLIT_LOCKS[slot_idx]);
        *geom = BlitGeomCache::empty();
    }
    if !old_win.is_null() {
        unsafe {
            ANativeWindow_release(old_win);
        }
    }
    if slot_idx_opt.is_some() && invoke_cb {
        let cbs = get_callbacks();
        if let Some(cb) = cbs.on_window_destroyed {
            unsafe {
                cb(token, cbs.user_data);
            }
        }
    }
}

fn clear_all_windows(invoke_cb: bool) {
    let mut cleared = [(0usize, 0u64, ptr::null_mut::<ANativeWindow>()); MAX_WINDOWS];
    let mut count = 0usize;
    {
        let mut wins = lock_unpoison(&WINDOWS);
        for (idx, slot) in wins.iter_mut().enumerate() {
            if slot.in_use {
                cleared[count] = (idx, slot.token, slot.native_win);
                *slot = BrokerWindow::empty();
                count += 1;
            }
        }
    }

    let cbs = if invoke_cb {
        get_callbacks()
    } else {
        BrokerCallbacks::empty()
    };
    for &(idx, token, win) in &cleared[..count] {
        {
            let mut geom = lock_unpoison(&SURFACE_BLIT_LOCKS[idx]);
            *geom = BlitGeomCache::empty();
        }
        if !win.is_null() {
            unsafe {
                ANativeWindow_release(win);
            }
        }
        if invoke_cb {
            if let Some(cb) = cbs.on_window_destroyed {
                unsafe {
                    cb(token, cbs.user_data);
                }
            }
        }
    }
}

fn lookup_window_dims(token: u64) -> Option<(u32, u32)> {
    let wins = lock_unpoison(&WINDOWS);
    wins.iter()
        .find(|w| w.in_use && w.token == token)
        .map(|w| (w.width, w.height))
}

fn update_window_title(token: u64, title: &[u8]) {
    let mut wins = lock_unpoison(&WINDOWS);
    if let Some(slot) = wins.iter_mut().find(|w| w.in_use && w.token == token) {
        copy_title_into(&mut slot.title, title);
    }
}

fn update_window_dims(token: u64, width: u32, height: u32) {
    let mut wins = lock_unpoison(&WINDOWS);
    if let Some(slot) = wins.iter_mut().find(|w| w.in_use && w.token == token) {
        slot.width = width;
        slot.height = height;
    }
}

fn set_window_present_mode(token: u64, mode: i32) {
    let mut wins = lock_unpoison(&WINDOWS);
    if let Some(slot) = wins.iter_mut().find(|w| w.in_use && w.token == token) {
        slot.present_mode = mode;
    }
}

pub(crate) fn validate_clipboard_hdr(hdr: &CtrlClipboardHdr, payload_len: u32) -> Result<(), i32> {
    if (hdr.mime_len as usize) > CTRL_MAX_MIME_BYTES {
        return Err(-libc::EMSGSIZE);
    }
    if hdr.data_len > CTRL_MAX_CLIP_BYTES {
        return Err(-libc::EMSGSIZE);
    }
    let expected = size_of::<CtrlClipboardHdr>()
        .checked_add(hdr.mime_len as usize)
        .and_then(|n| n.checked_add(hdr.data_len as usize))
        .ok_or(-libc::EMSGSIZE)?;
    if expected != payload_len as usize {
        return Err(-libc::EINVAL);
    }
    Ok(())
}

pub(crate) fn validate_dnd_out_hdr(hdr: &CtrlDndDropHdr, payload_len: u32) -> Result<(), i32> {
    if hdr.window_token == 0 {
        return Err(-libc::EINVAL);
    }
    if (hdr.mime_len as usize) > CTRL_MAX_MIME_BYTES {
        return Err(-libc::EMSGSIZE);
    }
    if hdr.data_len > CTRL_MAX_CLIP_BYTES {
        return Err(-libc::EMSGSIZE);
    }
    let expected = size_of::<CtrlDndDropHdr>()
        .checked_add(hdr.mime_len as usize)
        .and_then(|n| n.checked_add(hdr.data_len as usize))
        .ok_or(-libc::EMSGSIZE)?;
    if expected != payload_len as usize {
        return Err(-libc::EINVAL);
    }
    Ok(())
}

pub(crate) fn encode_display_metrics(
    metrics: &CtrlDisplayMetrics,
) -> [u8; size_of::<MsgHdr>() + size_of::<CtrlDisplayMetrics>()] {
    let hdr = MsgHdr {
        magic: MAGIC_CTRL,
        version: PROTO_VERSION,
        msg_type: CTRL_DISPLAY_METRICS,
        payload_len: size_of::<CtrlDisplayMetrics>() as u32,
        flags: 0,
    };
    let mut packet = [0u8; size_of::<MsgHdr>() + size_of::<CtrlDisplayMetrics>()];
    packet[..size_of::<MsgHdr>()].copy_from_slice(as_bytes(&hdr));
    packet[size_of::<MsgHdr>()..].copy_from_slice(as_bytes(metrics));
    packet
}

pub(crate) fn encode_clipboard_packet(
    mime: &[u8],
    data: &[u8],
    serial: u32,
) -> Result<Vec<u8>, i32> {
    if mime.len() > CTRL_MAX_MIME_BYTES || data.len() > CTRL_MAX_CLIP_BYTES as usize {
        return Err(-libc::EMSGSIZE);
    }
    let payload_len = size_of::<CtrlClipboardHdr>() + mime.len() + data.len();
    let hdr = MsgHdr {
        magic: MAGIC_CTRL,
        version: PROTO_VERSION,
        msg_type: CTRL_CLIPBOARD_SET,
        payload_len: payload_len as u32,
        flags: 0,
    };
    let cb_hdr = CtrlClipboardHdr {
        mime_len: mime.len() as u32,
        data_len: data.len() as u32,
        serial,
        flags: 0,
    };
    let mut packet = Vec::with_capacity(size_of::<MsgHdr>() + payload_len);
    packet.extend_from_slice(as_bytes(&hdr));
    packet.extend_from_slice(as_bytes(&cb_hdr));
    packet.extend_from_slice(mime);
    packet.extend_from_slice(data);
    Ok(packet)
}

pub(crate) fn encode_ime_preedit_packet(
    text: &[u8],
    cursor_begin: i32,
    cursor_end: i32,
) -> Result<Vec<u8>, i32> {
    if text.len() > CTRL_MAX_CLIP_BYTES as usize {
        return Err(-libc::EMSGSIZE);
    }
    let max_pos = text.len() as i32;
    let cbegin = cursor_begin.clamp(0, max_pos);
    let cend = cursor_end.clamp(cbegin, max_pos);
    let payload_len = size_of::<CtrlImeCommitHdr>() + text.len();
    let hdr = MsgHdr {
        magic: MAGIC_CTRL,
        version: PROTO_VERSION,
        msg_type: CTRL_IME_PREEDIT,
        payload_len: payload_len as u32,
        flags: 0,
    };
    let ime_hdr = CtrlImeCommitHdr {
        text_len: text.len() as u32,
        cursor_pos: cbegin,
        flags: IME_PREEDIT_HAS_CURSOR,
        reserved: cend as u32,
    };
    let mut packet = Vec::with_capacity(size_of::<MsgHdr>() + payload_len);
    packet.extend_from_slice(as_bytes(&hdr));
    packet.extend_from_slice(as_bytes(&ime_hdr));
    packet.extend_from_slice(text);
    Ok(packet)
}

pub(crate) fn encode_dnd_drop_packet(
    token: u64,
    x: i32,
    y: i32,
    mime: &[u8],
    data: &[u8],
) -> Result<Vec<u8>, i32> {
    if token == 0 || mime.len() > CTRL_MAX_MIME_BYTES || data.len() > CTRL_MAX_CLIP_BYTES as usize {
        return Err(-libc::EMSGSIZE);
    }
    let payload_len = size_of::<CtrlDndDropHdr>() + mime.len() + data.len();
    let hdr = MsgHdr {
        magic: MAGIC_CTRL,
        version: PROTO_VERSION,
        msg_type: CTRL_DND_DROP,
        payload_len: payload_len as u32,
        flags: 0,
    };
    let dnd = CtrlDndDropHdr {
        window_token: token,
        x,
        y,
        mime_len: mime.len() as u32,
        data_len: data.len() as u32,
    };
    let mut packet = Vec::with_capacity(size_of::<MsgHdr>() + payload_len);
    packet.extend_from_slice(as_bytes(&hdr));
    packet.extend_from_slice(as_bytes(&dnd));
    packet.extend_from_slice(mime);
    packet.extend_from_slice(data);
    Ok(packet)
}

pub(crate) fn encode_ime_delete_surrounding_packet(before_bytes: u32, after_bytes: u32) -> Vec<u8> {
    let hdr = MsgHdr {
        magic: MAGIC_CTRL,
        version: PROTO_VERSION,
        msg_type: CTRL_IME_DELETE_SURROUNDING,
        payload_len: size_of::<CtrlImeDeleteSurrounding>() as u32,
        flags: 0,
    };
    let body = CtrlImeDeleteSurrounding {
        before_length: before_bytes,
        after_length: after_bytes,
        flags: 0,
        reserved: 0,
    };
    let mut packet =
        Vec::with_capacity(size_of::<MsgHdr>() + size_of::<CtrlImeDeleteSurrounding>());
    packet.extend_from_slice(as_bytes(&hdr));
    packet.extend_from_slice(as_bytes(&body));
    packet
}

pub(crate) fn encode_ime_commit_packet(text: &[u8]) -> Result<Vec<u8>, i32> {
    if text.len() > CTRL_MAX_CLIP_BYTES as usize {
        return Err(-libc::EMSGSIZE);
    }
    let payload_len = size_of::<CtrlImeCommitHdr>() + text.len();
    let hdr = MsgHdr {
        magic: MAGIC_CTRL,
        version: PROTO_VERSION,
        msg_type: CTRL_IME_COMMIT,
        payload_len: payload_len as u32,
        flags: 0,
    };
    let ime_hdr = CtrlImeCommitHdr {
        text_len: text.len() as u32,
        cursor_pos: text.len() as i32,
        flags: 0,
        reserved: 0,
    };
    let mut packet = Vec::with_capacity(size_of::<MsgHdr>() + payload_len);
    packet.extend_from_slice(as_bytes(&hdr));
    packet.extend_from_slice(as_bytes(&ime_hdr));
    packet.extend_from_slice(text);
    Ok(packet)
}

#[cfg(target_os = "android")]
fn probe_android_surface_control() -> bool {
    use std::sync::OnceLock;
    static HAS_SC_AHB: OnceLock<bool> = OnceLock::new();
    *HAS_SC_AHB.get_or_init(|| unsafe {
        let ahb_alloc = libc::dlsym(libc::RTLD_DEFAULT, c"AHardwareBuffer_allocate".as_ptr());
        let ahb_rel = libc::dlsym(libc::RTLD_DEFAULT, c"AHardwareBuffer_release".as_ptr());
        let sc_create = libc::dlsym(
            libc::RTLD_DEFAULT,
            c"ASurfaceControl_createFromWindow".as_ptr(),
        );
        let sc_rel = libc::dlsym(libc::RTLD_DEFAULT, c"ASurfaceControl_release".as_ptr());
        let available =
            !ahb_alloc.is_null() && !ahb_rel.is_null() && !sc_create.is_null() && !sc_rel.is_null();
        if available {
            log_info(
                "CaracalBroker: ASurfaceControl/AHardwareBuffer symbols available; using 3-slot memfd swapchain for ANativeWindow blit compatibility",
            );
        } else {
            log_info(
                "CaracalBroker: ASurfaceControl/AHardwareBuffer unavailable; using 3-slot memfd swapchain fallback",
            );
        }
        available
    })
}

#[cfg(not(target_os = "android"))]
fn probe_android_surface_control() -> bool {
    false
}

fn ctrl_thread_fn(listen_fd: RawFd, cbs: BrokerCallbacks) {
    log_info("CaracalBroker: ctrl.sock thread started");

    while RUNNING.load(Ordering::Acquire) {
        let cfd = match accept_peer(listen_fd, &RUNNING) {
            Ok(fd) => fd,
            Err(err) => {
                if !RUNNING.load(Ordering::Acquire) {
                    break;
                }
                log_warn(&format!("CaracalBroker: ctrl accept error: {err}"));
                thread::sleep(Duration::from_millis(50));
                continue;
            }
        };

        set_sock_timeout_us(cfd, libc::SO_SNDTIMEO, 500_000);

        {
            let mut guard = lock_unpoison(&CTRL_SEND_FD);
            if *guard >= 0 {
                unsafe {
                    libc::close(*guard);
                }
            }
            *guard = cfd;
            CTRL_CONNECTED.store(true, Ordering::Release);
        }

        log_info(&format!("CaracalBroker: ctrl.sock connected fd={cfd}"));

        while RUNNING.load(Ordering::Acquire) {
            let mut hdr_buf = [0u8; size_of::<MsgHdr>()];
            if let Err(rc) = recv_full(cfd, &mut hdr_buf, &RUNNING) {
                log_info(&format!("CaracalBroker: ctrl.sock disconnected rc={rc}"));
                break;
            }
            let Some(hdr) = from_bytes_copy::<MsgHdr>(&hdr_buf) else {
                break;
            };
            if validate_hdr(&hdr, MAGIC_CTRL, CTRL_MAX_FRAME_PAYLOAD).is_err() {
                log_warn(&format!(
                    "CaracalBroker: ctrl.sock invalid hdr magic=0x{:x} ver={} type={} len={}",
                    hdr.magic, hdr.version, hdr.msg_type, hdr.payload_len
                ));
                break;
            }

            match hdr.msg_type {
                CTRL_WINDOW_CREATE => {
                    if hdr.payload_len as usize != size_of::<CtrlWindowCreate>() {
                        log_warn(&format!(
                            "CaracalBroker: WINDOW_CREATE bad payload_len={}",
                            hdr.payload_len
                        ));
                        break;
                    }
                    let mut buf = [0u8; size_of::<CtrlWindowCreate>()];
                    if recv_full(cfd, &mut buf, &RUNNING).is_err() {
                        break;
                    }
                    let Some(wc) = from_bytes_copy::<CtrlWindowCreate>(&buf) else {
                        break;
                    };
                    let mut title = [0u8; 129];
                    copy_title_into(&mut title, &wc.title);
                    log_info(&format!(
                        "CaracalBroker: WINDOW_CREATE token=0x{:x} {}x{}",
                        wc.window_token, wc.width, wc.height
                    ));
                    register_window_slot(wc.window_token, wc.width, wc.height, &title);
                    if let Some(cb) = cbs.on_window_created {
                        unsafe {
                            cb(
                                wc.window_token,
                                wc.width,
                                wc.height,
                                title.as_ptr(),
                                cbs.user_data,
                            );
                        }
                    }
                }
                CTRL_WINDOW_DESTROY => {
                    if hdr.payload_len as usize != size_of::<CtrlWindowId>() {
                        log_warn(&format!(
                            "CaracalBroker: WINDOW_DESTROY bad payload_len={}",
                            hdr.payload_len
                        ));
                        break;
                    }
                    let mut buf = [0u8; size_of::<CtrlWindowId>()];
                    if recv_full(cfd, &mut buf, &RUNNING).is_err() {
                        break;
                    }
                    let Some(wid) = from_bytes_copy::<CtrlWindowId>(&buf) else {
                        break;
                    };
                    log_info(&format!(
                        "CaracalBroker: WINDOW_DESTROY token=0x{:x}",
                        wid.window_token
                    ));
                    destroy_window_slot(wid.window_token, true);
                }
                CTRL_WINDOW_TITLE => {
                    let plen = hdr.payload_len as usize;
                    if !(8..=136).contains(&plen) {
                        if drain_bytes(cfd, plen, &RUNNING).is_err() {
                            break;
                        }
                        continue;
                    }
                    let mut buf = [0u8; 137];
                    if recv_full(cfd, &mut buf[..plen], &RUNNING).is_err() {
                        break;
                    }
                    let mut token_bytes = [0u8; 8];
                    token_bytes.copy_from_slice(&buf[..8]);
                    let token = u64::from_ne_bytes(token_bytes);
                    buf[plen] = 0;
                    update_window_title(token, &buf[8..=plen]);
                }
                CTRL_WINDOW_RESIZE => {
                    let plen = hdr.payload_len as usize;
                    if plen != size_of::<CtrlWindowResize>() {
                        if drain_bytes(cfd, plen, &RUNNING).is_err() {
                            break;
                        }
                        continue;
                    }
                    let mut buf = [0u8; size_of::<CtrlWindowResize>()];
                    if recv_full(cfd, &mut buf, &RUNNING).is_err() {
                        break;
                    }
                    if let Some(wr) = from_bytes_copy::<CtrlWindowResize>(&buf) {
                        update_window_dims(wr.window_token, wr.width, wr.height);
                    }
                }
                CTRL_CLIPBOARD_SET => {
                    let plen = hdr.payload_len as usize;
                    if plen < size_of::<CtrlClipboardHdr>() {
                        log_warn(&format!(
                            "CaracalBroker: CLIPBOARD_SET short payload_len={plen}"
                        ));
                        if plen > 0 && drain_bytes(cfd, plen, &RUNNING).is_err() {
                            break;
                        }
                        continue;
                    }
                    let mut hdr_bytes = [0u8; size_of::<CtrlClipboardHdr>()];
                    if recv_full(cfd, &mut hdr_bytes, &RUNNING).is_err() {
                        break;
                    }
                    let Some(cb_hdr) = from_bytes_copy::<CtrlClipboardHdr>(&hdr_bytes) else {
                        break;
                    };
                    if let Err(rc) = validate_clipboard_hdr(&cb_hdr, hdr.payload_len) {
                        log_warn(&format!(
                            "CaracalBroker: CLIPBOARD_SET invalid header mime_len={} data_len={} plen={} rc={rc}",
                            cb_hdr.mime_len, cb_hdr.data_len, hdr.payload_len
                        ));
                        let rem = plen - size_of::<CtrlClipboardHdr>();
                        if rem > 0 && drain_bytes(cfd, rem, &RUNNING).is_err() {
                            break;
                        }
                        continue;
                    }
                    let mut mime = vec![0u8; cb_hdr.mime_len as usize];
                    if !mime.is_empty() && recv_full(cfd, &mut mime, &RUNNING).is_err() {
                        break;
                    }
                    let mut data = vec![0u8; cb_hdr.data_len as usize];
                    if !data.is_empty() && recv_full(cfd, &mut data, &RUNNING).is_err() {
                        break;
                    }
                    if let Some(cb) = cbs.on_clipboard_changed {
                        unsafe {
                            cb(
                                mime.as_ptr(),
                                mime.len(),
                                data.as_ptr(),
                                data.len(),
                                cbs.user_data,
                            );
                        }
                    }
                }
                CTRL_CURSOR_SHAPE => {
                    if hdr.payload_len as usize != size_of::<CtrlCursorShape>() {
                        if hdr.payload_len > 0
                            && drain_bytes(cfd, hdr.payload_len as usize, &RUNNING).is_err()
                        {
                            break;
                        }
                        continue;
                    }
                    let mut buf = [0u8; size_of::<CtrlCursorShape>()];
                    if recv_full(cfd, &mut buf, &RUNNING).is_err() {
                        break;
                    }
                    if let Some(cs) = from_bytes_copy::<CtrlCursorShape>(&buf) {
                        if let Some(cb) = cbs.on_cursor_shape_changed {
                            unsafe {
                                cb(cs.window_token, cs.shape, cbs.user_data);
                            }
                        }
                    }
                }
                CTRL_POINTER_LOCK => {
                    if hdr.payload_len as usize != size_of::<CtrlPointerLock>() {
                        if hdr.payload_len > 0
                            && drain_bytes(cfd, hdr.payload_len as usize, &RUNNING).is_err()
                        {
                            break;
                        }
                        continue;
                    }
                    let mut buf = [0u8; size_of::<CtrlPointerLock>()];
                    if recv_full(cfd, &mut buf, &RUNNING).is_err() {
                        break;
                    }
                    if let Some(pl) = from_bytes_copy::<CtrlPointerLock>(&buf) {
                        if let Some(cb) = cbs.on_pointer_lock_changed {
                            unsafe {
                                cb(pl.window_token, pl.mode, cbs.user_data);
                            }
                        }
                    }
                }
                CTRL_WINDOW_ICON => {
                    let plen = hdr.payload_len as usize;
                    if plen < size_of::<CtrlWindowIconHdr>() {
                        if plen > 0 && drain_bytes(cfd, plen, &RUNNING).is_err() {
                            break;
                        }
                        continue;
                    }
                    let mut hbuf = [0u8; size_of::<CtrlWindowIconHdr>()];
                    if recv_full(cfd, &mut hbuf, &RUNNING).is_err() {
                        break;
                    }
                    let Some(ih) = from_bytes_copy::<CtrlWindowIconHdr>(&hbuf) else {
                        break;
                    };
                    let rem = plen - size_of::<CtrlWindowIconHdr>();
                    let rgba_len = (ih.width as usize)
                        .saturating_mul(ih.height as usize)
                        .saturating_mul(4);
                    let name_len = ih.name_len as usize;
                    let valid = ih.width as u32 <= CTRL_MAX_ICON_DIM
                        && ih.height as u32 <= CTRL_MAX_ICON_DIM
                        && name_len <= CTRL_MAX_MIME_BYTES
                        && rgba_len.saturating_add(name_len) == rem;
                    if !valid {
                        if rem > 0 && drain_bytes(cfd, rem, &RUNNING).is_err() {
                            break;
                        }
                        continue;
                    }
                    let mut rgba = vec![0u8; rgba_len];
                    if !rgba.is_empty() && recv_full(cfd, &mut rgba, &RUNNING).is_err() {
                        break;
                    }
                    let mut name = vec![0u8; name_len];
                    if !name.is_empty() && recv_full(cfd, &mut name, &RUNNING).is_err() {
                        break;
                    }
                    if let Some(cb) = cbs.on_window_icon_changed {
                        unsafe {
                            cb(
                                ih.window_token,
                                ih.width as u32,
                                ih.height as u32,
                                rgba.as_ptr(),
                                rgba.len(),
                                name.as_ptr(),
                                name.len(),
                                cbs.user_data,
                            );
                        }
                    }
                }
                CTRL_DND_OUT => {
                    let plen = hdr.payload_len as usize;
                    if plen < size_of::<CtrlDndDropHdr>() {
                        if plen > 0 && drain_bytes(cfd, plen, &RUNNING).is_err() {
                            break;
                        }
                        continue;
                    }
                    let mut hbuf = [0u8; size_of::<CtrlDndDropHdr>()];
                    if recv_full(cfd, &mut hbuf, &RUNNING).is_err() {
                        break;
                    }
                    let Some(dh) = from_bytes_copy::<CtrlDndDropHdr>(&hbuf) else {
                        break;
                    };
                    if let Err(rc) = validate_dnd_out_hdr(&dh, hdr.payload_len) {
                        log_warn(&format!(
                            "CaracalBroker: CTRL_DND_OUT invalid header token=0x{:x} mime_len={} data_len={} plen={} rc={rc}",
                            dh.window_token, dh.mime_len, dh.data_len, hdr.payload_len
                        ));
                        let rem = plen - size_of::<CtrlDndDropHdr>();
                        if rem > 0 && drain_bytes(cfd, rem, &RUNNING).is_err() {
                            break;
                        }
                        continue;
                    }
                    let mut mime = vec![0u8; dh.mime_len as usize];
                    if !mime.is_empty() && recv_full(cfd, &mut mime, &RUNNING).is_err() {
                        break;
                    }
                    let mut data = vec![0u8; dh.data_len as usize];
                    if !data.is_empty() && recv_full(cfd, &mut data, &RUNNING).is_err() {
                        break;
                    }
                    if let Some(cb) = cbs.on_drag_out_requested {
                        unsafe {
                            cb(
                                dh.window_token,
                                mime.as_ptr(),
                                mime.len(),
                                data.as_ptr(),
                                data.len(),
                                cbs.user_data,
                            );
                        }
                    }
                }
                _ => {
                    if hdr.payload_len > 0
                        && drain_bytes(cfd, hdr.payload_len as usize, &RUNNING).is_err()
                    {
                        break;
                    }
                }
            }
        }

        {
            let mut guard = lock_unpoison(&CTRL_SEND_FD);
            if *guard == cfd {
                *guard = -1;
                CTRL_CONNECTED.store(false, Ordering::Release);
            }
        }
        unsafe {
            libc::close(cfd);
        }

        clear_all_windows(RUNNING.load(Ordering::Acquire));
    }

    log_info("CaracalBroker: ctrl.sock thread exiting");
}

fn input_thread_fn(listen_fd: RawFd) {
    log_info("CaracalBroker: input.sock thread started");

    while RUNNING.load(Ordering::Acquire) {
        let cfd = match accept_peer(listen_fd, &RUNNING) {
            Ok(fd) => fd,
            Err(err) => {
                if !RUNNING.load(Ordering::Acquire) {
                    break;
                }
                log_warn(&format!("CaracalBroker: input accept error: {err}"));
                thread::sleep(Duration::from_millis(50));
                continue;
            }
        };

        set_sock_timeout_us(cfd, libc::SO_SNDTIMEO, 50_000);

        {
            let mut guard = lock_unpoison(&INPUT_SEND_FD);
            if *guard >= 0 {
                unsafe {
                    libc::close(*guard);
                }
            }
            *guard = cfd;
        }

        log_info(&format!("CaracalBroker: input.sock connected fd={cfd}"));

        let mut buf = [0u8; 64];
        while RUNNING.load(Ordering::Acquire) {
            let mut pfd = libc::pollfd {
                fd: cfd,
                events: libc::POLLIN,
                revents: 0,
            };
            let pr = unsafe { libc::poll(&mut pfd, 1, 200) };
            if pr < 0 {
                if last_errno() == libc::EINTR {
                    continue;
                }
                break;
            }
            if pr == 0 {
                continue;
            }
            let n = unsafe { libc::recv(cfd, buf.as_mut_ptr().cast(), buf.len(), 0) };
            if n < 0 {
                let err = last_errno();
                if err == libc::EINTR || err == libc::EAGAIN || err == libc::EWOULDBLOCK {
                    continue;
                }
                break;
            }
            if n == 0 {
                break;
            }
            // Incoming INPUT_READY bytes are drained cleanly.
        }

        {
            let mut guard = lock_unpoison(&INPUT_SEND_FD);
            if *guard == cfd {
                *guard = -1;
            }
        }
        unsafe {
            libc::close(cfd);
        }
        log_info("CaracalBroker: input.sock disconnected");
    }

    log_info("CaracalBroker: input.sock thread exiting");
}

fn register_present_fd(fd: RawFd) -> bool {
    let mut clients = lock_unpoison(&PRESENT_CLIENTS);
    if clients.active_count >= MAX_PRESENT_CLIENTS {
        return false;
    }
    if let Some(slot) = clients.fds.iter_mut().find(|s| **s < 0) {
        *slot = fd;
    }
    clients.active_count += 1;
    true
}

fn unregister_present_fd(fd: RawFd) {
    let mut clients = lock_unpoison(&PRESENT_CLIENTS);
    if let Some(slot) = clients.fds.iter_mut().find(|s| **s == fd) {
        *slot = -1;
    }
    clients.active_count = clients.active_count.saturating_sub(1);
    PRESENT_COND.notify_all();
}

struct PresentFdGuard(RawFd);

impl Drop for PresentFdGuard {
    fn drop(&mut self) {
        unregister_present_fd(self.0);
        unsafe {
            libc::close(self.0);
        }
    }
}

struct MmapSlotGuard {
    fd: RawFd,
    map: *mut u8,
    size: usize,
}

impl MmapSlotGuard {
    const fn empty() -> Self {
        Self {
            fd: -1,
            map: ptr::null_mut(),
            size: 0,
        }
    }
}

impl Drop for MmapSlotGuard {
    fn drop(&mut self) {
        if !self.map.is_null() && self.size > 0 {
            unsafe {
                libc::munmap(self.map.cast(), self.size);
            }
        }
        if self.fd >= 0 {
            unsafe {
                libc::close(self.fd);
            }
        }
    }
}

pub(crate) fn wait_fence_fd(fd: RawFd, timeout_ms: libc::c_int) {
    if fd < 0 {
        return;
    }
    let mut pfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    loop {
        let pr = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        if pr < 0 && last_errno() == libc::EINTR {
            continue;
        }
        break;
    }
}

#[cfg(test)]
fn recv_frame_with_fence(
    fd: RawFd,
    running: &AtomicBool,
) -> Result<(PresentFrame, Option<RawFd>), i32> {
    loop {
        if let Some(res) = recv_frame_with_fence_poll(fd, running, 200)? {
            return Ok(res);
        }
    }
}

fn recv_frame_with_fence_poll(
    fd: RawFd,
    running: &AtomicBool,
    timeout_ms: libc::c_int,
) -> Result<Option<(PresentFrame, Option<RawFd>)>, i32> {
    let mut buf = [0u8; size_of::<PresentFrame>()];
    let mut got = 0usize;
    let mut fence_fd: Option<RawFd> = None;

    while got < buf.len() {
        if !running.load(Ordering::Acquire) {
            if let Some(ffd) = fence_fd.take() {
                unsafe {
                    libc::close(ffd);
                }
            }
            return Err(-libc::ESHUTDOWN);
        }
        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let pr = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        if pr < 0 {
            let err = last_errno();
            if err == libc::EINTR {
                continue;
            }
            if let Some(ffd) = fence_fd.take() {
                unsafe {
                    libc::close(ffd);
                }
            }
            return Err(-err);
        }
        if pr == 0 {
            if got == 0 {
                if let Some(ffd) = fence_fd.take() {
                    unsafe {
                        libc::close(ffd);
                    }
                }
                return Ok(None);
            }
            continue;
        }
        let mut fds = [-1 as RawFd; 4];
        match recv_with_fds(fd, &mut buf[got..], &mut fds) {
            Ok((0, n_fds)) => {
                for &rfd in &fds[..n_fds] {
                    if rfd >= 0 {
                        unsafe {
                            libc::close(rfd);
                        }
                    }
                }
                if let Some(ffd) = fence_fd.take() {
                    unsafe {
                        libc::close(ffd);
                    }
                }
                return Err(-libc::ECONNRESET);
            }
            Ok((n, n_fds)) => {
                for &rfd in &fds[..n_fds] {
                    if rfd < 0 {
                        continue;
                    }
                    if fence_fd.is_none() {
                        fence_fd = Some(rfd);
                    } else {
                        unsafe {
                            libc::close(rfd);
                        }
                    }
                }
                got += n;
            }
            Err(rc) if rc == -libc::EINTR || rc == -libc::EAGAIN || rc == -libc::EWOULDBLOCK => {
                continue;
            }
            Err(rc) => {
                if let Some(ffd) = fence_fd.take() {
                    unsafe {
                        libc::close(ffd);
                    }
                }
                return Err(rc);
            }
        }
    }

    let Some(frame) = from_bytes_copy::<PresentFrame>(&buf) else {
        if let Some(ffd) = fence_fd.take() {
            unsafe {
                libc::close(ffd);
            }
        }
        return Err(-libc::EPROTO);
    };
    Ok(Some((frame, fence_fd)))
}

struct BlitGeomCache {
    win_addr: usize,
    width: u32,
    height: u32,
    packed_scratch: Vec<u8>,
    swizzle_scratch: Vec<u8>,
}

impl BlitGeomCache {
    const fn empty() -> Self {
        Self {
            win_addr: 0,
            width: 0,
            height: 0,
            packed_scratch: Vec::new(),
            swizzle_scratch: Vec::new(),
        }
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn blit_rgba_to_native_window(
    win: *mut ANativeWindow,
    src_map: *const u8,
    src_w: u32,
    src_h: u32,
    src_stride_bytes: usize,
    frame_flags: u16,
    out_w: u32,
    out_h: u32,
    scratch: &mut Vec<u8>,
    geom: &mut BlitGeomCache,
) -> bool {
    let use_native_out = out_w > 0 && out_h > 0;
    let (target_w, target_h) = if use_native_out {
        (out_w, out_h)
    } else {
        (src_w, src_h)
    };

    if (win as usize) != geom.win_addr || target_w != geom.width || target_h != geom.height {
        let _ = ANativeWindow_setBuffersGeometry(
            win,
            target_w as i32,
            target_h as i32,
            WINDOW_FORMAT_RGBA_8888,
        );
        geom.win_addr = win as usize;
        geom.width = target_w;
        geom.height = target_h;
    }

    let mut buf = MaybeUninit::<ANativeWindowBuffer>::uninit();
    if ANativeWindow_lock(win, buf.as_mut_ptr(), ptr::null_mut()) != 0 {
        return false;
    }
    let buf = buf.assume_init();
    if !buf.bits.is_null() && buf.width > 0 && buf.height > 0 && buf.stride > 0 {
        let dst_stride_bytes = (buf.stride as usize) * 4;
        let dst_base = buf.bits.cast::<u8>();
        let buf_w = (buf.width as u32).min(target_w);
        let buf_h = (buf.height as u32).min(target_h);
        let (off_x, off_y, fit_w, fit_h) = if use_native_out {
            compute_contain_rect(src_w, src_h, buf_w, buf_h)
        } else {
            (0, 0, src_w.min(buf_w), src_h.min(buf_h))
        };

        if off_x > 0 || off_y > 0 || fit_w < buf_w || fit_h < buf_h {
            const BG: [u8; 4] = [0x14, 0x1A, 0x24, 0xFF];
            let bg_u32 = u32::from_ne_bytes(BG);
            let total_rows = buf.height as usize;
            let row_px = buf.width as usize;
            let top_end = (off_y as usize).min(total_rows);
            let bot_start = (off_y as usize)
                .saturating_add(fit_h as usize)
                .min(total_rows);
            let left_end = (off_x as usize).min(row_px);
            let right_start = (off_x as usize).saturating_add(fit_w as usize).min(row_px);

            for y in 0..top_end {
                let row = dst_base.add(y * dst_stride_bytes).cast::<u32>();
                std::slice::from_raw_parts_mut(row, row_px).fill(bg_u32);
            }
            for y in bot_start..total_rows {
                let row = dst_base.add(y * dst_stride_bytes).cast::<u32>();
                std::slice::from_raw_parts_mut(row, row_px).fill(bg_u32);
            }
            if left_end > 0 || right_start < row_px {
                for y in top_end..bot_start {
                    let row = dst_base.add(y * dst_stride_bytes).cast::<u32>();
                    if left_end > 0 {
                        std::slice::from_raw_parts_mut(row, left_end).fill(bg_u32);
                    }
                    if right_start < row_px {
                        std::slice::from_raw_parts_mut(row.add(right_start), row_px - right_start)
                            .fill(bg_u32);
                    }
                }
            }
        }

        let dst_off_bytes = (off_y as usize) * dst_stride_bytes + (off_x as usize) * 4;
        if fit_w == src_w && fit_h == src_h {
            let row_bytes = (fit_w as usize) * 4;
            if frame_flags != 0 {
                // Single-pass direct row swizzle into the locked ANativeWindow buffer.
                let bgra = (frame_flags & PRESENT_FRAME_BGRA) != 0;
                let opaque = (frame_flags & PRESENT_FRAME_OPAQUE) != 0;
                for y in 0..(fit_h as usize) {
                    let srow =
                        std::slice::from_raw_parts(src_map.add(y * src_stride_bytes), row_bytes);
                    let drow = std::slice::from_raw_parts_mut(
                        dst_base.add(dst_off_bytes + y * dst_stride_bytes),
                        row_bytes,
                    );
                    swizzle_row_to_rgba(srow, drow, bgra, opaque);
                }
            } else if off_x == 0
                && src_stride_bytes == dst_stride_bytes
                && row_bytes == src_stride_bytes
            {
                ptr::copy_nonoverlapping(
                    src_map,
                    dst_base.add(dst_off_bytes),
                    row_bytes * (fit_h as usize),
                );
            } else {
                for y in 0..(fit_h as usize) {
                    ptr::copy_nonoverlapping(
                        src_map.add(y * src_stride_bytes),
                        dst_base.add(dst_off_bytes + y * dst_stride_bytes),
                        row_bytes,
                    );
                }
            }
        } else {
            let (eff_src_ptr, eff_src_stride) = if frame_flags != 0 {
                let raw_len = src_stride_bytes.saturating_mul(src_h as usize);
                let raw_slice = std::slice::from_raw_parts(src_map, raw_len);
                let st = swizzle_buffer_to_rgba(
                    raw_slice,
                    src_stride_bytes,
                    src_w,
                    src_h,
                    frame_flags,
                    &mut geom.swizzle_scratch,
                );
                (geom.swizzle_scratch.as_ptr(), st)
            } else {
                (src_map, src_stride_bytes)
            };
            let src_len = eff_src_stride.saturating_mul(src_h as usize);
            if UPSCALE_ENABLED.load(Ordering::Relaxed)
                && fit_w > src_w
                && fit_h > src_h
                && compute_upscale_dims(src_w, src_h, fit_w, fit_h) == Some((fit_w, fit_h))
            {
                let cb = *lock_unpoison(&FRAME_UPSCALER);
                if off_x == 0 {
                    let rem_rows = (buf.height as usize).saturating_sub(off_y as usize);
                    let dst_ptr = dst_base.add((off_y as usize) * dst_stride_bytes);
                    let dst_len = dst_stride_bytes.saturating_mul(rem_rows);
                    let neural_ok = cb.is_some_and(|f| {
                        f(
                            eff_src_ptr,
                            src_w,
                            src_h,
                            eff_src_stride,
                            dst_ptr,
                            fit_w,
                            fit_h,
                            dst_stride_bytes,
                        )
                    });
                    if !neural_ok {
                        let src_slice = std::slice::from_raw_parts(eff_src_ptr, src_len);
                        let dst_slice = std::slice::from_raw_parts_mut(dst_ptr, dst_len);
                        upscale_rgba_cas(
                            src_slice,
                            src_w,
                            src_h,
                            eff_src_stride,
                            scratch,
                            dst_slice,
                            fit_w,
                            fit_h,
                            dst_stride_bytes,
                        );
                    }
                } else {
                    let packed_stride = (fit_w as usize) * 4;
                    let packed_len = packed_stride.saturating_mul(fit_h as usize);
                    if geom.packed_scratch.len() < packed_len {
                        geom.packed_scratch.resize(packed_len, 0);
                    }
                    let packed = &mut geom.packed_scratch[..packed_len];
                    let neural_ok = cb.is_some_and(|f| {
                        f(
                            eff_src_ptr,
                            src_w,
                            src_h,
                            eff_src_stride,
                            packed.as_mut_ptr(),
                            fit_w,
                            fit_h,
                            packed_stride,
                        )
                    });
                    if !neural_ok {
                        let src_slice = std::slice::from_raw_parts(eff_src_ptr, src_len);
                        upscale_rgba_cas(
                            src_slice,
                            src_w,
                            src_h,
                            eff_src_stride,
                            scratch,
                            packed,
                            fit_w,
                            fit_h,
                            packed_stride,
                        );
                    }
                    for y in 0..(fit_h as usize) {
                        ptr::copy_nonoverlapping(
                            packed.as_ptr().add(y * packed_stride),
                            dst_base.add(dst_off_bytes + y * dst_stride_bytes),
                            packed_stride,
                        );
                    }
                }
            } else {
                let src_slice = std::slice::from_raw_parts(eff_src_ptr, src_len);
                let dst_len = dst_stride_bytes.saturating_mul(buf.height as usize);
                let dst_full = std::slice::from_raw_parts_mut(dst_base, dst_len);
                scale_rgba_fit(
                    src_slice,
                    src_w,
                    src_h,
                    eff_src_stride,
                    &mut dst_full[dst_off_bytes..],
                    fit_w,
                    fit_h,
                    dst_stride_bytes,
                );
            }
        }
    }
    ANativeWindow_unlockAndPost(win) == 0
}

fn detach_gl_if_win_changed(token: u64, gl_presenter: &mut GlPresenter) {
    if !gl_presenter.has_surface() {
        return;
    }
    let slot_idx_opt = {
        let wins = lock_unpoison(&WINDOWS);
        wins.iter().position(|w| w.in_use && w.token == token)
    };
    let Some(slot_idx) = slot_idx_opt else {
        gl_presenter.unbind_surface();
        return;
    };
    let _geom = lock_unpoison(&SURFACE_BLIT_LOCKS[slot_idx]);
    let current_win = {
        let wins = lock_unpoison(&WINDOWS);
        let wslot = &wins[slot_idx];
        if wslot.in_use && wslot.token == token {
            wslot.native_win
        } else {
            ptr::null_mut()
        }
    };
    if current_win != gl_presenter.bound_win() {
        gl_presenter.unbind_surface();
    }
}

fn detach_swapchain_presenters_if_win_changed(
    token: u64,
    gl_presenter: &mut GlPresenter,
    sc_presenter: &mut SurfaceControlPresenter,
    ahb_cache: &mut AhbImportCache,
) {
    if !gl_presenter.has_surface() && !sc_presenter.has_surface() {
        return;
    }
    let slot_idx_opt = {
        let wins = lock_unpoison(&WINDOWS);
        wins.iter().position(|w| w.in_use && w.token == token)
    };
    let Some(slot_idx) = slot_idx_opt else {
        gl_presenter.unbind_surface();
        sc_presenter.unbind_surface();
        ahb_cache.clear();
        return;
    };
    let _geom = lock_unpoison(&SURFACE_BLIT_LOCKS[slot_idx]);
    let current_win = {
        let wins = lock_unpoison(&WINDOWS);
        let wslot = &wins[slot_idx];
        if wslot.in_use && wslot.token == token {
            wslot.native_win
        } else {
            ptr::null_mut()
        }
    };
    if gl_presenter.has_surface() && current_win != gl_presenter.bound_win() {
        gl_presenter.unbind_surface();
    }
    if sc_presenter.has_surface() && current_win != sc_presenter.bound_win() {
        sc_presenter.unbind_surface();
        ahb_cache.clear();
    }
}

fn present_swapchain_loop(cfd: RawFd, token: u64, width: u32, height: u32, session_dir: &str) {
    let _ = probe_android_surface_control();

    let stride_bytes = width * 4;
    let tr_off = trailer_offset(stride_bytes, height);
    let Some(slot_size) = tr_off.checked_add(PRESENT_TRAILER_BYTES as usize) else {
        log_error("CaracalBroker: present.sock swapchain size overflow");
        return;
    };
    let Ok(slot_size_u32) = u32::try_from(slot_size) else {
        log_error("CaracalBroker: present.sock swapchain slot size exceeds u32");
        return;
    };

    let mut slots = [const { MmapSlotGuard::empty() }; SWAPCHAIN_SLOTS];
    let mut slot_fds = [-1 as RawFd; SWAPCHAIN_SLOTS];

    for i in 0..SWAPCHAIN_SLOTS {
        let shm_fd = match create_shm_fd(session_dir, slot_size) {
            Ok(fd) => fd,
            Err(err) => {
                log_error(&format!(
                    "CaracalBroker: present.sock swapchain slot {i} create_shm_fd({slot_size}) failed: {err}"
                ));
                return;
            }
        };
        slots[i].fd = shm_fd;
        slot_fds[i] = shm_fd;

        let map_raw = unsafe {
            libc::mmap(
                ptr::null_mut(),
                slot_size,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                shm_fd,
                0,
            )
        };
        if map_raw == libc::MAP_FAILED {
            log_error(&format!(
                "CaracalBroker: present.sock swapchain slot {i} mmap({slot_size}) failed errno={}",
                last_errno()
            ));
            return;
        }
        slots[i].map = map_raw.cast::<u8>();
        slots[i].size = slot_size;
    }

    let use_gl = gl_present_available();
    let use_ahb_zc = surface_control_available() || gl_ahb_import_available();
    let mut meta_format = PRESENT_FMT_RGBA8888 | PRESENT_FMT_SWAPCHAIN | PRESENT_FMT_SLOT_DAMAGE;
    if use_gl {
        meta_format |= PRESENT_FMT_BGRA_PASSTHROUGH;
    }
    if use_ahb_zc {
        meta_format |= PRESENT_FMT_AHB_ZERO_COPY;
    }
    let meta = PresentMeta {
        magic: MAGIC_META,
        width,
        height,
        stride_bytes,
        size: slot_size_u32,
        format: meta_format,
        count: PRESENT_SWAPCHAIN_SLOTS,
    };
    match send_with_fds(cfd, as_bytes(&meta), &slot_fds) {
        Ok(n) if n == size_of::<PresentMeta>() => {}
        Ok(_) => {
            log_warn("CaracalBroker: present.sock swapchain short send_with_fds");
            return;
        }
        Err(rc) => {
            log_warn(&format!(
                "CaracalBroker: present.sock swapchain send_with_fds failed rc={rc}"
            ));
            return;
        }
    }

    set_window_present_mode(token, PRESENT_MODE_SWAPCHAIN);
    log_info(&format!(
        "CaracalBroker: present.sock swapchain bound token=0x{token:x} {width}x{height} slots={SWAPCHAIN_SLOTS} slot_size={slot_size} gl={use_gl} ahb_zc={use_ahb_zc}"
    ));

    let mut upscale_scratch = Vec::new();
    let mut gl_presenter = GlPresenter::new();
    let mut sc_presenter = SurfaceControlPresenter::new();
    let mut ahb_cache = AhbImportCache::new();
    let mut last_gpu_px00 = 0u32;
    let mut sampled_gpu_px00 = false;

    while RUNNING.load(Ordering::Acquire) {
        let poll_ms = if gl_presenter.has_surface() || sc_presenter.has_surface() {
            50
        } else {
            200
        };
        let (frame, fence_fd) = match recv_frame_with_fence_poll(cfd, &RUNNING, poll_ms) {
            Ok(Some(res)) => res,
            Ok(None) => {
                detach_swapchain_presenters_if_win_changed(
                    token,
                    &mut gl_presenter,
                    &mut sc_presenter,
                    &mut ahb_cache,
                );
                continue;
            }
            Err(_) => break,
        };
        let mut acquire_fence_fd = if (frame.flags & PRESENT_FRAME_HAS_FENCE) != 0 {
            fence_fd.unwrap_or(-1)
        } else {
            if let Some(f) = fence_fd {
                if f >= 0 {
                    unsafe { libc::close(f) };
                }
            }
            -1
        };

        if frame.magic != PRESENT_FRAME_MAGIC || (frame.slot as u32) >= PRESENT_SWAPCHAIN_SLOTS {
            if acquire_fence_fd >= 0 {
                unsafe { libc::close(acquire_fence_fd) };
            }
            log_warn(&format!(
                "CaracalBroker: present.sock swapchain invalid frame magic=0x{:x} slot={}",
                frame.magic, frame.slot
            ));
            break;
        }

        let slot_map = slots[frame.slot as usize].map;
        let slot_len = slots[frame.slot as usize].size;
        let mut rel_flags = 0u16;
        let mut release_fence_opt: Option<RawFd> = None;

        if (frame.flags & PRESENT_FRAME_GPU_RES) != 0 {
            let gpu_ref = if tr_off + size_of::<PresentGpuRef>() <= slot_len {
                let slice = unsafe {
                    std::slice::from_raw_parts(slot_map.add(tr_off), size_of::<PresentGpuRef>())
                };
                from_bytes_copy::<PresentGpuRef>(slice)
                    .filter(|r| r.magic == MAGIC_GPU && r.ahb_token != 0)
            } else {
                None
            };
            let Some(gpu_ref) = gpu_ref else {
                if acquire_fence_fd >= 0 {
                    unsafe { libc::close(acquire_fence_fd) };
                }
                log_warn(&format!(
                    "CaracalBroker: invalid PresentGpuRef for token=0x{token:x}"
                ));
                break;
            };

            let gpu_damage = if (frame.flags & PRESENT_FRAME_HAS_DAMAGE) != 0
                && tr_off + size_of::<PresentGpuRef>() + size_of::<PresentDamage>() <= slot_len
            {
                let slice = unsafe {
                    std::slice::from_raw_parts(
                        slot_map.add(tr_off + size_of::<PresentGpuRef>()),
                        size_of::<PresentDamage>(),
                    )
                };
                from_bytes_copy::<PresentDamage>(slice).filter(|d| d.magic == MAGIC_TRLR)
            } else {
                None
            };

            let ahb = ahb_cache.get_or_import(gpu_ref.ahb_token, session_dir);
            if !ahb.is_null() && !sampled_gpu_px00 {
                sampled_gpu_px00 = true;
                if let Some(raw_px) = AhbImportCache::sample_pixel00_rgba(ahb) {
                    last_gpu_px00 = pixel_to_rgba(raw_px, frame.flags & PRESENT_FRAME_OPAQUE);
                }
            }

            let slot_idx_opt = {
                let mut wins = lock_unpoison(&WINDOWS);
                wins.iter_mut()
                    .enumerate()
                    .find(|(_, w)| w.in_use && w.token == token)
                    .map(|(idx, wslot)| {
                        wslot.frame_count = wslot.frame_count.wrapping_add(1);
                        if sampled_gpu_px00 {
                            wslot.last_pixel_rgba = last_gpu_px00;
                        }
                        idx
                    })
            };

            if let Some(slot_idx) = slot_idx_opt {
                let _geom = lock_unpoison(&SURFACE_BLIT_LOCKS[slot_idx]);
                let (win, out_w, out_h) = {
                    let wins = lock_unpoison(&WINDOWS);
                    let wslot = &wins[slot_idx];
                    if wslot.in_use && wslot.token == token && !wslot.native_win.is_null() {
                        unsafe { ANativeWindow_acquire(wslot.native_win) };
                        (wslot.native_win, wslot.output_width, wslot.output_height)
                    } else {
                        (ptr::null_mut(), 0, 0)
                    }
                };
                if !win.is_null() && !ahb.is_null() {
                    let upscale_on = UPSCALE_ENABLED.load(Ordering::Relaxed);
                    let opaque = (frame.flags & PRESENT_FRAME_OPAQUE) != 0;
                    let mut presented = false;
                    // Priority 1: Direct zero-copy SurfaceControl HWC scanout (when CAS is off).
                    if !upscale_on {
                        if let Ok(prev_rel) = unsafe {
                            sc_presenter.present_ahb(
                                win,
                                ahb,
                                gpu_ref.width,
                                gpu_ref.height,
                                out_w,
                                out_h,
                                opaque,
                                gpu_damage,
                                acquire_fence_fd,
                            )
                        } {
                            // ASurfaceTransaction_setBuffer took ownership of acquire_fence_fd.
                            acquire_fence_fd = -1;
                            release_fence_opt = prev_rel;
                            if gl_presenter.has_surface() {
                                gl_presenter.unbind_surface();
                            }
                            presented = true;
                        }
                    }
                    // Priority 2: Zero-copy EGLImageKHR texture (for ImageReader or CAS sharpening).
                    if !presented {
                        if sc_presenter.has_surface() {
                            sc_presenter.unbind_surface();
                        }
                        if let Ok(rel_opt) = unsafe {
                            gl_presenter.present_ahb(
                                win,
                                gpu_ref.ahb_token,
                                ahb,
                                gpu_ref.width,
                                gpu_ref.height,
                                out_w,
                                out_h,
                                frame.flags,
                                gpu_damage,
                                upscale_on,
                                &mut acquire_fence_fd,
                            )
                        } {
                            release_fence_opt = rel_opt;
                            presented = true;
                        }
                    }
                    unsafe { ANativeWindow_release(win) };
                    if !presented {
                        rel_flags |= PRESENT_REL_UNUSABLE;
                    }
                } else {
                    if !win.is_null() {
                        unsafe { ANativeWindow_release(win) };
                    }
                    if ahb.is_null() {
                        rel_flags |= PRESENT_REL_UNUSABLE;
                    }
                    sc_presenter.unbind_surface();
                    gl_presenter.unbind_surface();
                }
            } else {
                sc_presenter.unbind_surface();
                gl_presenter.unbind_surface();
                rel_flags |= PRESENT_REL_UNUSABLE;
            }
        } else {
            if acquire_fence_fd >= 0 {
                wait_fence_fd(acquire_fence_fd, FENCE_WAIT_TIMEOUT_MS);
            }
            if sc_presenter.has_surface() {
                sc_presenter.unbind_surface();
            }

            let mut raw_px00 = 0u32;
            unsafe {
                ptr::copy_nonoverlapping(
                    slot_map,
                    (&mut raw_px00 as *mut u32).cast::<u8>(),
                    size_of::<u32>(),
                );
            }
            let px00 = pixel_to_rgba(raw_px00, frame.flags);
            let damage = if (frame.flags & PRESENT_FRAME_HAS_DAMAGE) != 0
                && tr_off + size_of::<PresentDamage>() <= slot_len
            {
                let slice = unsafe {
                    std::slice::from_raw_parts(slot_map.add(tr_off), size_of::<PresentDamage>())
                };
                from_bytes_copy::<PresentDamage>(slice).filter(|d| d.magic == MAGIC_TRLR)
            } else {
                None
            };

            let slot_idx_opt = {
                let mut wins = lock_unpoison(&WINDOWS);
                wins.iter_mut()
                    .enumerate()
                    .find(|(_, w)| w.in_use && w.token == token)
                    .map(|(idx, wslot)| {
                        wslot.frame_count = wslot.frame_count.wrapping_add(1);
                        wslot.last_pixel_rgba = px00;
                        idx
                    })
            };

            if let Some(slot_idx) = slot_idx_opt {
                let mut geom = lock_unpoison(&SURFACE_BLIT_LOCKS[slot_idx]);
                let (win, out_w, out_h) = {
                    let wins = lock_unpoison(&WINDOWS);
                    let wslot = &wins[slot_idx];
                    if wslot.in_use && wslot.token == token && !wslot.native_win.is_null() {
                        unsafe {
                            ANativeWindow_acquire(wslot.native_win);
                        }
                        (wslot.native_win, wslot.output_width, wslot.output_height)
                    } else {
                        (ptr::null_mut(), 0, 0)
                    }
                };
                if !win.is_null() {
                    let upscale_on = UPSCALE_ENABLED.load(Ordering::Relaxed);
                    let cb = if upscale_on {
                        *lock_unpoison(&FRAME_UPSCALER)
                    } else {
                        None
                    };
                    let params = PresentParams {
                        src_map: slot_map,
                        src_w: width,
                        src_h: height,
                        src_stride_bytes: stride_bytes as usize,
                        out_w,
                        out_h,
                        frame_flags: frame.flags,
                        damage,
                        upscale_enabled: upscale_on,
                    };
                    let ok = unsafe {
                        if gl_presenter.present(win, &params, cb, &mut geom.packed_scratch) {
                            true
                        } else {
                            blit_rgba_to_native_window(
                                win,
                                slot_map,
                                width,
                                height,
                                stride_bytes as usize,
                                frame.flags,
                                out_w,
                                out_h,
                                &mut upscale_scratch,
                                &mut geom,
                            )
                        }
                    };
                    unsafe {
                        ANativeWindow_release(win);
                    }
                    if !ok {
                        rel_flags |= PRESENT_REL_UNUSABLE;
                    }
                } else if gl_presenter.has_surface() {
                    gl_presenter.unbind_surface();
                }
            } else {
                gl_presenter.unbind_surface();
                rel_flags |= PRESENT_REL_UNUSABLE;
            }
        }

        if acquire_fence_fd >= 0 {
            unsafe { libc::close(acquire_fence_fd) };
        }

        if release_fence_opt.is_some_and(|f| f >= 0) {
            rel_flags |= PRESENT_REL_HAS_FENCE;
        }
        let release = PresentRelease {
            magic: PRESENT_RELEASE_MAGIC,
            slot: frame.slot,
            flags: rel_flags,
        };
        let send_ok = if let Some(rel_fd) = release_fence_opt.filter(|&f| f >= 0) {
            let ok = send_with_fds(cfd, as_bytes(&release), &[rel_fd]).is_ok();
            unsafe { libc::close(rel_fd) };
            ok
        } else {
            send_full(cfd, as_bytes(&release)).is_ok()
        };
        if !send_ok {
            break;
        }
        if (rel_flags & PRESENT_REL_UNUSABLE) != 0 {
            log_warn(&format!(
                "CaracalBroker: present.sock swapchain unusable for token=0x{token:x}; signaling fallback"
            ));
            break;
        }
    }

    sc_presenter.unbind_surface();
    ahb_cache.clear();
    gl_presenter.unbind_surface();
    log_info(&format!(
        "CaracalBroker: present.sock swapchain disconnected token=0x{token:x}"
    ));
}

fn present_memfd_loop(cfd: RawFd, token: u64, width: u32, height: u32, session_dir: &str) {
    let mut slot = MmapSlotGuard::empty();

    let stride_bytes = width * 4;
    let tr_off = trailer_offset(stride_bytes, height);
    let total_size = tr_off + PRESENT_TRAILER_BYTES as usize;

    let shm_fd = match create_shm_fd(session_dir, total_size) {
        Ok(fd) => fd,
        Err(err) => {
            log_error(&format!(
                "CaracalBroker: present.sock create_shm_fd({total_size}) failed: {err}"
            ));
            return;
        }
    };
    slot.fd = shm_fd;

    let map_raw = unsafe {
        libc::mmap(
            ptr::null_mut(),
            total_size,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            shm_fd,
            0,
        )
    };
    if map_raw == libc::MAP_FAILED {
        log_error(&format!(
            "CaracalBroker: present.sock mmap({total_size}) failed errno={}",
            last_errno()
        ));
        return;
    }
    let map = map_raw.cast::<u8>();
    slot.map = map;
    slot.size = total_size;

    let tr = unsafe { map.add(tr_off).cast::<PresentTrailer>() };
    unsafe {
        ptr::write_bytes(tr, 0, 1);
        (*tr).magic = MAGIC_TRLR;
        (*tr).content_width = width;
        (*tr).content_height = height;
    }

    let meta = PresentMeta {
        magic: MAGIC_META,
        width,
        height,
        stride_bytes,
        size: total_size as u32,
        format: PRESENT_FMT_RGBA8888,
        count: 1,
    };
    match send_with_fds(cfd, as_bytes(&meta), &[shm_fd]) {
        Ok(n) if n == size_of::<PresentMeta>() => {}
        Ok(_) => {
            log_warn("CaracalBroker: present.sock short send_with_fds");
            return;
        }
        Err(rc) => {
            log_warn(&format!(
                "CaracalBroker: present.sock send_with_fds failed rc={rc}"
            ));
            return;
        }
    }

    set_window_present_mode(token, PRESENT_MODE_MEMFD);
    log_info(&format!(
        "CaracalBroker: present.sock bound token=0x{token:x} {width}x{height} size={total_size}"
    ));

    let mut upscale_scratch = Vec::new();
    let mut gl_presenter = GlPresenter::new();

    while RUNNING.load(Ordering::Acquire) {
        let mut pfd = libc::pollfd {
            fd: cfd,
            events: libc::POLLIN,
            revents: 0,
        };
        let poll_ms = if gl_presenter.has_surface() { 50 } else { 200 };
        let pr = unsafe { libc::poll(&mut pfd, 1, poll_ms) };
        if pr < 0 {
            if last_errno() == libc::EINTR {
                continue;
            }
            break;
        }
        if pr == 0 {
            detach_gl_if_win_changed(token, &mut gl_presenter);
            continue;
        }

        let mut ack = 0u8;
        let n = unsafe { libc::recv(cfd, (&mut ack as *mut u8).cast(), 1, 0) };
        if n < 0 {
            let err = last_errno();
            if err == libc::EINTR || err == libc::EAGAIN || err == libc::EWOULDBLOCK {
                continue;
            }
            break;
        }
        if n == 0 {
            break;
        }
        if ack != PRESENT_ACK {
            continue;
        }

        unsafe {
            let _ = trailer_read_lock(tr);
            if (*tr).magic != MAGIC_TRLR {
                trailer_read_unlock(tr);
                continue;
            }

            let mut px00 = 0u32;
            ptr::copy_nonoverlapping(map, (&mut px00 as *mut u32).cast::<u8>(), size_of::<u32>());

            let cw = (*tr).content_width;
            let ch = (*tr).content_height;
            let src_w = if cw > 0 && cw <= width { cw } else { width };
            let src_h = if ch > 0 && ch <= height { ch } else { height };

            let slot_idx_opt = {
                let mut wins = lock_unpoison(&WINDOWS);
                wins.iter_mut()
                    .enumerate()
                    .find(|(_, w)| w.in_use && w.token == token)
                    .map(|(idx, wslot)| {
                        wslot.frame_count = wslot.frame_count.wrapping_add(1);
                        wslot.last_pixel_rgba = px00;
                        idx
                    })
            };

            if let Some(slot_idx) = slot_idx_opt {
                let mut geom = lock_unpoison(&SURFACE_BLIT_LOCKS[slot_idx]);
                let (win, out_w, out_h) = {
                    let wins = lock_unpoison(&WINDOWS);
                    let wslot = &wins[slot_idx];
                    if wslot.in_use && wslot.token == token && !wslot.native_win.is_null() {
                        ANativeWindow_acquire(wslot.native_win);
                        (wslot.native_win, wslot.output_width, wslot.output_height)
                    } else {
                        (ptr::null_mut(), 0, 0)
                    }
                };
                if !win.is_null() {
                    let upscale_on = UPSCALE_ENABLED.load(Ordering::Relaxed);
                    let cb = if upscale_on {
                        *lock_unpoison(&FRAME_UPSCALER)
                    } else {
                        None
                    };
                    let params = PresentParams {
                        src_map: map,
                        src_w,
                        src_h,
                        src_stride_bytes: stride_bytes as usize,
                        out_w,
                        out_h,
                        frame_flags: 0,
                        damage: None,
                        upscale_enabled: upscale_on,
                    };
                    if !gl_presenter.present(win, &params, cb, &mut geom.packed_scratch) {
                        let _ = blit_rgba_to_native_window(
                            win,
                            map,
                            src_w,
                            src_h,
                            stride_bytes as usize,
                            0,
                            out_w,
                            out_h,
                            &mut upscale_scratch,
                            &mut geom,
                        );
                    }
                    ANativeWindow_release(win);
                } else if gl_presenter.has_surface() {
                    gl_presenter.unbind_surface();
                }
            } else if gl_presenter.has_surface() {
                gl_presenter.unbind_surface();
            }

            trailer_read_unlock(tr);
        }
    }

    gl_presenter.unbind_surface();
    log_info(&format!(
        "CaracalBroker: present.sock disconnected token=0x{token:x}"
    ));
}

fn present_client_thread_fn(cfd: RawFd, session_dir: String) {
    let _guard = PresentFdGuard(cfd);

    let mut hello_buf = [0u8; size_of::<PresentHello>()];
    if let Err(rc) = recv_full(cfd, &mut hello_buf, &RUNNING) {
        log_warn(&format!(
            "CaracalBroker: present.sock failed to read hello rc={rc}"
        ));
        return;
    }
    let Some(hello) = from_bytes_copy::<PresentHello>(&hello_buf) else {
        return;
    };
    if hello.magic != MAGIC_META || hello.version != PROTO_VERSION {
        log_warn(&format!(
            "CaracalBroker: present.sock bad hello magic=0x{:x} ver={}",
            hello.magic, hello.version
        ));
        return;
    }

    let token = hello.window_token;
    let mut dims = None;
    for _ in 0..20 {
        if !RUNNING.load(Ordering::Acquire) {
            break;
        }
        if let Some(d) = lookup_window_dims(token) {
            dims = Some(d);
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let Some((raw_w, raw_h)) = dims else {
        log_warn(&format!(
            "CaracalBroker: present.sock unknown window_token=0x{token:x}"
        ));
        return;
    };

    let width = if raw_w == 0 || raw_w > MAX_DIM {
        DEFAULT_W
    } else {
        raw_w
    };
    let height = if raw_h == 0 || raw_h > MAX_DIM {
        DEFAULT_H
    } else {
        raw_h
    };

    if (hello.flags & PRESENT_HELLO_SWAPCHAIN) != 0 {
        present_swapchain_loop(cfd, token, width, height, &session_dir);
    } else {
        present_memfd_loop(cfd, token, width, height, &session_dir);
    }
}

fn present_listen_thread_fn(listen_fd: RawFd, session_dir: String) {
    log_info("CaracalBroker: present.sock thread started");

    while RUNNING.load(Ordering::Acquire) {
        let cfd = match accept_peer(listen_fd, &RUNNING) {
            Ok(fd) => fd,
            Err(err) => {
                if !RUNNING.load(Ordering::Acquire) {
                    break;
                }
                log_warn(&format!("CaracalBroker: present accept error: {err}"));
                thread::sleep(Duration::from_millis(50));
                continue;
            }
        };

        if !register_present_fd(cfd) {
            log_warn(&format!(
                "CaracalBroker: present.sock max clients reached ({MAX_PRESENT_CLIENTS}), dropping fd={cfd}"
            ));
            unsafe {
                libc::close(cfd);
            }
            continue;
        }

        let dir_clone = session_dir.clone();
        if let Err(e) = thread::Builder::new()
            .name("caracal-present-client".into())
            .spawn(move || present_client_thread_fn(cfd, dir_clone))
        {
            log_error(&format!("CaracalBroker: present.sock spawn failed: {e}"));
            unregister_present_fd(cfd);
            unsafe {
                libc::close(cfd);
            }
        }
    }

    log_info("CaracalBroker: present.sock thread exiting");
}

pub fn broker_start(session_dir: &str, cbs: BrokerCallbacks) -> i32 {
    if session_dir.is_empty() {
        return -libc::EINVAL;
    }

    let mut state = lock_unpoison(&STATE);
    if RUNNING.load(Ordering::Acquire) {
        return -libc::EALREADY;
    }

    if let Err(rc) = mkdir_p(session_dir, 0o700) {
        log_error(&format!(
            "CaracalBroker: mkdir_p({session_dir}) failed: {rc}"
        ));
        return rc;
    }

    state.session_dir = session_dir.to_owned();
    state.cbs = cbs;
    unsafe {
        *CBS.0.get() = cbs;
    }

    {
        let mut clients = lock_unpoison(&PRESENT_CLIENTS);
        *clients = PresentClients::new();
    }

    let ctrl_fd = match listen_unix(session_dir, "ctrl.sock") {
        Ok(fd) => fd,
        Err(rc) => return rc,
    };
    let input_fd = match listen_unix(session_dir, "input.sock") {
        Ok(fd) => fd,
        Err(rc) => {
            unsafe {
                libc::close(ctrl_fd);
            }
            return rc;
        }
    };
    let present_fd = match listen_unix(session_dir, "present.sock") {
        Ok(fd) => fd,
        Err(rc) => {
            unsafe {
                libc::close(ctrl_fd);
                libc::close(input_fd);
            }
            return rc;
        }
    };

    state.ctrl_listen_fd = ctrl_fd;
    state.input_listen_fd = input_fd;
    state.present_listen_fd = present_fd;
    RUNNING.store(true, Ordering::Release);

    let ctrl_join = thread::Builder::new()
        .name("caracal-ctrl".into())
        .spawn(move || ctrl_thread_fn(ctrl_fd, cbs));
    let input_join = thread::Builder::new()
        .name("caracal-input".into())
        .spawn(move || input_thread_fn(input_fd));
    let dir_clone = session_dir.to_owned();
    let present_join = thread::Builder::new()
        .name("caracal-present".into())
        .spawn(move || present_listen_thread_fn(present_fd, dir_clone));

    match (ctrl_join, input_join, present_join) {
        (Ok(cj), Ok(ij), Ok(pj)) => {
            state.ctrl_thread = Some(cj);
            state.input_thread = Some(ij);
            state.present_thread = Some(pj);
            log_info(&format!("CaracalBroker: broker started on {session_dir}"));
            0
        }
        (cj, ij, pj) => {
            RUNNING.store(false, Ordering::Release);
            unsafe {
                libc::shutdown(ctrl_fd, libc::SHUT_RDWR);
                libc::shutdown(input_fd, libc::SHUT_RDWR);
                libc::shutdown(present_fd, libc::SHUT_RDWR);
            }
            if let Ok(j) = cj {
                let _ = j.join();
            }
            if let Ok(j) = ij {
                let _ = j.join();
            }
            if let Ok(j) = pj {
                let _ = j.join();
            }
            unsafe {
                libc::close(ctrl_fd);
                libc::close(input_fd);
                libc::close(present_fd);
            }
            state.ctrl_listen_fd = -1;
            state.input_listen_fd = -1;
            state.present_listen_fd = -1;
            -libc::EAGAIN
        }
    }
}

pub fn broker_stop() {
    let (ctrl_fd, input_fd, present_fd, cj, ij, pj) = {
        let mut state = lock_unpoison(&STATE);
        if !RUNNING.load(Ordering::Acquire) {
            return;
        }
        RUNNING.store(false, Ordering::Release);

        let c = state.ctrl_listen_fd;
        let i = state.input_listen_fd;
        let p = state.present_listen_fd;
        if c >= 0 {
            unsafe {
                libc::shutdown(c, libc::SHUT_RDWR);
            }
        }
        if i >= 0 {
            unsafe {
                libc::shutdown(i, libc::SHUT_RDWR);
            }
        }
        if p >= 0 {
            unsafe {
                libc::shutdown(p, libc::SHUT_RDWR);
            }
        }

        {
            let g = lock_unpoison(&CTRL_SEND_FD);
            if *g >= 0 {
                unsafe {
                    libc::shutdown(*g, libc::SHUT_RDWR);
                }
            }
        }
        {
            let g = lock_unpoison(&INPUT_SEND_FD);
            if *g >= 0 {
                unsafe {
                    libc::shutdown(*g, libc::SHUT_RDWR);
                }
            }
        }
        {
            let clients = lock_unpoison(&PRESENT_CLIENTS);
            for &fd in &clients.fds {
                if fd >= 0 {
                    unsafe {
                        libc::shutdown(fd, libc::SHUT_RDWR);
                    }
                }
            }
        }

        let cj = state.ctrl_thread.take();
        let ij = state.input_thread.take();
        let pj = state.present_thread.take();
        state.ctrl_listen_fd = -1;
        state.input_listen_fd = -1;
        state.present_listen_fd = -1;
        state.cbs = BrokerCallbacks::empty();
        unsafe {
            *CBS.0.get() = BrokerCallbacks::empty();
        }
        (c, i, p, cj, ij, pj)
    };

    if let Some(j) = cj {
        let _ = j.join();
    }
    if let Some(j) = ij {
        let _ = j.join();
    }
    if let Some(j) = pj {
        let _ = j.join();
    }

    // Wait up to 1 s for detached present client threads to release shm and ANativeWindows.
    {
        let clients = lock_unpoison(&PRESENT_CLIENTS);
        let _ = PRESENT_COND
            .wait_timeout_while(clients, Duration::from_secs(1), |c| c.active_count > 0);
    }

    if ctrl_fd >= 0 {
        unsafe {
            libc::close(ctrl_fd);
        }
    }
    if input_fd >= 0 {
        unsafe {
            libc::close(input_fd);
        }
    }
    if present_fd >= 0 {
        unsafe {
            libc::close(present_fd);
        }
    }

    clear_all_windows(false);
    log_info("CaracalBroker: broker stopped");
}

pub fn broker_send_resize(token: u64, width: u32, height: u32, scale_fixed16: u32) -> i32 {
    let hdr = MsgHdr {
        magic: MAGIC_CTRL,
        version: PROTO_VERSION,
        msg_type: CTRL_WINDOW_RESIZE,
        payload_len: size_of::<CtrlWindowResize>() as u32,
        flags: 0,
    };
    let wr = CtrlWindowResize {
        window_token: token,
        width,
        height,
        scale_fixed16,
        reserved: 0,
    };

    let mut packet = [0u8; size_of::<MsgHdr>() + size_of::<CtrlWindowResize>()];
    packet[..size_of::<MsgHdr>()].copy_from_slice(as_bytes(&hdr));
    packet[size_of::<MsgHdr>()..].copy_from_slice(as_bytes(&wr));

    let guard = lock_unpoison(&CTRL_SEND_FD);
    if *guard < 0 {
        return -libc::ENOTCONN;
    }
    match send_full(*guard, &packet) {
        Ok(()) => 0,
        Err(rc) => rc,
    }
}

pub fn encode_activate_packet(token: u64) -> [u8; size_of::<MsgHdr>() + size_of::<CtrlWindowId>()] {
    let hdr = MsgHdr {
        magic: MAGIC_CTRL,
        version: PROTO_VERSION,
        msg_type: CTRL_WINDOW_ACTIVATE,
        payload_len: size_of::<CtrlWindowId>() as u32,
        flags: 0,
    };
    let wid = CtrlWindowId {
        window_token: token,
    };
    let mut packet = [0u8; size_of::<MsgHdr>() + size_of::<CtrlWindowId>()];
    packet[..size_of::<MsgHdr>()].copy_from_slice(as_bytes(&hdr));
    packet[size_of::<MsgHdr>()..].copy_from_slice(as_bytes(&wid));
    packet
}

pub fn broker_send_activate(token: u64) -> i32 {
    let packet = encode_activate_packet(token);
    let guard = lock_unpoison(&CTRL_SEND_FD);
    if *guard < 0 {
        return -libc::ENOTCONN;
    }
    match send_full(*guard, &packet) {
        Ok(()) => 0,
        Err(rc) => rc,
    }
}

pub fn broker_send_input(
    input_type: u16,
    code: u32,
    value_x: i32,
    value_y: i32,
    flags: u32,
    aux0: u32,
    aux1: u32,
) -> i32 {
    let msg = InputMsg {
        magic: MAGIC_INPUT,
        version: PROTO_VERSION,
        input_type,
        time_ms: (monotonic_ns() / 1_000_000) as u32,
        code,
        value_x,
        value_y,
        flags,
        aux0,
        aux1,
    };

    let guard = lock_unpoison(&INPUT_SEND_FD);
    if *guard < 0 {
        return -libc::ENOTCONN;
    }
    match send_full(*guard, as_bytes(&msg)) {
        Ok(()) => 0,
        Err(rc) => rc,
    }
}

/// # Safety
/// If `win` is non-null, it must be a valid `ANativeWindow` pointer.
pub unsafe fn broker_set_window_surface(token: u64, win: *mut ANativeWindow) -> i32 {
    if !win.is_null() {
        ANativeWindow_acquire(win);
    }

    let (slot_idx_opt, old_win) = {
        let mut wins = lock_unpoison(&WINDOWS);
        if let Some((idx, slot)) = wins
            .iter_mut()
            .enumerate()
            .find(|(_, w)| w.in_use && w.token == token)
        {
            let prev = slot.native_win;
            slot.native_win = win;
            (Some(idx), prev)
        } else {
            (None, ptr::null_mut())
        }
    };

    if let Some(slot_idx) = slot_idx_opt {
        if !old_win.is_null() && old_win != win {
            let mut geom = lock_unpoison(&SURFACE_BLIT_LOCKS[slot_idx]);
            *geom = BlitGeomCache::empty();
        }
    }
    if !old_win.is_null() {
        ANativeWindow_release(old_win);
    }
    if slot_idx_opt.is_none() {
        if !win.is_null() {
            ANativeWindow_release(win);
        }
        return -libc::ENOENT;
    }
    0
}

pub fn broker_send_display_metrics(metrics: &CtrlDisplayMetrics) -> i32 {
    let packet = encode_display_metrics(metrics);
    let guard = lock_unpoison(&CTRL_SEND_FD);
    if *guard < 0 {
        return -libc::ENOTCONN;
    }
    match send_full(*guard, &packet) {
        Ok(()) => 0,
        Err(rc) => rc,
    }
}

pub fn broker_send_clipboard(mime: &[u8], data: &[u8]) -> i32 {
    let serial = CLIP_SERIAL.fetch_add(1, Ordering::Relaxed);
    let packet = match encode_clipboard_packet(mime, data, serial) {
        Ok(p) => p,
        Err(rc) => return rc,
    };
    let guard = lock_unpoison(&CTRL_SEND_FD);
    if *guard < 0 {
        return -libc::ENOTCONN;
    }
    match send_full(*guard, &packet) {
        Ok(()) => 0,
        Err(rc) => rc,
    }
}

pub fn broker_send_ime_commit(text: &[u8]) -> i32 {
    let packet = match encode_ime_commit_packet(text) {
        Ok(p) => p,
        Err(rc) => return rc,
    };
    let guard = lock_unpoison(&CTRL_SEND_FD);
    if *guard < 0 {
        return -libc::ENOTCONN;
    }
    match send_full(*guard, &packet) {
        Ok(()) => 0,
        Err(rc) => rc,
    }
}

pub fn broker_send_ime_preedit(text: &[u8], cursor_begin: i32, cursor_end: i32) -> i32 {
    let packet = match encode_ime_preedit_packet(text, cursor_begin, cursor_end) {
        Ok(p) => p,
        Err(rc) => return rc,
    };
    let guard = lock_unpoison(&CTRL_SEND_FD);
    if *guard < 0 {
        return -libc::ENOTCONN;
    }
    match send_full(*guard, &packet) {
        Ok(()) => 0,
        Err(rc) => rc,
    }
}

pub fn broker_send_ime_delete_surrounding(before_bytes: u32, after_bytes: u32) -> i32 {
    let packet = encode_ime_delete_surrounding_packet(before_bytes, after_bytes);
    let guard = lock_unpoison(&CTRL_SEND_FD);
    if *guard < 0 {
        return -libc::ENOTCONN;
    }
    match send_full(*guard, &packet) {
        Ok(()) => 0,
        Err(rc) => rc,
    }
}

pub fn broker_send_dnd_drop(token: u64, x: i32, y: i32, mime: &[u8], data: &[u8]) -> i32 {
    let packet = match encode_dnd_drop_packet(token, x, y, mime, data) {
        Ok(p) => p,
        Err(rc) => return rc,
    };
    let guard = lock_unpoison(&CTRL_SEND_FD);
    if *guard < 0 {
        return -libc::ENOTCONN;
    }
    match send_full(*guard, &packet) {
        Ok(()) => 0,
        Err(rc) => rc,
    }
}

pub fn broker_set_upscale_enabled(enabled: bool) {
    UPSCALE_ENABLED.store(enabled, Ordering::Release);
}

pub fn broker_is_upscale_enabled() -> bool {
    UPSCALE_ENABLED.load(Ordering::Acquire)
}

pub fn broker_set_frame_upscaler(cb: Option<FrameUpscaleFn>) {
    *lock_unpoison(&FRAME_UPSCALER) = cb;
}

pub fn broker_set_window_output_size(token: u64, width: u32, height: u32) {
    let mut wins = lock_unpoison(&WINDOWS);
    if let Some(slot) = wins.iter_mut().find(|w| w.in_use && w.token == token) {
        slot.output_width = width;
        slot.output_height = height;
    }
}

pub fn broker_get_window_content_size(token: u64) -> (u32, u32) {
    let wins = lock_unpoison(&WINDOWS);
    wins.iter()
        .find(|w| w.in_use && w.token == token)
        .map_or((0, 0), |w| (w.width, w.height))
}

pub fn broker_get_present_mode(token: u64) -> i32 {
    let wins = lock_unpoison(&WINDOWS);
    wins.iter()
        .find(|w| w.in_use && w.token == token)
        .map_or(PRESENT_MODE_NONE, |w| w.present_mode)
}

pub fn broker_get_window_stats(token: u64) -> Option<(u64, u32)> {
    let wins = lock_unpoison(&WINDOWS);
    wins.iter()
        .find(|w| w.in_use && w.token == token)
        .map(|w| (w.frame_count, w.last_pixel_rgba))
}

pub fn broker_get_window_count() -> i32 {
    let wins = lock_unpoison(&WINDOWS);
    wins.iter().filter(|w| w.in_use).count() as i32
}

pub fn broker_is_ctrl_connected() -> bool {
    CTRL_CONNECTED.load(Ordering::Acquire)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swapchain_frame_and_release_encoding() {
        let frame = PresentFrame {
            magic: PRESENT_FRAME_MAGIC,
            slot: 2,
            flags: PRESENT_FRAME_HAS_FENCE,
        };
        let fbytes = as_bytes(&frame);
        assert_eq!(fbytes.len(), 4);
        assert_eq!(fbytes[0], PRESENT_FRAME_MAGIC);
        assert_eq!(fbytes[1], 2);
        let decoded_frame = from_bytes_copy::<PresentFrame>(fbytes).unwrap();
        assert_eq!(decoded_frame, frame);

        let release = PresentRelease {
            magic: PRESENT_RELEASE_MAGIC,
            slot: 2,
            flags: PRESENT_REL_UNUSABLE,
        };
        let rbytes = as_bytes(&release);
        assert_eq!(rbytes.len(), 4);
        assert_eq!(rbytes[0], PRESENT_RELEASE_MAGIC);
        assert_eq!(rbytes[1], 2);
        let decoded_rel = from_bytes_copy::<PresentRelease>(rbytes).unwrap();
        assert_eq!(decoded_rel, release);
    }

    #[test]
    fn clipboard_header_bounds_validation() {
        let ok = CtrlClipboardHdr {
            mime_len: CTRL_MAX_MIME_BYTES as u32,
            data_len: CTRL_MAX_CLIP_BYTES,
            serial: 1,
            flags: 0,
        };
        let max_clip_payload =
            size_of::<CtrlClipboardHdr>() as u32 + CTRL_MAX_MIME_BYTES as u32 + CTRL_MAX_CLIP_BYTES;
        assert_eq!(validate_clipboard_hdr(&ok, max_clip_payload), Ok(()));

        let bad_mime = CtrlClipboardHdr {
            mime_len: CTRL_MAX_MIME_BYTES as u32 + 1,
            data_len: 0,
            serial: 2,
            flags: 0,
        };
        assert_eq!(
            validate_clipboard_hdr(
                &bad_mime,
                size_of::<CtrlClipboardHdr>() as u32 + bad_mime.mime_len
            ),
            Err(-libc::EMSGSIZE)
        );

        let bad_data = CtrlClipboardHdr {
            mime_len: 10,
            data_len: CTRL_MAX_CLIP_BYTES + 1,
            serial: 3,
            flags: 0,
        };
        assert_eq!(
            validate_clipboard_hdr(
                &bad_data,
                size_of::<CtrlClipboardHdr>() as u32 + 10 + bad_data.data_len
            ),
            Err(-libc::EMSGSIZE)
        );

        let mismatch = CtrlClipboardHdr {
            mime_len: 10,
            data_len: 20,
            serial: 4,
            flags: 0,
        };
        assert_eq!(
            validate_clipboard_hdr(&mismatch, size_of::<CtrlClipboardHdr>() as u32 + 29),
            Err(-libc::EINVAL)
        );
    }

    #[test]
    fn ctrl_packet_encoders_and_limits() {
        let dm = CtrlDisplayMetrics {
            width: 2880,
            height: 1800,
            dpi: 240,
            scale_fixed16: 65536,
            refresh_mhz: 60_000,
            display_id: 1,
        };
        let dm_pkt = encode_display_metrics(&dm);
        let dm_hdr = from_bytes_copy::<MsgHdr>(&dm_pkt[..size_of::<MsgHdr>()]).unwrap();
        assert_eq!(dm_hdr.magic, MAGIC_CTRL);
        assert_eq!(dm_hdr.version, PROTO_VERSION);
        assert_eq!(dm_hdr.msg_type, CTRL_DISPLAY_METRICS);
        assert_eq!(dm_hdr.payload_len, 24);
        let dm_body =
            from_bytes_copy::<CtrlDisplayMetrics>(&dm_pkt[size_of::<MsgHdr>()..]).unwrap();
        assert_eq!(dm_body, dm);

        let mime = b"text/plain";
        let data = b"hello world";
        let cb_pkt = encode_clipboard_packet(mime, data, 42).unwrap();
        let cb_hdr = from_bytes_copy::<MsgHdr>(&cb_pkt[..size_of::<MsgHdr>()]).unwrap();
        assert_eq!(cb_hdr.msg_type, CTRL_CLIPBOARD_SET);
        let cb_meta = from_bytes_copy::<CtrlClipboardHdr>(&cb_pkt[size_of::<MsgHdr>()..]).unwrap();
        assert_eq!(cb_meta.mime_len, mime.len() as u32);
        assert_eq!(cb_meta.data_len, data.len() as u32);
        assert_eq!(cb_meta.serial, 42);
        assert_eq!(validate_clipboard_hdr(&cb_meta, cb_hdr.payload_len), Ok(()));
        assert_eq!(
            encode_clipboard_packet(&vec![b'a'; CTRL_MAX_MIME_BYTES + 1], b"", 1),
            Err(-libc::EMSGSIZE)
        );
        assert_eq!(
            encode_clipboard_packet(
                b"text/plain",
                &vec![0u8; CTRL_MAX_CLIP_BYTES as usize + 1],
                1
            ),
            Err(-libc::EMSGSIZE)
        );

        let text = b"konnichiwa";
        let ime_pkt = encode_ime_commit_packet(text).unwrap();
        let ime_hdr = from_bytes_copy::<MsgHdr>(&ime_pkt[..size_of::<MsgHdr>()]).unwrap();
        assert_eq!(ime_hdr.msg_type, CTRL_IME_COMMIT);
        let ime_meta =
            from_bytes_copy::<CtrlImeCommitHdr>(&ime_pkt[size_of::<MsgHdr>()..]).unwrap();
        assert_eq!(ime_meta.text_len, text.len() as u32);
        assert_eq!(ime_meta.cursor_pos, text.len() as i32);
        assert_eq!(
            encode_ime_commit_packet(&vec![b'x'; CTRL_MAX_CLIP_BYTES as usize + 1]),
            Err(-libc::EMSGSIZE)
        );
    }

    #[test]
    fn recv_frame_with_fence_over_socketpair() {
        let mut sv = [-1 as RawFd; 2];
        assert_eq!(
            unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM, 0, sv.as_mut_ptr()) },
            0
        );
        let mut pipe_fds = [-1 as RawFd; 2];
        assert_eq!(unsafe { libc::pipe(pipe_fds.as_mut_ptr()) }, 0);

        let frame = PresentFrame {
            magic: PRESENT_FRAME_MAGIC,
            slot: 1,
            flags: PRESENT_FRAME_HAS_FENCE,
        };
        assert_eq!(
            send_with_fds(sv[0], as_bytes(&frame), &[pipe_fds[0]]).unwrap(),
            4
        );

        let running = AtomicBool::new(true);
        let (got, fence_fd) = recv_frame_with_fence(sv[1], &running).unwrap();
        assert_eq!(got, frame);
        assert!(fence_fd.is_some());

        unsafe {
            if let Some(ffd) = fence_fd {
                libc::close(ffd);
            }
            libc::close(pipe_fds[0]);
            libc::close(pipe_fds[1]);
            libc::close(sv[0]);
            libc::close(sv[1]);
        }
    }

    #[test]
    fn clipboard_overflow_and_ime_empty_roundtrip() {
        let overflow = CtrlClipboardHdr {
            mime_len: u32::MAX,
            data_len: 10,
            serial: 1,
            flags: 0,
        };
        assert_eq!(validate_clipboard_hdr(&overflow, 10), Err(-libc::EMSGSIZE));

        let empty_ime = encode_ime_commit_packet(b"").unwrap();
        let hdr = from_bytes_copy::<MsgHdr>(&empty_ime[..size_of::<MsgHdr>()]).unwrap();
        assert_eq!(hdr.magic, MAGIC_CTRL);
        assert_eq!(hdr.version, PROTO_VERSION);
        assert_eq!(hdr.msg_type, CTRL_IME_COMMIT);
        assert_eq!(hdr.payload_len as usize, size_of::<CtrlImeCommitHdr>());
        let body = from_bytes_copy::<CtrlImeCommitHdr>(&empty_ime[size_of::<MsgHdr>()..]).unwrap();
        assert_eq!(body.text_len, 0);
        assert_eq!(body.cursor_pos, 0);

        let pre = encode_ime_preedit_packet("中文".as_bytes(), 3, 99).unwrap();
        let pre_hdr = from_bytes_copy::<MsgHdr>(&pre[..size_of::<MsgHdr>()]).unwrap();
        assert_eq!(pre_hdr.msg_type, CTRL_IME_PREEDIT);
        let pre_body = from_bytes_copy::<CtrlImeCommitHdr>(&pre[size_of::<MsgHdr>()..]).unwrap();
        assert_eq!(pre_body.text_len, 6);
        assert_eq!(pre_body.cursor_pos, 3);
        assert_eq!(pre_body.reserved, 6);
        assert_eq!(pre_body.flags, IME_PREEDIT_HAS_CURSOR);

        let del = encode_ime_delete_surrounding_packet(4, 2);
        let del_hdr = from_bytes_copy::<MsgHdr>(&del[..size_of::<MsgHdr>()]).unwrap();
        assert_eq!(del_hdr.msg_type, CTRL_IME_DELETE_SURROUNDING);
        let del_body =
            from_bytes_copy::<CtrlImeDeleteSurrounding>(&del[size_of::<MsgHdr>()..]).unwrap();
        assert_eq!(del_body.before_length, 4);
        assert_eq!(del_body.after_length, 2);

        let exact_cb = encode_clipboard_packet(
            &vec![b'm'; CTRL_MAX_MIME_BYTES],
            &vec![b'd'; CTRL_MAX_CLIP_BYTES as usize],
            u32::MAX,
        )
        .unwrap();
        let cb_hdr = from_bytes_copy::<MsgHdr>(&exact_cb[..size_of::<MsgHdr>()]).unwrap();
        let cb_meta =
            from_bytes_copy::<CtrlClipboardHdr>(&exact_cb[size_of::<MsgHdr>()..]).unwrap();
        assert_eq!(validate_clipboard_hdr(&cb_meta, cb_hdr.payload_len), Ok(()));
    }

    #[test]
    fn activate_packet_encoding() {
        let token = 0x0102_0304_0506_0708u64;
        let pkt = encode_activate_packet(token);
        assert_eq!(pkt.len(), size_of::<MsgHdr>() + size_of::<CtrlWindowId>());
        let hdr = from_bytes_copy::<MsgHdr>(&pkt[..size_of::<MsgHdr>()]).unwrap();
        assert_eq!(hdr.magic, MAGIC_CTRL);
        assert_eq!(hdr.version, PROTO_VERSION);
        assert_eq!(hdr.msg_type, CTRL_WINDOW_ACTIVATE);
        assert_eq!(hdr.payload_len as usize, size_of::<CtrlWindowId>());
        let wid = from_bytes_copy::<CtrlWindowId>(&pkt[size_of::<MsgHdr>()..]).unwrap();
        assert_eq!(wid.window_token, token);
    }

    #[test]
    fn frame_upscaler_hook_register_and_clear() {
        unsafe extern "C" fn dummy(
            _src: *const u8,
            _sw: u32,
            _sh: u32,
            _ss: usize,
            _dst: *mut u8,
            _dw: u32,
            _dh: u32,
            _ds: usize,
        ) -> bool {
            true
        }
        broker_set_frame_upscaler(Some(dummy));
        assert!(lock_unpoison(&FRAME_UPSCALER).is_some());
        broker_set_frame_upscaler(None);
        assert!(lock_unpoison(&FRAME_UPSCALER).is_none());
    }

    #[test]
    fn surface_detach_waits_for_inflight_blit_and_resets_geom() {
        use std::sync::Arc;

        let token = 0xfeed_b10cu64;
        register_window_slot(token, 320, 240, b"sync-test");
        let slot_idx = {
            let wins = lock_unpoison(&WINDOWS);
            wins.iter()
                .position(|w| w.in_use && w.token == token)
                .expect("registered slot exists")
        };

        let dummy_win = std::ptr::dangling_mut::<ANativeWindow>();
        assert_eq!(unsafe { broker_set_window_surface(token, dummy_win) }, 0);

        let detached = Arc::new(AtomicBool::new(false));
        let detached_bg = Arc::clone(&detached);
        let mut geom = lock_unpoison(&SURFACE_BLIT_LOCKS[slot_idx]);
        geom.win_addr = dummy_win as usize;
        geom.width = 320;
        geom.height = 240;

        let handle = thread::spawn(move || {
            let rc = unsafe { broker_set_window_surface(token, ptr::null_mut()) };
            detached_bg.store(true, Ordering::Release);
            rc
        });

        thread::sleep(Duration::from_millis(25));
        assert!(!detached.load(Ordering::Acquire));

        drop(geom);
        assert_eq!(handle.join().expect("detach thread joined"), 0);
        assert!(detached.load(Ordering::Acquire));

        let geom_after = lock_unpoison(&SURFACE_BLIT_LOCKS[slot_idx]);
        assert_eq!(geom_after.win_addr, 0);
        assert_eq!(geom_after.width, 0);
        assert_eq!(geom_after.height, 0);
        drop(geom_after);

        destroy_window_slot(token, false);
    }

    #[test]
    fn dnd_out_header_bounds_validation() {
        let ok = CtrlDndDropHdr {
            window_token: 42,
            x: 0,
            y: 0,
            mime_len: CTRL_MAX_MIME_BYTES as u32,
            data_len: CTRL_MAX_CLIP_BYTES,
        };
        assert_eq!(validate_dnd_out_hdr(&ok, CTRL_MAX_FRAME_PAYLOAD), Ok(()));

        let zero_tok = CtrlDndDropHdr {
            window_token: 0,
            mime_len: 4,
            data_len: 4,
            ..ok
        };
        assert_eq!(
            validate_dnd_out_hdr(&zero_tok, size_of::<CtrlDndDropHdr>() as u32 + 8),
            Err(-libc::EINVAL)
        );

        let bad_mime = CtrlDndDropHdr {
            mime_len: CTRL_MAX_MIME_BYTES as u32 + 1,
            data_len: 0,
            ..ok
        };
        assert_eq!(
            validate_dnd_out_hdr(
                &bad_mime,
                size_of::<CtrlDndDropHdr>() as u32 + bad_mime.mime_len
            ),
            Err(-libc::EMSGSIZE)
        );

        let bad_data = CtrlDndDropHdr {
            mime_len: 4,
            data_len: CTRL_MAX_CLIP_BYTES + 1,
            ..ok
        };
        assert_eq!(
            validate_dnd_out_hdr(
                &bad_data,
                size_of::<CtrlDndDropHdr>() as u32 + 4 + bad_data.data_len
            ),
            Err(-libc::EMSGSIZE)
        );

        let overflow = CtrlDndDropHdr {
            mime_len: u32::MAX,
            data_len: 10,
            ..ok
        };
        assert_eq!(validate_dnd_out_hdr(&overflow, 10), Err(-libc::EMSGSIZE));

        let mismatch = CtrlDndDropHdr {
            mime_len: 10,
            data_len: 20,
            ..ok
        };
        assert_eq!(
            validate_dnd_out_hdr(&mismatch, size_of::<CtrlDndDropHdr>() as u32 + 29),
            Err(-libc::EINVAL)
        );
    }
}
