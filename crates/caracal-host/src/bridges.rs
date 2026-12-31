use std::ffi::CString;
use std::mem::{size_of, zeroed};
use std::os::unix::io::RawFd;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::Mutex;
use std::thread::{self, JoinHandle};

use caracal_proto::{
    as_bytes, decode_elevate_payload, from_bytes_copy, recv_with_fds, validate_camera_req,
    BindMountReq, CameraReq, ElevateReqHdr, ElevateResp, PortalHdr, UsbReq, UsbResp,
    BIND_FLAG_READONLY, BIND_OP_ADD, BIND_OP_REMOVE, CAMERA_FMT_I420, CAMERA_FMT_NV12,
    CAMERA_FMT_YUYV, CAMERA_MAX_HEIGHT, CAMERA_MAX_WIDTH, CTRL_MAX_CLIP_BYTES, ELEVATE_MAX_PAYLOAD,
    ELEVATE_STATUS_DISABLED, ELEVATE_STATUS_INVALID, ELEVATE_STATUS_OK, ELEVATE_STATUS_SPAWN_ERR,
    MAGIC_BIND, MAGIC_ELEVATE, MAGIC_PORTAL, MAGIC_USB, PORTAL_OP_MAX, PORTAL_OP_NOTIFY,
    PROTO_VERSION, USB_BLK_MAX_IO_BYTES, USB_OP_BULK_IO, USB_OP_CLOSE, USB_OP_CONTROL, USB_OP_LIST,
    USB_OP_OPEN,
};

use crate::broker::{accept_peer, listen_unix};
use crate::{log_error, log_info, log_warn};

pub const CAMERA_SOCK_NAME: &str = "camera.sock";
pub const USB_SOCK_NAME: &str = "usb.sock";
pub const PORTAL_SOCK_NAME: &str = "portal.sock";
pub const ELEVATE_SOCK_NAME: &str = "elevate.sock";

pub const MAX_CAMERA_FRAME_BYTES: usize =
    (CAMERA_MAX_WIDTH as usize) * (CAMERA_MAX_HEIGHT as usize) * 2;
const MAX_BIND_PATH_BYTES: usize = 4096;
const CAMERA_FRAME_INTERVAL_MS: libc::c_int = 33;
const CAMERA_REQ_RECV_TIMEOUT_MS: i64 = 2000;
const CAMERA_SEND_TIMEOUT_MS: i64 = 500;
const RPC_IDLE_RECV_TIMEOUT_MS: i64 = 500;
const RPC_SEND_TIMEOUT_MS: i64 = 2000;
const BIND_IO_TIMEOUT_MS: i64 = 2000;

const STATUS_OK: u16 = 0;
const STATUS_ERR: u16 = 1;
const STATUS_UNSUPPORTED: u16 = 1;

const PORTAL_FLAG_OK: u32 = 0;
const PORTAL_FLAG_ERR: u32 = 1;

// SMPTE-inspired 8-bar YUV values (Y, U, V) in limited studio range.
const COLOR_BARS_YUV: [(u8, u8, u8); 8] = [
    (235, 128, 128), // white
    (210, 16, 146),  // yellow
    (170, 166, 16),  // cyan
    (145, 54, 34),   // green
    (106, 202, 222), // magenta
    (81, 90, 240),   // red
    (41, 240, 110),  // blue
    (16, 128, 128),  // black
];

pub enum ElevateAuthResult {
    Allow {
        argv: Vec<CString>,
        env: Vec<CString>,
    },
    Denied {
        status: u16,
        message: String,
    },
}

pub type OnCameraOpenFn = fn(u32, u32, u32, *mut libc::c_void);
pub type OnCameraCloseFn = fn(*mut libc::c_void);
pub type OnUsbListDevicesFn = fn(*mut libc::c_void) -> Vec<u8>;
pub type OnUsbRequestFn =
    fn(u16, u32, u32, *const u8, usize, *mut libc::c_void) -> Option<(u16, Vec<u8>)>;
pub type OnPortalRequestFn = fn(u16, *const u8, usize, *mut libc::c_void) -> Option<Vec<u8>>;
pub type OnElevateAuthorizeFn =
    fn(u16, &str, &[String], &[String], *mut libc::c_void) -> ElevateAuthResult;

#[derive(Copy, Clone)]
pub struct BridgeCallbacks {
    pub on_camera_open: Option<OnCameraOpenFn>,
    pub on_camera_close: Option<OnCameraCloseFn>,
    pub on_usb_list_devices: Option<OnUsbListDevicesFn>,
    pub on_usb_request: Option<OnUsbRequestFn>,
    pub on_portal_request: Option<OnPortalRequestFn>,
    pub on_elevate_authorize: Option<OnElevateAuthorizeFn>,
    pub user_data: *mut libc::c_void,
}

unsafe impl Send for BridgeCallbacks {}
unsafe impl Sync for BridgeCallbacks {}

struct BridgeState {
    caps_dir: String,
    cam_listen_fd: RawFd,
    usb_listen_fd: RawFd,
    portal_listen_fd: RawFd,
    elevate_listen_fd: RawFd,
    accept_threads: Vec<JoinHandle<()>>,
}

impl BridgeState {
    const fn empty() -> Self {
        Self {
            caps_dir: String::new(),
            cam_listen_fd: -1,
            usb_listen_fd: -1,
            portal_listen_fd: -1,
            elevate_listen_fd: -1,
            accept_threads: Vec::new(),
        }
    }
}

struct OwnedFd(RawFd);

impl Drop for OwnedFd {
    fn drop(&mut self) {
        if self.0 >= 0 {
            unsafe {
                libc::close(self.0);
            }
            self.0 = -1;
        }
    }
}

static RUNNING: AtomicBool = AtomicBool::new(false);
static CAMERA_SESSION_COUNT: AtomicI32 = AtomicI32::new(0);
static ACTIVE_CAMERA_CLIENTS: AtomicI32 = AtomicI32::new(0);
static STATE: Mutex<BridgeState> = Mutex::new(BridgeState::empty());
static CLIENT_THREADS: Mutex<Vec<JoinHandle<()>>> = Mutex::new(Vec::new());
static LATEST_CAMERA_FRAME: Mutex<Vec<u8>> = Mutex::new(Vec::new());

fn lock_unpoison<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[inline]
fn last_errno() -> i32 {
    std::io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EIO)
}

fn mkdir_p_mode(path: &str, mode: libc::mode_t) -> Result<(), i32> {
    if path.is_empty() {
        return Err(-libc::EINVAL);
    }
    let trimmed = if path.len() > 1 {
        path.trim_end_matches('/')
    } else {
        path
    };
    let bytes = trimmed.as_bytes();
    let mut buf = Vec::with_capacity(bytes.len() + 1);
    for (i, &b) in bytes.iter().enumerate() {
        if b == 0 {
            return Err(-libc::EINVAL);
        }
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
        if libc::chmod(buf.as_ptr().cast(), mode) != 0 {
            return Err(-last_errno());
        }
    }
    Ok(())
}

fn set_sock_timeout_ms(fd: RawFd, optname: libc::c_int, timeout_ms: i64) {
    let tv = libc::timeval {
        tv_sec: (timeout_ms / 1000) as _,
        tv_usec: ((timeout_ms % 1000) * 1000) as _,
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

fn register_client_thread(handle: JoinHandle<()>) {
    let mut threads = lock_unpoison(&CLIENT_THREADS);
    // Reap finished client threads to keep the handle list bounded.
    let mut i = 0;
    while i < threads.len() {
        if threads[i].is_finished() {
            let done = threads.swap_remove(i);
            let _ = done.join();
        } else {
            i += 1;
        }
    }
    threads.push(handle);
}

fn send_full(fd: RawFd, mut data: &[u8], check_running: Option<&AtomicBool>) -> Result<(), i32> {
    while !data.is_empty() {
        if let Some(flag) = check_running {
            if !flag.load(Ordering::Acquire) {
                return Err(-libc::ESHUTDOWN);
            }
        }
        let n = unsafe { libc::send(fd, data.as_ptr().cast(), data.len(), libc::MSG_NOSIGNAL) };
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
        data = &data[n as usize..];
    }
    Ok(())
}

/// Reads exactly `buf.len()` bytes.
/// If `allow_idle_timeout` is true, returns `Ok(false)` if `running` became false while waiting
/// for the first byte; otherwise returns `Ok(true)` once all bytes are read.
fn recv_full(
    fd: RawFd,
    buf: &mut [u8],
    running: Option<&AtomicBool>,
    allow_idle_timeout: bool,
) -> Result<bool, i32> {
    let mut got = 0usize;
    while got < buf.len() {
        if let Some(flag) = running {
            if !flag.load(Ordering::Acquire) {
                return Ok(false);
            }
        }
        let n = unsafe { libc::recv(fd, buf[got..].as_mut_ptr().cast(), buf.len() - got, 0) };
        if n < 0 {
            let err = last_errno();
            if err == libc::EINTR {
                continue;
            }
            if (err == libc::EAGAIN || err == libc::EWOULDBLOCK) && allow_idle_timeout && got == 0 {
                continue;
            }
            return Err(-err);
        }
        if n == 0 {
            return if got == 0 && allow_idle_timeout {
                Ok(false)
            } else {
                Err(-libc::ECONNRESET)
            };
        }
        got += n as usize;
    }
    Ok(true)
}

fn drain_bytes(fd: RawFd, mut remaining: usize, running: &AtomicBool) -> Result<(), i32> {
    let mut scratch = [0u8; 4096];
    while remaining > 0 {
        let chunk = remaining.min(scratch.len());
        if !recv_full(fd, &mut scratch[..chunk], Some(running), false)? {
            return Err(-libc::ESHUTDOWN);
        }
        remaining -= chunk;
    }
    Ok(())
}

fn camera_frame_len(width: u32, height: u32, format: u32) -> Option<usize> {
    let pixels = (width as usize).checked_mul(height as usize)?;
    match format {
        CAMERA_FMT_YUYV => pixels.checked_mul(2),
        CAMERA_FMT_NV12 | CAMERA_FMT_I420 => pixels.checked_mul(3).map(|n| n / 2),
        _ => None,
    }
}

fn fill_yuyv_color_bars(buf: &mut [u8], width: usize, height: usize, frame_idx: u32) {
    let bar_w = (width / COLOR_BARS_YUV.len()).max(1);
    let shift = ((frame_idx as usize) * 4) % width;
    let row_bytes = width * 2;
    for y in 0..height {
        let row = &mut buf[y * row_bytes..(y + 1) * row_bytes];
        let mut x = 0usize;
        while x + 1 < width {
            let sx = (x + shift) % width;
            let bar = (sx / bar_w).min(COLOR_BARS_YUV.len() - 1);
            let (mut luma, u, v) = COLOR_BARS_YUV[bar];
            // Moving scan stripe makes animated frames visually distinct across ticks.
            let pulse_row = ((frame_idx as usize) * 2) % height;
            if y >= pulse_row && y < (pulse_row + 6).min(height) {
                luma = luma.saturating_add(20).min(235);
            }
            let off = x * 2;
            row[off] = luma;
            row[off + 1] = u;
            row[off + 2] = luma;
            row[off + 3] = v;
            x += 2;
        }
    }
}

fn fill_nv12_color_bars(buf: &mut [u8], width: usize, height: usize, frame_idx: u32) {
    let bar_w = (width / COLOR_BARS_YUV.len()).max(1);
    let shift = ((frame_idx as usize) * 4) % width;
    let y_size = width * height;
    let (y_plane, uv_plane) = buf.split_at_mut(y_size);
    for y in 0..height {
        let row = &mut y_plane[y * width..(y + 1) * width];
        for (x, px) in row.iter_mut().enumerate() {
            let bar = (((x + shift) % width) / bar_w).min(COLOR_BARS_YUV.len() - 1);
            *px = COLOR_BARS_YUV[bar].0;
        }
    }
    for y in 0..(height / 2) {
        let row = &mut uv_plane[y * width..(y + 1) * width];
        let mut x = 0usize;
        while x + 1 < width {
            let bar = (((x + shift) % width) / bar_w).min(COLOR_BARS_YUV.len() - 1);
            row[x] = COLOR_BARS_YUV[bar].1;
            row[x + 1] = COLOR_BARS_YUV[bar].2;
            x += 2;
        }
    }
}

fn fill_i420_color_bars(buf: &mut [u8], width: usize, height: usize, frame_idx: u32) {
    let bar_w = (width / COLOR_BARS_YUV.len()).max(1);
    let shift = ((frame_idx as usize) * 4) % width;
    let y_size = width * height;
    let uv_size = y_size / 4;
    let (y_plane, rest) = buf.split_at_mut(y_size);
    let (u_plane, v_plane) = rest.split_at_mut(uv_size);
    for y in 0..height {
        let row = &mut y_plane[y * width..(y + 1) * width];
        for (x, px) in row.iter_mut().enumerate() {
            let bar = (((x + shift) % width) / bar_w).min(COLOR_BARS_YUV.len() - 1);
            *px = COLOR_BARS_YUV[bar].0;
        }
    }
    let chroma_w = width / 2;
    for y in 0..(height / 2) {
        for cx in 0..chroma_w {
            let bar = (((cx * 2 + shift) % width) / bar_w).min(COLOR_BARS_YUV.len() - 1);
            let idx = y * chroma_w + cx;
            u_plane[idx] = COLOR_BARS_YUV[bar].1;
            v_plane[idx] = COLOR_BARS_YUV[bar].2;
        }
    }
}

fn fill_synthetic_camera_frame(
    buf: &mut [u8],
    width: u32,
    height: u32,
    format: u32,
    frame_idx: u32,
) {
    let w = width as usize;
    let h = height as usize;
    match format {
        CAMERA_FMT_YUYV => fill_yuyv_color_bars(buf, w, h, frame_idx),
        CAMERA_FMT_NV12 => fill_nv12_color_bars(buf, w, h, frame_idx),
        CAMERA_FMT_I420 => fill_i420_color_bars(buf, w, h, frame_idx),
        _ => buf.fill(0),
    }
}

/// Waits up to `timeout_ms` between camera frames and returns `false` immediately if the peer
/// disconnects or bridge shutdown is requested.
fn wait_camera_interval_or_disconnect(fd: RawFd, timeout_ms: libc::c_int) -> bool {
    let mut pfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    let pr = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
    if !RUNNING.load(Ordering::Acquire) {
        return false;
    }
    if pr < 0 {
        let err = last_errno();
        return err == libc::EINTR;
    }
    if pr == 0 {
        return true;
    }
    if (pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
        return false;
    }
    if (pfd.revents & libc::POLLIN) != 0 {
        let mut probe = 0u8;
        let n = unsafe {
            libc::recv(
                fd,
                (&mut probe as *mut u8).cast(),
                1,
                libc::MSG_PEEK | libc::MSG_DONTWAIT,
            )
        };
        if n == 0 {
            return false;
        }
        if n < 0 {
            let err = last_errno();
            if err != libc::EAGAIN && err != libc::EWOULDBLOCK && err != libc::EINTR {
                return false;
            }
        }
    }
    true
}

struct CameraSessionGuard {
    cbs: BridgeCallbacks,
}

impl Drop for CameraSessionGuard {
    fn drop(&mut self) {
        struct ActiveClientDecrement;
        impl Drop for ActiveClientDecrement {
            fn drop(&mut self) {
                ACTIVE_CAMERA_CLIENTS.fetch_sub(1, Ordering::AcqRel);
            }
        }
        let _dec = ActiveClientDecrement;
        if let Some(cb) = self.cbs.on_camera_close {
            cb(self.cbs.user_data);
        }
    }
}

fn handle_camera_client(fd: RawFd, cbs: BridgeCallbacks) {
    let _fd = OwnedFd(fd);
    set_sock_timeout_ms(fd, libc::SO_RCVTIMEO, CAMERA_REQ_RECV_TIMEOUT_MS);
    set_sock_timeout_ms(fd, libc::SO_SNDTIMEO, CAMERA_SEND_TIMEOUT_MS);

    let mut req_bytes = [0u8; size_of::<CameraReq>()];
    match recv_full(fd, &mut req_bytes, Some(&RUNNING), false) {
        Ok(true) => {}
        _ => return,
    }
    let Some(req) = from_bytes_copy::<CameraReq>(&req_bytes) else {
        return;
    };
    if let Err(rc) = validate_camera_req(&req) {
        log_warn(&format!("CaracalBridges: invalid CameraReq rc={rc}"));
        return;
    }
    let Some(frame_len) = camera_frame_len(req.width, req.height, req.format) else {
        return;
    };

    CAMERA_SESSION_COUNT.fetch_add(1, Ordering::AcqRel);
    ACTIVE_CAMERA_CLIENTS.fetch_add(1, Ordering::AcqRel);
    let _session_guard = CameraSessionGuard { cbs };
    if let Some(cb) = cbs.on_camera_open {
        cb(req.width, req.height, req.format, cbs.user_data);
    }

    let mut frame_buf = vec![0u8; frame_len];
    let mut frame_idx = 0u32;
    while RUNNING.load(Ordering::Acquire) {
        let copied_host_frame = {
            let latest = lock_unpoison(&LATEST_CAMERA_FRAME);
            if latest.len() == frame_len {
                frame_buf.copy_from_slice(&latest);
                true
            } else {
                false
            }
        };
        if !copied_host_frame {
            fill_synthetic_camera_frame(
                &mut frame_buf,
                req.width,
                req.height,
                req.format,
                frame_idx,
            );
        }
        if send_full(fd, &frame_buf, Some(&RUNNING)).is_err() {
            break;
        }
        frame_idx = frame_idx.wrapping_add(1);
        if !wait_camera_interval_or_disconnect(fd, CAMERA_FRAME_INTERVAL_MS) {
            break;
        }
    }
}

fn send_usb_resp(fd: RawFd, status: u16, payload: &[u8]) -> Result<(), i32> {
    let resp = UsbResp {
        magic: MAGIC_USB,
        version: PROTO_VERSION,
        status,
        payload_len: payload.len() as u32,
        reserved: 0,
        value0: 0,
    };
    send_full(fd, as_bytes(&resp), Some(&RUNNING))?;
    if !payload.is_empty() {
        send_full(fd, payload, Some(&RUNNING))?;
    }
    Ok(())
}

fn handle_usb_client(fd: RawFd, cbs: BridgeCallbacks) {
    let _fd = OwnedFd(fd);
    set_sock_timeout_ms(fd, libc::SO_RCVTIMEO, RPC_IDLE_RECV_TIMEOUT_MS);
    set_sock_timeout_ms(fd, libc::SO_SNDTIMEO, RPC_SEND_TIMEOUT_MS);

    let mut req_bytes = [0u8; size_of::<UsbReq>()];
    while RUNNING.load(Ordering::Acquire) {
        match recv_full(fd, &mut req_bytes, Some(&RUNNING), true) {
            Ok(true) => {}
            Ok(false) | Err(_) => break,
        }
        let Some(req) = from_bytes_copy::<UsbReq>(&req_bytes) else {
            break;
        };
        if req.magic != MAGIC_USB
            || req.version != PROTO_VERSION
            || req.payload_len > USB_BLK_MAX_IO_BYTES
        {
            let _ = send_usb_resp(fd, STATUS_ERR, &[]);
            break;
        }
        let mut req_payload = Vec::new();
        if req.payload_len > 0 {
            if matches!(
                req.op,
                USB_OP_OPEN | USB_OP_CLOSE | USB_OP_CONTROL | USB_OP_BULK_IO
            ) {
                req_payload.resize(req.payload_len as usize, 0);
                match recv_full(fd, &mut req_payload, Some(&RUNNING), false) {
                    Ok(true) => {}
                    Ok(false) | Err(_) => break,
                }
            } else if drain_bytes(fd, req.payload_len as usize, &RUNNING).is_err() {
                break;
            }
        }

        let res = match req.op {
            USB_OP_LIST => {
                let json = cbs
                    .on_usb_list_devices
                    .map(|cb| cb(cbs.user_data))
                    .unwrap_or_else(|| b"[]".to_vec());
                if json.len() > USB_BLK_MAX_IO_BYTES as usize {
                    send_usb_resp(fd, STATUS_ERR, &[])
                } else {
                    send_usb_resp(fd, STATUS_OK, &json)
                }
            }
            USB_OP_CLOSE => {
                let resp = cbs.on_usb_request.and_then(|cb| {
                    cb(
                        req.op,
                        req.dev_id,
                        req.arg0 as u32,
                        req_payload.as_ptr(),
                        req_payload.len(),
                        cbs.user_data,
                    )
                });
                match resp {
                    Some((status, body)) if body.len() <= USB_BLK_MAX_IO_BYTES as usize => {
                        send_usb_resp(fd, status, &body)
                    }
                    None => send_usb_resp(fd, STATUS_OK, &[]),
                    _ => send_usb_resp(fd, STATUS_ERR, &[]),
                }
            }
            USB_OP_OPEN | USB_OP_CONTROL | USB_OP_BULK_IO => {
                let resp = cbs.on_usb_request.and_then(|cb| {
                    cb(
                        req.op,
                        req.dev_id,
                        req.arg0 as u32,
                        req_payload.as_ptr(),
                        req_payload.len(),
                        cbs.user_data,
                    )
                });
                match resp {
                    Some((status, body)) if body.len() <= USB_BLK_MAX_IO_BYTES as usize => {
                        send_usb_resp(fd, status, &body)
                    }
                    Some(_) => send_usb_resp(fd, STATUS_ERR, &[]),
                    None => send_usb_resp(fd, STATUS_UNSUPPORTED, &[]),
                }
            }
            _ => send_usb_resp(fd, STATUS_UNSUPPORTED, &[]),
        };
        if res.is_err() {
            break;
        }
    }
}

fn send_portal_resp(fd: RawFd, op: u16, flags: u32, payload: &[u8]) -> Result<(), i32> {
    let hdr = PortalHdr {
        magic: MAGIC_PORTAL,
        version: PROTO_VERSION,
        op,
        payload_len: payload.len() as u32,
        flags,
    };
    send_full(fd, as_bytes(&hdr), Some(&RUNNING))?;
    if !payload.is_empty() {
        send_full(fd, payload, Some(&RUNNING))?;
    }
    Ok(())
}

fn handle_portal_client(fd: RawFd, cbs: BridgeCallbacks) {
    let _fd = OwnedFd(fd);
    set_sock_timeout_ms(fd, libc::SO_RCVTIMEO, RPC_IDLE_RECV_TIMEOUT_MS);
    set_sock_timeout_ms(fd, libc::SO_SNDTIMEO, RPC_SEND_TIMEOUT_MS);

    let mut hdr_bytes = [0u8; size_of::<PortalHdr>()];
    while RUNNING.load(Ordering::Acquire) {
        match recv_full(fd, &mut hdr_bytes, Some(&RUNNING), true) {
            Ok(true) => {}
            Ok(false) | Err(_) => break,
        }
        let Some(hdr) = from_bytes_copy::<PortalHdr>(&hdr_bytes) else {
            break;
        };
        if hdr.magic != MAGIC_PORTAL
            || hdr.version != PROTO_VERSION
            || hdr.payload_len > CTRL_MAX_CLIP_BYTES
        {
            let _ = send_portal_resp(fd, hdr.op, PORTAL_FLAG_ERR, &[]);
            break;
        }

        let mut payload = vec![0u8; hdr.payload_len as usize];
        if !payload.is_empty() {
            match recv_full(fd, &mut payload, Some(&RUNNING), false) {
                Ok(true) => {}
                Ok(false) | Err(_) => break,
            }
        }

        if !(PORTAL_OP_NOTIFY..=PORTAL_OP_MAX).contains(&hdr.op) {
            if send_portal_resp(fd, hdr.op, PORTAL_FLAG_ERR, &[]).is_err() {
                break;
            }
            continue;
        }

        let resp_opt = cbs
            .on_portal_request
            .map(|cb| cb(hdr.op, payload.as_ptr(), payload.len(), cbs.user_data))
            .unwrap_or_else(|| Some(Vec::new()));
        let res = match resp_opt {
            Some(resp) if resp.len() <= CTRL_MAX_CLIP_BYTES as usize => {
                send_portal_resp(fd, hdr.op, PORTAL_FLAG_OK, &resp)
            }
            _ => send_portal_resp(fd, hdr.op, PORTAL_FLAG_ERR, &[]),
        };
        if res.is_err() {
            break;
        }
    }
}

fn send_elevate_resp(fd: RawFd, status: u16, exit_code: i32, msg: &str) {
    let msg_bytes = msg.as_bytes();
    let capped = &msg_bytes[..msg_bytes.len().min(4096)];
    let resp = ElevateResp {
        magic: MAGIC_ELEVATE,
        version: PROTO_VERSION,
        status,
        exit_code,
        msg_len: capped.len() as u32,
    };
    let _ = send_full(fd, as_bytes(&resp), None);
    if !capped.is_empty() {
        let _ = send_full(fd, capped, None);
    }
}

fn handle_elevate_client(fd: RawFd, cbs: BridgeCallbacks) {
    let _fd = OwnedFd(fd);
    set_sock_timeout_ms(fd, libc::SO_RCVTIMEO, RPC_SEND_TIMEOUT_MS);
    set_sock_timeout_ms(fd, libc::SO_SNDTIMEO, RPC_SEND_TIMEOUT_MS);

    let mut hdr_bytes = [0u8; size_of::<ElevateReqHdr>()];
    let mut rx_fds = [-1 as RawFd; 4];
    let Ok((n, nfds)) = recv_with_fds(fd, &mut hdr_bytes, &mut rx_fds) else {
        return;
    };
    let owned_fds: Vec<OwnedFd> = rx_fds[..nfds]
        .iter()
        .filter(|&&f| f >= 0)
        .map(|&f| OwnedFd(f))
        .collect();
    if n != size_of::<ElevateReqHdr>() || owned_fds.len() != 3 {
        send_elevate_resp(
            fd,
            ELEVATE_STATUS_INVALID,
            1,
            "sudo: invalid elevation header or descriptors",
        );
        return;
    }
    let Some(hdr) = from_bytes_copy::<ElevateReqHdr>(&hdr_bytes) else {
        send_elevate_resp(fd, ELEVATE_STATUS_INVALID, 1, "sudo: malformed header");
        return;
    };
    if hdr.magic != MAGIC_ELEVATE
        || hdr.version != PROTO_VERSION
        || hdr.payload_len == 0
        || hdr.payload_len > ELEVATE_MAX_PAYLOAD
    {
        send_elevate_resp(
            fd,
            ELEVATE_STATUS_INVALID,
            1,
            "sudo: invalid elevation request",
        );
        return;
    }
    let mut payload = vec![0u8; hdr.payload_len as usize];
    if recv_full(fd, &mut payload, Some(&RUNNING), false) != Ok(true) {
        return;
    }
    let Ok((cwd, argv, env)) = decode_elevate_payload(&payload) else {
        send_elevate_resp(
            fd,
            ELEVATE_STATUS_INVALID,
            1,
            "sudo: invalid command payload",
        );
        return;
    };
    let Some(auth_cb) = cbs.on_elevate_authorize else {
        send_elevate_resp(
            fd,
            ELEVATE_STATUS_DISABLED,
            1,
            "sudo: elevation broker disabled",
        );
        return;
    };
    let (exec_argv, exec_env) = match auth_cb(hdr.flags, &cwd, &argv, &env, cbs.user_data) {
        ElevateAuthResult::Allow { argv, env } if !argv.is_empty() => (argv, env),
        ElevateAuthResult::Allow { .. } => {
            send_elevate_resp(fd, ELEVATE_STATUS_INVALID, 1, "sudo: empty command");
            return;
        }
        ElevateAuthResult::Denied { status, message } => {
            send_elevate_resp(fd, status, 1, &message);
            return;
        }
    };

    let mut argv_ptrs: Vec<*const libc::c_char> = exec_argv.iter().map(|s| s.as_ptr()).collect();
    argv_ptrs.push(ptr::null());
    let mut env_ptrs: Vec<*const libc::c_char> = exec_env.iter().map(|s| s.as_ptr()).collect();
    env_ptrs.push(ptr::null());

    let in_fd = owned_fds[0].0;
    let out_fd = owned_fds[1].0;
    let err_fd = owned_fds[2].0;
    let child_pid = unsafe { libc::fork() };
    if child_pid < 0 {
        send_elevate_resp(
            fd,
            ELEVATE_STATUS_SPAWN_ERR,
            1,
            "sudo: failed to fork elevated child",
        );
        return;
    }
    if child_pid == 0 {
        unsafe {
            // Preserve the passed descriptors in case any already occupy 0/1/2.
            let t_in = libc::fcntl(in_fd, libc::F_DUPFD_CLOEXEC, 3);
            let t_out = libc::fcntl(out_fd, libc::F_DUPFD_CLOEXEC, 3);
            let t_err = libc::fcntl(err_fd, libc::F_DUPFD_CLOEXEC, 3);
            if t_in < 0
                || t_out < 0
                || t_err < 0
                || libc::dup2(t_in, libc::STDIN_FILENO) < 0
                || libc::dup2(t_out, libc::STDOUT_FILENO) < 0
                || libc::dup2(t_err, libc::STDERR_FILENO) < 0
            {
                libc::_exit(126);
            }
            libc::execve(argv_ptrs[0], argv_ptrs.as_ptr(), env_ptrs.as_ptr());
            libc::_exit(127);
        }
    }
    // Close our parent copies of the caller's PTY/pipe descriptors so EOF propagates cleanly.
    drop(owned_fds);

    let mut term_sent_at: Option<std::time::Instant> = None;
    let mut exit_code = 1i32;
    loop {
        let mut status: libc::c_int = 0;
        let wp = unsafe { libc::waitpid(child_pid, &mut status, libc::WNOHANG) };
        if wp == child_pid {
            exit_code = if libc::WIFEXITED(status) {
                libc::WEXITSTATUS(status)
            } else if libc::WIFSIGNALED(status) {
                128 + libc::WTERMSIG(status)
            } else {
                1
            };
            break;
        }
        if wp < 0 && last_errno() != libc::EINTR {
            break;
        }
        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let pr = unsafe { libc::poll(&mut pfd, 1, 50) };
        if pr > 0 {
            if (pfd.revents & libc::POLLIN) != 0 {
                let mut sig_byte = 0u8;
                let rn = unsafe {
                    libc::recv(fd, (&mut sig_byte as *mut u8).cast(), 1, libc::MSG_DONTWAIT)
                };
                if rn == 1 {
                    let sig = i32::from(sig_byte);
                    if matches!(sig, libc::SIGINT | libc::SIGTERM | libc::SIGHUP) {
                        unsafe {
                            libc::kill(child_pid, sig);
                        }
                    }
                } else if rn == 0 {
                    term_sent_at.get_or_insert_with(|| {
                        unsafe {
                            libc::kill(child_pid, libc::SIGTERM);
                        }
                        std::time::Instant::now()
                    });
                }
            }
            if (pfd.revents & (libc::POLLHUP | libc::POLLERR)) != 0 {
                term_sent_at.get_or_insert_with(|| {
                    unsafe {
                        libc::kill(child_pid, libc::SIGTERM);
                    }
                    std::time::Instant::now()
                });
            }
        }
        if !RUNNING.load(Ordering::Acquire) {
            term_sent_at.get_or_insert_with(|| {
                unsafe {
                    libc::kill(child_pid, libc::SIGTERM);
                }
                std::time::Instant::now()
            });
        }
        if let Some(sent_at) = term_sent_at {
            if sent_at.elapsed() >= std::time::Duration::from_secs(2) {
                unsafe {
                    libc::kill(child_pid, libc::SIGKILL);
                }
            }
        }
    }
    send_elevate_resp(fd, ELEVATE_STATUS_OK, exit_code, "");
}

fn accept_loop(
    listen_fd: RawFd,
    name: &'static str,
    cbs: BridgeCallbacks,
    handler: fn(RawFd, BridgeCallbacks),
) {
    log_info(&format!("CaracalBridges: {name} accept loop started"));
    while RUNNING.load(Ordering::Acquire) {
        let client_fd = match accept_peer(listen_fd, &RUNNING) {
            Ok(fd) => fd,
            Err(rc) if rc == -libc::ESHUTDOWN => break,
            Err(rc) => {
                log_warn(&format!("CaracalBridges: {name} accept error rc={rc}"));
                break;
            }
        };
        match thread::Builder::new()
            .name(format!("caracal-{name}"))
            .spawn(move || handler(client_fd, cbs))
        {
            Ok(jh) => register_client_thread(jh),
            Err(_) => unsafe {
                libc::close(client_fd);
            },
        }
    }
    log_info(&format!("CaracalBridges: {name} accept loop exiting"));
}

fn unlink_sock(dir: &str, name: &str) {
    if dir.is_empty() {
        return;
    }
    if let Ok(c_path) = CString::new(format!("{dir}/{name}")) {
        unsafe {
            libc::unlink(c_path.as_ptr());
        }
    }
}

pub fn bridges_start(caps_dir: &str, cbs: BridgeCallbacks) -> i32 {
    if caps_dir.is_empty() {
        return -libc::EINVAL;
    }

    let mut state = lock_unpoison(&STATE);
    if RUNNING.load(Ordering::Acquire) {
        return -libc::EALREADY;
    }

    if let Err(rc) = mkdir_p_mode(caps_dir, 0o700) {
        log_error(&format!(
            "CaracalBridges: mkdir_p_mode({caps_dir}) failed rc={rc}"
        ));
        return rc;
    }

    let cam_fd = match listen_unix(caps_dir, CAMERA_SOCK_NAME) {
        Ok(fd) => fd,
        Err(rc) => return rc,
    };
    let usb_fd = match listen_unix(caps_dir, USB_SOCK_NAME) {
        Ok(fd) => fd,
        Err(rc) => {
            unsafe {
                libc::close(cam_fd);
            }
            unlink_sock(caps_dir, CAMERA_SOCK_NAME);
            return rc;
        }
    };
    let portal_fd = match listen_unix(caps_dir, PORTAL_SOCK_NAME) {
        Ok(fd) => fd,
        Err(rc) => {
            unsafe {
                libc::close(cam_fd);
                libc::close(usb_fd);
            }
            unlink_sock(caps_dir, CAMERA_SOCK_NAME);
            unlink_sock(caps_dir, USB_SOCK_NAME);
            return rc;
        }
    };

    let elevate_fd = match listen_unix(caps_dir, ELEVATE_SOCK_NAME) {
        Ok(fd) => fd,
        Err(rc) => {
            unsafe {
                libc::close(cam_fd);
                libc::close(usb_fd);
                libc::close(portal_fd);
            }
            unlink_sock(caps_dir, CAMERA_SOCK_NAME);
            unlink_sock(caps_dir, USB_SOCK_NAME);
            unlink_sock(caps_dir, PORTAL_SOCK_NAME);
            return rc;
        }
    };

    state.caps_dir = caps_dir.to_owned();
    state.cam_listen_fd = cam_fd;
    state.usb_listen_fd = usb_fd;
    state.portal_listen_fd = portal_fd;
    state.elevate_listen_fd = elevate_fd;
    RUNNING.store(true, Ordering::Release);

    let cam_j = thread::Builder::new()
        .name("caracal-cam-acc".into())
        .spawn(move || accept_loop(cam_fd, "cam", cbs, handle_camera_client));
    let usb_j = thread::Builder::new()
        .name("caracal-usb-acc".into())
        .spawn(move || accept_loop(usb_fd, "usb", cbs, handle_usb_client));
    let portal_j = thread::Builder::new()
        .name("caracal-prt-acc".into())
        .spawn(move || accept_loop(portal_fd, "portal", cbs, handle_portal_client));
    let elev_j = thread::Builder::new()
        .name("caracal-elv-acc".into())
        .spawn(move || accept_loop(elevate_fd, "elevate", cbs, handle_elevate_client));

    match (cam_j, usb_j, portal_j, elev_j) {
        (Ok(cj), Ok(uj), Ok(pj), Ok(ej)) => {
            state.accept_threads = vec![cj, uj, pj, ej];
            log_info(&format!("CaracalBridges: started on {caps_dir}"));
            0
        }
        (cj, uj, pj, ej) => {
            RUNNING.store(false, Ordering::Release);
            for fd in [cam_fd, usb_fd, portal_fd, elevate_fd] {
                unsafe {
                    libc::shutdown(fd, libc::SHUT_RDWR);
                }
            }
            for j in [cj, uj, pj, ej].into_iter().flatten() {
                let _ = j.join();
            }
            for fd in [cam_fd, usb_fd, portal_fd, elevate_fd] {
                unsafe {
                    libc::close(fd);
                }
            }
            unlink_sock(caps_dir, CAMERA_SOCK_NAME);
            unlink_sock(caps_dir, USB_SOCK_NAME);
            unlink_sock(caps_dir, PORTAL_SOCK_NAME);
            unlink_sock(caps_dir, ELEVATE_SOCK_NAME);
            state.caps_dir.clear();
            state.cam_listen_fd = -1;
            state.usb_listen_fd = -1;
            state.portal_listen_fd = -1;
            state.elevate_listen_fd = -1;
            -libc::EAGAIN
        }
    }
}

pub fn bridges_stop() {
    let (caps_dir, fds, accept_threads) = {
        let mut state = lock_unpoison(&STATE);
        if !RUNNING.load(Ordering::Acquire) {
            return;
        }
        RUNNING.store(false, Ordering::Release);

        let fds = [
            state.cam_listen_fd,
            state.usb_listen_fd,
            state.portal_listen_fd,
            state.elevate_listen_fd,
        ];
        for fd in fds {
            if fd >= 0 {
                unsafe {
                    libc::shutdown(fd, libc::SHUT_RDWR);
                }
            }
        }
        state.cam_listen_fd = -1;
        state.usb_listen_fd = -1;
        state.portal_listen_fd = -1;
        state.elevate_listen_fd = -1;
        let dir = std::mem::take(&mut state.caps_dir);
        let threads = std::mem::take(&mut state.accept_threads);
        (dir, fds, threads)
    };

    for j in accept_threads {
        let _ = j.join();
    }

    let client_threads = {
        let mut clients = lock_unpoison(&CLIENT_THREADS);
        std::mem::take(&mut *clients)
    };
    for j in client_threads {
        let _ = j.join();
    }

    for fd in fds {
        if fd >= 0 {
            unsafe {
                libc::close(fd);
            }
        }
    }

    unlink_sock(&caps_dir, CAMERA_SOCK_NAME);
    unlink_sock(&caps_dir, USB_SOCK_NAME);
    unlink_sock(&caps_dir, PORTAL_SOCK_NAME);
    unlink_sock(&caps_dir, ELEVATE_SOCK_NAME);
    log_info("CaracalBridges: stopped");
}

pub fn push_camera_frame(frame: &[u8]) -> i32 {
    if frame.is_empty() {
        return -libc::EINVAL;
    }
    if frame.len() > MAX_CAMERA_FRAME_BYTES {
        return -libc::EMSGSIZE;
    }
    let mut latest = lock_unpoison(&LATEST_CAMERA_FRAME);
    latest.clear();
    latest.extend_from_slice(frame);
    0
}

pub fn camera_session_count() -> i32 {
    CAMERA_SESSION_COUNT.load(Ordering::Acquire)
}

pub fn active_camera_clients() -> i32 {
    ACTIVE_CAMERA_CLIENTS.load(Ordering::Acquire)
}

pub fn send_late_bind(
    sock_path: &str,
    add: bool,
    host_path: &str,
    guest_path: &str,
    read_only: bool,
) -> i32 {
    if sock_path.is_empty()
        || host_path.len() > MAX_BIND_PATH_BYTES
        || guest_path.len() > MAX_BIND_PATH_BYTES
    {
        return -libc::EINVAL;
    }
    if add && (host_path.is_empty() || guest_path.is_empty()) {
        return -libc::EINVAL;
    }
    if !add && guest_path.is_empty() {
        return -libc::EINVAL;
    }

    let mut addr: libc::sockaddr_un = unsafe { zeroed() };
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    if sock_path.len() >= addr.sun_path.len() {
        return -libc::ENAMETOOLONG;
    }
    let Ok(path_c) = CString::new(sock_path) else {
        return -libc::EINVAL;
    };
    unsafe {
        ptr::copy_nonoverlapping(
            path_c.as_ptr(),
            addr.sun_path.as_mut_ptr(),
            sock_path.len() + 1,
        );
    }

    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return -last_errno();
    }
    let _fd = OwnedFd(fd);

    set_sock_timeout_ms(fd, libc::SO_RCVTIMEO, BIND_IO_TIMEOUT_MS);
    set_sock_timeout_ms(fd, libc::SO_SNDTIMEO, BIND_IO_TIMEOUT_MS);

    let rc = unsafe {
        libc::connect(
            fd,
            (&addr as *const libc::sockaddr_un).cast(),
            size_of::<libc::sockaddr_un>() as libc::socklen_t,
        )
    };
    if rc != 0 {
        return -last_errno();
    }

    let req = BindMountReq {
        magic: MAGIC_BIND,
        version: PROTO_VERSION,
        op: if add { BIND_OP_ADD } else { BIND_OP_REMOVE },
        flags: if read_only { BIND_FLAG_READONLY } else { 0 },
        host_len: host_path.len() as u32,
        guest_len: guest_path.len() as u32,
        reserved: 0,
    };

    if let Err(err) = send_full(fd, as_bytes(&req), None) {
        return err;
    }
    if !host_path.is_empty() {
        if let Err(err) = send_full(fd, host_path.as_bytes(), None) {
            return err;
        }
    }
    if !guest_path.is_empty() {
        if let Err(err) = send_full(fd, guest_path.as_bytes(), None) {
            return err;
        }
    }

    let mut reply = [0u8; size_of::<i32>()];
    if let Err(err) = recv_full(fd, &mut reply, None, false) {
        return err;
    }
    i32::from_le_bytes(reply)
}

#[cfg(test)]
mod tests {
    use super::*;
    use caracal_proto::{
        CAMERA_DEFAULT_HEIGHT, CAMERA_DEFAULT_WIDTH, MAGIC_CAM, PORTAL_OP_NOTIFY,
        PORTAL_OP_OPEN_FILE, PORTAL_OP_SAVE_FILE, PORTAL_OP_SECRET_GET,
    };
    use std::io::{Read, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::sync::atomic::AtomicUsize;
    use std::time::{Duration, Instant};

    static TEST_LOCK: Mutex<()> = Mutex::new(());
    static TEST_CAM_OPEN: AtomicUsize = AtomicUsize::new(0);
    static TEST_CAM_CLOSE: AtomicUsize = AtomicUsize::new(0);
    static TEST_USB_LIST: AtomicUsize = AtomicUsize::new(0);
    static TEST_PORTAL_OPS: AtomicUsize = AtomicUsize::new(0);

    fn test_on_camera_open(_w: u32, _h: u32, _fmt: u32, _ud: *mut libc::c_void) {
        TEST_CAM_OPEN.fetch_add(1, Ordering::AcqRel);
    }

    fn test_on_camera_close(_ud: *mut libc::c_void) {
        TEST_CAM_CLOSE.fetch_add(1, Ordering::AcqRel);
    }

    fn test_on_usb_list(_ud: *mut libc::c_void) -> Vec<u8> {
        TEST_USB_LIST.fetch_add(1, Ordering::AcqRel);
        br#"[{"id":1,"vid":6353,"pid":20192}]"#.to_vec()
    }

    fn test_on_portal_req(
        op: u16,
        data: *const u8,
        len: usize,
        _ud: *mut libc::c_void,
    ) -> Option<Vec<u8>> {
        TEST_PORTAL_OPS.fetch_add(1, Ordering::AcqRel);
        let input = if len > 0 && !data.is_null() {
            unsafe { core::slice::from_raw_parts(data, len) }
        } else {
            &[]
        };
        let mut out = format!("op={op}:").into_bytes();
        out.extend_from_slice(input);
        Some(out)
    }

    fn temp_dir(tag: &str) -> String {
        let dir = format!(
            "/tmp/caracal_bridges_test_{}_{}_{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn test_on_usb_request(
        op: u16,
        dev_id: u32,
        arg0: u32,
        data: *const u8,
        len: usize,
        _ud: *mut libc::c_void,
    ) -> Option<(u16, Vec<u8>)> {
        let input = if !data.is_null() && len > 0 {
            unsafe { core::slice::from_raw_parts(data, len) }
        } else {
            &[]
        };
        let mut out = format!("usb={op}:{dev_id}:{arg0}:").into_bytes();
        out.extend_from_slice(input);
        Some((STATUS_OK, out))
    }

    fn test_on_elevate(
        _flags: u16,
        _cwd: &str,
        argv: &[String],
        env: &[String],
        _ud: *mut libc::c_void,
    ) -> ElevateAuthResult {
        if argv.first().map(String::as_str) == Some("/bin/deny") {
            return ElevateAuthResult::Denied {
                status: 1,
                message: "denied-by-policy".to_owned(),
            };
        }
        ElevateAuthResult::Allow {
            argv: argv
                .iter()
                .map(|s| CString::new(s.as_str()).unwrap())
                .collect(),
            env: env
                .iter()
                .map(|s| CString::new(s.as_str()).unwrap())
                .collect(),
        }
    }

    fn test_callbacks() -> BridgeCallbacks {
        BridgeCallbacks {
            on_camera_open: Some(test_on_camera_open),
            on_camera_close: Some(test_on_camera_close),
            on_usb_list_devices: Some(test_on_usb_list),
            on_usb_request: Some(test_on_usb_request),
            on_portal_request: Some(test_on_portal_req),
            on_elevate_authorize: Some(test_on_elevate),
            user_data: ptr::null_mut(),
        }
    }

    struct TestBridgeGuard {
        dir: String,
    }

    impl TestBridgeGuard {
        fn start(tag: &str, cbs: BridgeCallbacks) -> Self {
            let dir = temp_dir(tag);
            assert_eq!(bridges_start(&dir, cbs), 0);
            Self { dir }
        }
    }

    impl Drop for TestBridgeGuard {
        fn drop(&mut self) {
            bridges_stop();
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn camera_stream_and_teardown() {
        let _guard = lock_unpoison(&TEST_LOCK);
        TEST_CAM_OPEN.store(0, Ordering::Release);
        TEST_CAM_CLOSE.store(0, Ordering::Release);
        CAMERA_SESSION_COUNT.store(0, Ordering::Release);
        ACTIVE_CAMERA_CLIENTS.store(0, Ordering::Release);
        lock_unpoison(&LATEST_CAMERA_FRAME).clear();

        let bridge = TestBridgeGuard::start("cam", test_callbacks());
        let dir = &bridge.dir;

        let dir_mode = std::fs::metadata(dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);
        let sock_path = format!("{dir}/{CAMERA_SOCK_NAME}");
        let sock_mode = std::fs::metadata(&sock_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(sock_mode, 0o600);

        let mut stream = UnixStream::connect(&sock_path).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let req = CameraReq {
            magic: MAGIC_CAM,
            version: PROTO_VERSION,
            flags: 0,
            width: 160,
            height: 120,
            format: CAMERA_FMT_YUYV,
        };
        stream.write_all(as_bytes(&req)).unwrap();

        let frame_len = 160 * 120 * 2;
        let mut frame = vec![0u8; frame_len];
        stream.read_exact(&mut frame).unwrap();
        assert_eq!(active_camera_clients(), 1);
        assert_eq!(camera_session_count(), 1);
        assert_eq!(TEST_CAM_OPEN.load(Ordering::Acquire), 1);
        // First YUYV bar is white (Y=235, U=128, V=128) or shifted bar; buffer must be non-zero.
        assert!(frame.iter().any(|&b| b != 0));

        // Push a custom host frame and drain any in-flight synthetic frames until it arrives.
        let custom = vec![0x5Au8; frame_len];
        assert_eq!(push_camera_frame(&custom), 0);
        let mut saw_custom = false;
        for _ in 0..16 {
            stream.read_exact(&mut frame).unwrap();
            if frame == custom {
                saw_custom = true;
                break;
            }
        }
        assert!(saw_custom, "did not observe pushed custom camera frame");

        drop(stream);
        let deadline = Instant::now() + Duration::from_secs(2);
        while active_camera_clients() != 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(active_camera_clients(), 0);
        assert_eq!(TEST_CAM_CLOSE.load(Ordering::Acquire), 1);
    }

    #[test]
    fn usb_list_and_unsupported_ops() {
        let _guard = lock_unpoison(&TEST_LOCK);
        TEST_USB_LIST.store(0, Ordering::Release);

        let cbs = BridgeCallbacks {
            on_usb_request: None,
            ..test_callbacks()
        };
        let bridge = TestBridgeGuard::start("usb", cbs);
        let dir = &bridge.dir;

        let sock_path = format!("{dir}/{USB_SOCK_NAME}");
        let mut stream = UnixStream::connect(&sock_path).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();

        let list_req = UsbReq {
            magic: MAGIC_USB,
            version: PROTO_VERSION,
            op: USB_OP_LIST,
            dev_id: 0,
            payload_len: 0,
            arg0: 0,
            arg1: 0,
        };
        stream.write_all(as_bytes(&list_req)).unwrap();

        let mut resp_buf = [0u8; size_of::<UsbResp>()];
        stream.read_exact(&mut resp_buf).unwrap();
        let resp = from_bytes_copy::<UsbResp>(&resp_buf).unwrap();
        assert_eq!(resp.magic, MAGIC_USB);
        assert_eq!(resp.version, PROTO_VERSION);
        assert_eq!(resp.status, 0);
        let mut body = vec![0u8; resp.payload_len as usize];
        stream.read_exact(&mut body).unwrap();
        assert_eq!(&body, br#"[{"id":1,"vid":6353,"pid":20192}]"#);
        assert_eq!(TEST_USB_LIST.load(Ordering::Acquire), 1);

        // Unsupported op with payload should drain payload and return status 1.
        let open_req = UsbReq {
            magic: MAGIC_USB,
            version: PROTO_VERSION,
            op: USB_OP_OPEN,
            dev_id: 1,
            payload_len: 8,
            arg0: 0,
            arg1: 0,
        };
        stream.write_all(as_bytes(&open_req)).unwrap();
        stream.write_all(&[0xAAu8; 8]).unwrap();
        stream.read_exact(&mut resp_buf).unwrap();
        let resp2 = from_bytes_copy::<UsbResp>(&resp_buf).unwrap();
        assert_eq!(resp2.status, 1);
        assert_eq!(resp2.payload_len, 0);

        // Close returns status 0.
        let close_req = UsbReq {
            magic: MAGIC_USB,
            version: PROTO_VERSION,
            op: USB_OP_CLOSE,
            dev_id: 1,
            payload_len: 0,
            arg0: 0,
            arg1: 0,
        };
        stream.write_all(as_bytes(&close_req)).unwrap();
        stream.read_exact(&mut resp_buf).unwrap();
        let resp3 = from_bytes_copy::<UsbResp>(&resp_buf).unwrap();
        assert_eq!(resp3.status, 0);

        drop(stream);
    }

    #[test]
    fn portal_roundtrip() {
        let _guard = lock_unpoison(&TEST_LOCK);
        TEST_PORTAL_OPS.store(0, Ordering::Release);

        let bridge = TestBridgeGuard::start("portal", test_callbacks());
        let dir = &bridge.dir;

        let sock_path = format!("{dir}/{PORTAL_SOCK_NAME}");
        let mut stream = UnixStream::connect(&sock_path).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();

        let payload = b"hello-portal";
        let hdr = PortalHdr {
            magic: MAGIC_PORTAL,
            version: PROTO_VERSION,
            op: PORTAL_OP_NOTIFY,
            payload_len: payload.len() as u32,
            flags: 0,
        };
        stream.write_all(as_bytes(&hdr)).unwrap();
        stream.write_all(payload).unwrap();

        let mut resp_hdr_buf = [0u8; size_of::<PortalHdr>()];
        stream.read_exact(&mut resp_hdr_buf).unwrap();
        let resp_hdr = from_bytes_copy::<PortalHdr>(&resp_hdr_buf).unwrap();
        assert_eq!(resp_hdr.magic, MAGIC_PORTAL);
        assert_eq!(resp_hdr.version, PROTO_VERSION);
        assert_eq!(resp_hdr.op, PORTAL_OP_NOTIFY);
        assert_eq!(resp_hdr.flags, PORTAL_FLAG_OK);
        let mut resp_body = vec![0u8; resp_hdr.payload_len as usize];
        stream.read_exact(&mut resp_body).unwrap();
        assert_eq!(&resp_body, b"op=1:hello-portal");

        // Second op on same persistent connection.
        let hdr2 = PortalHdr {
            magic: MAGIC_PORTAL,
            version: PROTO_VERSION,
            op: PORTAL_OP_SECRET_GET,
            payload_len: 3,
            flags: 0,
        };
        stream.write_all(as_bytes(&hdr2)).unwrap();
        stream.write_all(b"key").unwrap();
        stream.read_exact(&mut resp_hdr_buf).unwrap();
        let resp_hdr2 = from_bytes_copy::<PortalHdr>(&resp_hdr_buf).unwrap();
        assert_eq!(resp_hdr2.op, PORTAL_OP_SECRET_GET);
        assert_eq!(resp_hdr2.flags, PORTAL_FLAG_OK);
        let mut resp_body2 = vec![0u8; resp_hdr2.payload_len as usize];
        stream.read_exact(&mut resp_body2).unwrap();
        assert_eq!(&resp_body2, b"op=3:key");

        for fop in [PORTAL_OP_OPEN_FILE, PORTAL_OP_SAVE_FILE] {
            let fhdr = PortalHdr {
                magic: MAGIC_PORTAL,
                version: PROTO_VERSION,
                op: fop,
                payload_len: 4,
                flags: 0,
            };
            stream.write_all(as_bytes(&fhdr)).unwrap();
            stream.write_all(b"file").unwrap();
            stream.read_exact(&mut resp_hdr_buf).unwrap();
            let rh = from_bytes_copy::<PortalHdr>(&resp_hdr_buf).unwrap();
            assert_eq!(rh.op, fop);
            assert_eq!(rh.flags, PORTAL_FLAG_OK);
            let mut rb = vec![0u8; rh.payload_len as usize];
            stream.read_exact(&mut rb).unwrap();
            assert_eq!(rb, format!("op={fop}:file").into_bytes());
        }
        assert_eq!(TEST_PORTAL_OPS.load(Ordering::Acquire), 4);

        drop(stream);
    }

    #[test]
    fn usb_transfer_opcode_roundtrip() {
        let _guard = lock_unpoison(&TEST_LOCK);
        let bridge = TestBridgeGuard::start("usb_xfer", test_callbacks());
        let dir = &bridge.dir;
        let sock_path = format!("{dir}/{USB_SOCK_NAME}");
        let mut stream = UnixStream::connect(&sock_path).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        for op in [USB_OP_OPEN, USB_OP_CONTROL, USB_OP_BULK_IO, USB_OP_CLOSE] {
            let payload = b"pkt";
            let req = UsbReq {
                magic: MAGIC_USB,
                version: PROTO_VERSION,
                op,
                dev_id: 7,
                payload_len: payload.len() as u32,
                arg0: 2,
                arg1: 0,
            };
            stream.write_all(as_bytes(&req)).unwrap();
            stream.write_all(payload).unwrap();
            let mut resp_buf = [0u8; size_of::<UsbResp>()];
            stream.read_exact(&mut resp_buf).unwrap();
            let resp = from_bytes_copy::<UsbResp>(&resp_buf).unwrap();
            assert_eq!(resp.status, STATUS_OK);
            let mut body = vec![0u8; resp.payload_len as usize];
            stream.read_exact(&mut body).unwrap();
            assert_eq!(body, format!("usb={op}:7:2:pkt").into_bytes());
        }
        drop(stream);
    }

    #[test]
    fn late_bind_roundtrip() {
        let dir = temp_dir("bind");
        std::fs::create_dir_all(&dir).unwrap();
        let sock_path = format!("{dir}/bind.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();

        let server = thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut hdr_buf = [0u8; size_of::<BindMountReq>()];
            conn.read_exact(&mut hdr_buf).unwrap();
            let req = from_bytes_copy::<BindMountReq>(&hdr_buf).unwrap();
            assert_eq!(req.magic, MAGIC_BIND);
            assert_eq!(req.version, PROTO_VERSION);
            assert_eq!(req.op, BIND_OP_ADD);
            assert_eq!(req.flags, BIND_FLAG_READONLY);

            let mut host = vec![0u8; req.host_len as usize];
            let mut guest = vec![0u8; req.guest_len as usize];
            conn.read_exact(&mut host).unwrap();
            conn.read_exact(&mut guest).unwrap();
            assert_eq!(&host, b"/data/share");
            assert_eq!(&guest, b"/mnt/share");

            let status: i32 = 42;
            conn.write_all(&status.to_le_bytes()).unwrap();
        });

        let rc = send_late_bind(&sock_path, true, "/data/share", "/mnt/share", true);
        assert_eq!(rc, 42);
        server.join().unwrap();

        // Missing socket returns negative errno.
        let err = send_late_bind(
            &format!("{dir}/missing.sock"),
            false,
            "",
            "/mnt/share",
            false,
        );
        assert!(err < 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn default_color_bars_deterministic() {
        let w = CAMERA_DEFAULT_WIDTH;
        let h = CAMERA_DEFAULT_HEIGHT;
        let len = camera_frame_len(w, h, CAMERA_FMT_YUYV).unwrap();
        let mut a = vec![0u8; len];
        let mut b = vec![0u8; len];
        fill_synthetic_camera_frame(&mut a, w, h, CAMERA_FMT_YUYV, 0);
        fill_synthetic_camera_frame(&mut b, w, h, CAMERA_FMT_YUYV, 0);
        assert_eq!(a, b);
        fill_synthetic_camera_frame(&mut b, w, h, CAMERA_FMT_YUYV, 1);
        assert_ne!(a, b);
    }

    #[test]
    fn camera_frame_len_and_planar_formats() {
        assert_eq!(
            camera_frame_len(640, 480, CAMERA_FMT_YUYV),
            Some(640 * 480 * 2)
        );
        assert_eq!(
            camera_frame_len(640, 480, CAMERA_FMT_NV12),
            Some(640 * 480 * 3 / 2)
        );
        assert_eq!(
            camera_frame_len(640, 480, CAMERA_FMT_I420),
            Some(640 * 480 * 3 / 2)
        );
        assert_eq!(camera_frame_len(640, 480, 0xDEAD_BEEF), None);
        assert_eq!(camera_frame_len(u32::MAX, u32::MAX, CAMERA_FMT_YUYV), None);

        for fmt in [CAMERA_FMT_NV12, CAMERA_FMT_I420] {
            let len = camera_frame_len(160, 120, fmt).unwrap();
            let mut a = vec![0u8; len];
            let mut b = vec![0u8; len];
            fill_synthetic_camera_frame(&mut a, 160, 120, fmt, 0);
            fill_synthetic_camera_frame(&mut b, 160, 120, fmt, 1);
            assert!(a.iter().any(|&v| v != 0));
            assert_ne!(a, b);
        }
    }

    #[test]
    fn portal_rejects_bad_header_without_breaking_server() {
        let _guard = lock_unpoison(&TEST_LOCK);
        TEST_PORTAL_OPS.store(0, Ordering::Release);

        let bridge = TestBridgeGuard::start("portal-bad", test_callbacks());
        let dir = &bridge.dir;
        let sock_path = format!("{dir}/{PORTAL_SOCK_NAME}");

        // Bad magic should close/reject cleanly.
        {
            let mut s = UnixStream::connect(&sock_path).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let bad = PortalHdr {
                magic: 0xDEAD_BEEF,
                version: PROTO_VERSION,
                op: PORTAL_OP_NOTIFY,
                payload_len: 0,
                flags: 0,
            };
            s.write_all(as_bytes(&bad)).unwrap();
            let mut resp = [0u8; size_of::<PortalHdr>()];
            let r = s.read_exact(&mut resp);
            assert!(
                r.is_err() || from_bytes_copy::<PortalHdr>(&resp).unwrap().flags != PORTAL_FLAG_OK
            );
        }

        // Valid request afterward must still succeed.
        {
            let mut s = UnixStream::connect(&sock_path).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let hdr = PortalHdr {
                magic: MAGIC_PORTAL,
                version: PROTO_VERSION,
                op: PORTAL_OP_NOTIFY,
                payload_len: 2,
                flags: 0,
            };
            s.write_all(as_bytes(&hdr)).unwrap();
            s.write_all(b"ok").unwrap();
            let mut resp_buf = [0u8; size_of::<PortalHdr>()];
            s.read_exact(&mut resp_buf).unwrap();
            let resp = from_bytes_copy::<PortalHdr>(&resp_buf).unwrap();
            assert_eq!(resp.flags, PORTAL_FLAG_OK);
            let mut body = vec![0u8; resp.payload_len as usize];
            s.read_exact(&mut body).unwrap();
            assert_eq!(&body, b"op=1:ok");
        }
    }

    #[test]
    fn elevate_roundtrip_allow_and_deny() {
        use caracal_proto::{encode_elevate_payload, send_with_fds};
        use std::os::unix::io::AsRawFd;

        let _guard = lock_unpoison(&TEST_LOCK);
        let bridge = TestBridgeGuard::start("elevate", test_callbacks());
        let dir = &bridge.dir;
        let sock_path = format!("{dir}/{ELEVATE_SOCK_NAME}");

        // Allow case: /bin/echo elevated-ok piped into our pipe fd.
        {
            let mut pipe_in = [-1 as RawFd; 2];
            let mut pipe_out = [-1 as RawFd; 2];
            let mut pipe_err = [-1 as RawFd; 2];
            unsafe {
                assert_eq!(libc::pipe(pipe_in.as_mut_ptr()), 0);
                assert_eq!(libc::pipe(pipe_out.as_mut_ptr()), 0);
                assert_eq!(libc::pipe(pipe_err.as_mut_ptr()), 0);
            }
            let mut s = UnixStream::connect(&sock_path).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let argv = vec!["/bin/echo".to_owned(), "elevated-ok".to_owned()];
            let payload = encode_elevate_payload("/", &argv, &[]).unwrap();
            let hdr = ElevateReqHdr {
                magic: MAGIC_ELEVATE,
                version: PROTO_VERSION,
                flags: 0,
                payload_len: payload.len() as u32,
                reserved: 0,
            };
            send_with_fds(
                s.as_raw_fd(),
                as_bytes(&hdr),
                &[pipe_in[0], pipe_out[1], pipe_err[1]],
            )
            .unwrap();
            s.write_all(&payload).unwrap();
            unsafe {
                libc::close(pipe_in[0]);
                libc::close(pipe_in[1]);
                libc::close(pipe_out[1]);
                libc::close(pipe_err[1]);
            }
            let mut resp_buf = [0u8; size_of::<ElevateResp>()];
            s.read_exact(&mut resp_buf).unwrap();
            let resp = from_bytes_copy::<ElevateResp>(&resp_buf).unwrap();
            assert_eq!(resp.status, ELEVATE_STATUS_OK);
            assert_eq!(resp.exit_code, 0);
            let mut out = [0u8; 64];
            let n = unsafe { libc::read(pipe_out[0], out.as_mut_ptr().cast(), out.len()) };
            unsafe {
                libc::close(pipe_out[0]);
                libc::close(pipe_err[0]);
            }
            assert!(n > 0);
            assert_eq!(&out[..n as usize], b"elevated-ok\n");
        }

        // Deny case: /bin/deny rejected cleanly with message.
        {
            let mut p = [-1 as RawFd; 2];
            unsafe {
                assert_eq!(libc::pipe(p.as_mut_ptr()), 0);
            }
            let mut s = UnixStream::connect(&sock_path).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let argv = vec!["/bin/deny".to_owned()];
            let payload = encode_elevate_payload("/", &argv, &[]).unwrap();
            let hdr = ElevateReqHdr {
                magic: MAGIC_ELEVATE,
                version: PROTO_VERSION,
                flags: 0,
                payload_len: payload.len() as u32,
                reserved: 0,
            };
            send_with_fds(s.as_raw_fd(), as_bytes(&hdr), &[p[0], p[1], p[1]]).unwrap();
            s.write_all(&payload).unwrap();
            unsafe {
                libc::close(p[0]);
                libc::close(p[1]);
            }
            let mut resp_buf = [0u8; size_of::<ElevateResp>()];
            s.read_exact(&mut resp_buf).unwrap();
            let resp = from_bytes_copy::<ElevateResp>(&resp_buf).unwrap();
            assert_eq!(resp.status, 1);
            let mut msg = vec![0u8; resp.msg_len as usize];
            s.read_exact(&mut msg).unwrap();
            assert_eq!(&msg, b"denied-by-policy");
        }
    }
}
