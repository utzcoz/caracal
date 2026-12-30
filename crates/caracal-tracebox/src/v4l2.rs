//! Virtual `/dev/video0` V4L2 camera bridge handled inside `caracal-tracebox`.
//!
//! Opening `/dev/video0` redirects the tracee to a freshly created, immediately
//! unlinked FIFO backed by a pump thread streaming raw `YUYV` frames from
//! `$CARACAL_CAPS_DIR/camera.sock`. Only the 6 `VIDIOC_*` ioctl commands are
//! trapped via seccomp-BPF; `read()`, `poll()`, `select()`, `epoll()`, `dup()`,
//! and `close()` run natively in the kernel with zero ptrace overhead. Closing
//! the last reader fd (or `SIGKILL` of the guest) causes `POLLERR`/`POLLHUP`
//! on the pump's FIFO write end and immediately closes `camera.sock`.

use std::collections::HashMap;
use std::ffi::CString;
use std::mem::{offset_of, size_of, zeroed};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use crate::mem_io::{errno, mem_read, mem_write};
use crate::path_translate::PathCtx;

const PROTO_VERSION: u16 = 1;
const MAGIC_CAM: u32 = 0x4D43_5243; // "CRCM"
const CAMERA_FMT_YUYV: u32 = 0x5659_5559;
const CAMERA_DEFAULT_WIDTH: u32 = 640;
const CAMERA_DEFAULT_HEIGHT: u32 = 480;
const CAMERA_MIN_WIDTH: u32 = 160;
const CAMERA_MIN_HEIGHT: u32 = 120;
const CAMERA_MAX_WIDTH: u32 = 1920;
const CAMERA_MAX_HEIGHT: u32 = 1080;

const DEFAULT_CAPS_DIR: &[u8] = b"/run/caracal-host/caps";
const CAMERA_SOCK_SUFFIX: &[u8] = b"/camera.sock";
const PUMP_BUF_LEN: usize = 65_536;
const FIFO_PIPE_SIZE: libc::c_int = 1024 * 1024;
const F_SETPIPE_SZ: libc::c_int = 1031;

// Linux 64-bit (x86_64 & aarch64) V4L2 ioctl request numbers.
pub const VIDIOC_QUERYCAP: u32 = 0x8068_5600;
pub const VIDIOC_ENUM_FMT: u32 = 0xC040_5602;
pub const VIDIOC_G_FMT: u32 = 0xC0D0_5604;
pub const VIDIOC_S_FMT: u32 = 0xC0D0_5605;
pub const VIDIOC_STREAMON: u32 = 0x4004_5612;
pub const VIDIOC_STREAMOFF: u32 = 0x4004_5613;

pub const V4L2_IOCTL_CMDS: [u32; 6] = [
    VIDIOC_QUERYCAP,
    VIDIOC_ENUM_FMT,
    VIDIOC_G_FMT,
    VIDIOC_S_FMT,
    VIDIOC_STREAMON,
    VIDIOC_STREAMOFF,
];

const V4L2_BUF_TYPE_VIDEO_CAPTURE: u32 = 1;
const V4L2_FIELD_NONE: u32 = 1;
const V4L2_COLORSPACE_SRGB: u32 = 8;

const V4L2_CAP_VIDEO_CAPTURE: u32 = 0x0000_0001;
const V4L2_CAP_READWRITE: u32 = 0x0100_0000;
const V4L2_CAP_STREAMING: u32 = 0x0400_0000;
const V4L2_CAP_DEVICE_CAPS: u32 = 0x8000_0000;

#[repr(C)]
#[derive(Copy, Clone)]
struct CameraReq {
    magic: u32,
    version: u16,
    flags: u16,
    width: u32,
    height: u32,
    format: u32,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct V4l2Capability {
    driver: [u8; 16],
    card: [u8; 32],
    bus_info: [u8; 32],
    version: u32,
    capabilities: u32,
    device_caps: u32,
    reserved: [u32; 3],
}

#[repr(C)]
#[derive(Copy, Clone)]
struct V4l2FmtDesc {
    index: u32,
    typ: u32,
    flags: u32,
    description: [u8; 32],
    pixelformat: u32,
    mbus_code: u32,
    reserved: [u32; 3],
}

#[repr(C)]
#[derive(Copy, Clone)]
struct V4l2PixFormat {
    width: u32,
    height: u32,
    pixelformat: u32,
    field: u32,
    bytesperline: u32,
    sizeimage: u32,
    colorspace: u32,
    priv_: u32,
    flags: u32,
    ycbcr_enc: u32,
    quantization: u32,
    xfer_func: u32,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct V4l2Format {
    typ: u32,
    _pad: u32,
    pix: V4l2PixFormat,
    _rest: [u8; 200 - size_of::<V4l2PixFormat>()],
}

const _: () = assert!(size_of::<CameraReq>() == 20);
const _: () = assert!(size_of::<V4l2Capability>() == 104);
const _: () = assert!(size_of::<V4l2FmtDesc>() == 64);
const _: () = assert!(size_of::<V4l2PixFormat>() == 48);
const _: () = assert!(size_of::<V4l2Format>() == 208);
const _: () = assert!(offset_of!(V4l2Format, pix) == 8);

#[inline]
fn copy_padded(dst: &mut [u8], src: &[u8]) {
    dst.fill(0);
    let n = src.len().min(dst.len().saturating_sub(1));
    dst[..n].copy_from_slice(&src[..n]);
}

#[inline]
fn clamp_even(v: u32, lo: u32, hi: u32) -> u32 {
    v.clamp(lo, hi) & !1u32
}

#[inline]
fn struct_as_bytes<T: Copy>(val: &T) -> &[u8] {
    unsafe { std::slice::from_raw_parts((val as *const T).cast::<u8>(), size_of::<T>()) }
}

#[inline]
fn bytes_to_struct<T: Copy>(bytes: &[u8]) -> T {
    debug_assert_eq!(bytes.len(), size_of::<T>());
    unsafe { ptr::read_unaligned(bytes.as_ptr().cast::<T>()) }
}

fn read_proc_env_var(pid: libc::pid_t, key: &[u8]) -> Option<Vec<u8>> {
    let path = format!("/proc/{pid}/environ");
    let data = std::fs::read(path).ok()?;
    for entry in data.split(|&b| b == 0) {
        if let Some(rest) = entry.strip_prefix(key) {
            if let Some(val) = rest.strip_prefix(b"=") {
                if !val.is_empty() {
                    return Some(val.to_vec());
                }
            }
        }
    }
    None
}

fn resolve_host_camera_sock(
    pid: libc::pid_t,
    rootfs_bytes: &[u8],
    paths: &PathCtx,
) -> Option<Vec<u8>> {
    use std::os::unix::ffi::OsStrExt;
    let caps_dir = read_proc_env_var(pid, b"CARACAL_CAPS_DIR")
        .or_else(|| {
            std::env::var_os("CARACAL_CAPS_DIR")
                .map(|v| v.as_bytes().to_vec())
                .filter(|v| !v.is_empty())
        })
        .unwrap_or_else(|| DEFAULT_CAPS_DIR.to_vec());

    let mut dir_len = caps_dir.len();
    while dir_len > 1 && caps_dir[dir_len - 1] == b'/' {
        dir_len -= 1;
    }
    let mut guest_sock = Vec::with_capacity(dir_len + CAMERA_SOCK_SUFFIX.len());
    if dir_len == 1 && caps_dir[0] == b'/' {
        guest_sock.extend_from_slice(CAMERA_SOCK_SUFFIX);
    } else {
        guest_sock.extend_from_slice(&caps_dir[..dir_len]);
        guest_sock.extend_from_slice(CAMERA_SOCK_SUFFIX);
    }

    let host_sock = match paths.guest_to_host(pid, libc::AT_FDCWD, &guest_sock, true) {
        Ok(p) => p,
        Err(_) if rootfs_bytes == b"/" => guest_sock,
        Err(_) => return None,
    };

    let cpath = CString::new(host_sock.as_slice()).ok()?;
    let mut st: libc::stat = unsafe { zeroed() };
    if unsafe { libc::stat(cpath.as_ptr(), &mut st) } != 0 {
        return None;
    }
    if (st.st_mode & libc::S_IFMT) != libc::S_IFSOCK {
        return None;
    }
    Some(host_sock)
}

fn make_fifo_path(rootfs_bytes: &[u8], seq: u64) -> Vec<u8> {
    let tracer_pid = unsafe { libc::getpid() };
    if rootfs_bytes == b"/" {
        format!("/tmp/caracal-vcam-{tracer_pid}-{seq}").into_bytes()
    } else {
        let trimmed = if rootfs_bytes.len() > 1 && rootfs_bytes.last() == Some(&b'/') {
            &rootfs_bytes[..rootfs_bytes.len() - 1]
        } else {
            rootfs_bytes
        };
        let mut out = Vec::with_capacity(trimmed.len() + 36);
        out.extend_from_slice(trimmed);
        out.extend_from_slice(format!("/.s/vcam-{tracer_pid}-{seq}").as_bytes());
        out
    }
}

fn connect_camera_sock(
    host_sock: &[u8],
    width: u32,
    height: u32,
    format: u32,
) -> Result<libc::c_int, i32> {
    let sun_path_off = offset_of!(libc::sockaddr_un, sun_path);
    let sun_path_len = size_of::<libc::sockaddr_un>() - sun_path_off;
    if host_sock.is_empty() || host_sock.len() >= sun_path_len {
        return Err(-libc::ENAMETOOLONG);
    }

    let mut addr: libc::sockaddr_un = unsafe { zeroed() };
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    unsafe {
        ptr::copy_nonoverlapping(
            host_sock.as_ptr(),
            addr.sun_path.as_mut_ptr().cast::<u8>(),
            host_sock.len(),
        );
    }
    let addr_len = (sun_path_off + host_sock.len() + 1) as libc::socklen_t;

    let sock_fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
    if sock_fd < 0 {
        return Err(-errno());
    }

    let rc = unsafe {
        libc::connect(
            sock_fd,
            (&addr as *const libc::sockaddr_un).cast(),
            addr_len,
        )
    };
    if rc != 0 {
        let e = -errno();
        unsafe {
            libc::close(sock_fd);
        }
        return Err(e);
    }

    let req = CameraReq {
        magic: MAGIC_CAM,
        version: PROTO_VERSION,
        flags: 0,
        width,
        height,
        format,
    };
    let bytes = struct_as_bytes(&req);
    let mut done = 0usize;
    while done < bytes.len() {
        let n = unsafe {
            libc::send(
                sock_fd,
                bytes[done..].as_ptr().cast(),
                bytes.len() - done,
                libc::MSG_NOSIGNAL,
            )
        };
        if n < 0 {
            let e = errno();
            if e == libc::EINTR {
                continue;
            }
            unsafe {
                libc::close(sock_fd);
            }
            return Err(-e);
        }
        if n == 0 {
            unsafe {
                libc::close(sock_fd);
            }
            return Err(-libc::EPIPE);
        }
        done += n as usize;
    }

    Ok(sock_fd)
}

struct PumpHandle {
    stop_wr: libc::c_int,
    thread: Option<JoinHandle<()>>,
}

impl PumpHandle {
    fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    fn stop(mut self) {
        self.stop_inner();
    }

    fn stop_inner(&mut self) {
        if self.stop_wr >= 0 {
            let b = 1u8;
            unsafe {
                let _ = libc::write(self.stop_wr, (&b as *const u8).cast(), 1);
                libc::close(self.stop_wr);
            }
            self.stop_wr = -1;
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for PumpHandle {
    fn drop(&mut self) {
        self.stop_inner();
    }
}

fn spawn_pump(
    host_sock: &[u8],
    write_fd: libc::c_int,
    width: u32,
    height: u32,
    format: u32,
) -> Result<PumpHandle, i32> {
    let sock_fd = connect_camera_sock(host_sock, width, height, format)?;
    let mut stop_pipe = [-1 as libc::c_int; 2];
    if unsafe { libc::pipe2(stop_pipe.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
        let e = -errno();
        unsafe {
            libc::close(sock_fd);
        }
        return Err(e);
    }
    let stop_rd = stop_pipe[0];
    let stop_wr = stop_pipe[1];

    let spawn_res = thread::Builder::new()
        .name("caracal-v4l2-pump".into())
        .spawn(move || {
            pump_loop(sock_fd, write_fd, stop_rd);
            unsafe {
                libc::close(sock_fd);
                libc::close(stop_rd);
            }
        });

    match spawn_res {
        Ok(thread) => Ok(PumpHandle {
            stop_wr,
            thread: Some(thread),
        }),
        Err(_) => {
            unsafe {
                libc::close(sock_fd);
                libc::close(stop_rd);
                libc::close(stop_wr);
            }
            Err(-libc::EAGAIN)
        }
    }
}

fn pump_loop(sock_fd: libc::c_int, write_fd: libc::c_int, stop_rd: libc::c_int) {
    let mut buf = vec![0u8; PUMP_BUF_LEN];
    loop {
        let mut pfds = [
            libc::pollfd {
                fd: sock_fd,
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: write_fd,
                events: 0,
                revents: 0,
            },
            libc::pollfd {
                fd: stop_rd,
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        let pr = unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as libc::nfds_t, -1) };
        if pr < 0 {
            if errno() == libc::EINTR {
                continue;
            }
            break;
        }
        if (pfds[2].revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR | libc::POLLNVAL)) != 0
        {
            break;
        }
        if (pfds[1].revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
            break;
        }
        if (pfds[0].revents & (libc::POLLERR | libc::POLLNVAL)) != 0 {
            break;
        }
        if (pfds[0].revents & (libc::POLLIN | libc::POLLHUP)) == 0 {
            continue;
        }

        let n = unsafe { libc::read(sock_fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n == 0 {
            break;
        }
        if n < 0 {
            let e = errno();
            if e == libc::EINTR || e == libc::EAGAIN || e == libc::EWOULDBLOCK {
                continue;
            }
            break;
        }

        let chunk = &buf[..n as usize];
        let mut off = 0usize;
        while off < chunk.len() {
            let wn =
                unsafe { libc::write(write_fd, chunk[off..].as_ptr().cast(), chunk.len() - off) };
            if wn > 0 {
                off += wn as usize;
                continue;
            }
            if wn == 0 {
                break;
            }
            let e = errno();
            if e == libc::EINTR {
                continue;
            }
            if e == libc::EAGAIN || e == libc::EWOULDBLOCK {
                let mut wpfds = [
                    libc::pollfd {
                        fd: write_fd,
                        events: libc::POLLOUT,
                        revents: 0,
                    },
                    libc::pollfd {
                        fd: stop_rd,
                        events: libc::POLLIN,
                        revents: 0,
                    },
                ];
                let wpr =
                    unsafe { libc::poll(wpfds.as_mut_ptr(), wpfds.len() as libc::nfds_t, -1) };
                if wpr < 0 {
                    if errno() == libc::EINTR {
                        continue;
                    }
                    return;
                }
                if (wpfds[1].revents
                    & (libc::POLLIN | libc::POLLHUP | libc::POLLERR | libc::POLLNVAL))
                    != 0
                {
                    return;
                }
                if (wpfds[0].revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
                    return;
                }
                continue;
            }
            // EPIPE or unrecoverable FIFO write error -> tear down camera.sock immediately.
            return;
        }
    }
}

fn fifo_has_no_readers(write_fd: libc::c_int) -> bool {
    if write_fd < 0 {
        return true;
    }
    let mut pfd = libc::pollfd {
        fd: write_fd,
        events: 0,
        revents: 0,
    };
    let pr = unsafe { libc::poll(&mut pfd, 1, 0) };
    pr > 0 && (pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0
}

pub struct PendingV4l2Open {
    pub fifo_path: Vec<u8>,
    host_sock_path: Vec<u8>,
    keeper_fd: libc::c_int,
}

impl PendingV4l2Open {
    fn cleanup(&mut self) {
        if self.keeper_fd >= 0 {
            unsafe {
                libc::close(self.keeper_fd);
            }
            self.keeper_fd = -1;
        }
        if !self.fifo_path.is_empty() {
            if let Ok(c) = CString::new(self.fifo_path.as_slice()) {
                unsafe {
                    libc::unlink(c.as_ptr());
                }
            }
            self.fifo_path.clear();
        }
    }
}

impl Drop for PendingV4l2Open {
    fn drop(&mut self) {
        self.cleanup();
    }
}

struct V4l2Session {
    write_fd: libc::c_int,
    host_sock_path: Vec<u8>,
    width: u32,
    height: u32,
    pixelformat: u32,
    pump: Option<PumpHandle>,
}

impl V4l2Session {
    fn new(write_fd: libc::c_int, host_sock_path: Vec<u8>) -> Self {
        Self {
            write_fd,
            host_sock_path,
            width: CAMERA_DEFAULT_WIDTH,
            height: CAMERA_DEFAULT_HEIGHT,
            pixelformat: CAMERA_FMT_YUYV,
            pump: None,
        }
    }

    fn to_pix_format(&self) -> V4l2PixFormat {
        let bpl = self.width * 2;
        V4l2PixFormat {
            width: self.width,
            height: self.height,
            pixelformat: self.pixelformat,
            field: V4L2_FIELD_NONE,
            bytesperline: bpl,
            sizeimage: bpl * self.height,
            colorspace: V4L2_COLORSPACE_SRGB,
            priv_: 0,
            flags: 0,
            ycbcr_enc: 0,
            quantization: 0,
            xfer_func: 0,
        }
    }

    fn stop_streaming(&mut self) {
        if let Some(pump) = self.pump.take() {
            pump.stop();
        }
    }

    fn ensure_streaming(&mut self) -> Result<(), i32> {
        if let Some(ref pump) = self.pump {
            if !pump.is_finished() {
                return Ok(());
            }
            self.stop_streaming();
        }
        let pump = spawn_pump(
            &self.host_sock_path,
            self.write_fd,
            self.width,
            self.height,
            self.pixelformat,
        )?;
        self.pump = Some(pump);
        Ok(())
    }

    fn handle_ioctl(&mut self, pid: libc::pid_t, cmd: u32, arg_addr: u64) -> i64 {
        match cmd {
            VIDIOC_QUERYCAP => {
                if arg_addr == 0 {
                    return -(libc::EFAULT as i64);
                }
                let mut out: V4l2Capability = unsafe { zeroed() };
                copy_padded(&mut out.driver, b"caracal_vcam");
                copy_padded(&mut out.card, b"Caracal Virtual Camera");
                copy_padded(&mut out.bus_info, b"platform:caracal");
                out.version = 1 << 16;
                out.device_caps = V4L2_CAP_VIDEO_CAPTURE | V4L2_CAP_READWRITE | V4L2_CAP_STREAMING;
                out.capabilities = out.device_caps | V4L2_CAP_DEVICE_CAPS;
                if let Err(e) = mem_write(pid, arg_addr, struct_as_bytes(&out)) {
                    return e as i64;
                }
                0
            }
            VIDIOC_ENUM_FMT => {
                if arg_addr == 0 {
                    return -(libc::EFAULT as i64);
                }
                let mut buf = [0u8; size_of::<V4l2FmtDesc>()];
                if let Err(e) = mem_read(pid, arg_addr, &mut buf) {
                    return e as i64;
                }
                let mut desc: V4l2FmtDesc = bytes_to_struct(&buf);
                if desc.typ != V4L2_BUF_TYPE_VIDEO_CAPTURE || desc.index != 0 {
                    return -(libc::EINVAL as i64);
                }
                desc.flags = 0;
                copy_padded(&mut desc.description, b"YUYV 4:2:2");
                desc.pixelformat = CAMERA_FMT_YUYV;
                desc.mbus_code = 0;
                desc.reserved = [0; 3];
                if let Err(e) = mem_write(pid, arg_addr, struct_as_bytes(&desc)) {
                    return e as i64;
                }
                0
            }
            VIDIOC_G_FMT => {
                if arg_addr == 0 {
                    return -(libc::EFAULT as i64);
                }
                let mut buf = [0u8; size_of::<V4l2Format>()];
                if let Err(e) = mem_read(pid, arg_addr, &mut buf) {
                    return e as i64;
                }
                let mut fmt: V4l2Format = bytes_to_struct(&buf);
                if fmt.typ != V4L2_BUF_TYPE_VIDEO_CAPTURE {
                    return -(libc::EINVAL as i64);
                }
                fmt.pix = self.to_pix_format();
                if let Err(e) = mem_write(pid, arg_addr, struct_as_bytes(&fmt)) {
                    return e as i64;
                }
                0
            }
            VIDIOC_S_FMT => {
                if arg_addr == 0 {
                    return -(libc::EFAULT as i64);
                }
                let mut buf = [0u8; size_of::<V4l2Format>()];
                if let Err(e) = mem_read(pid, arg_addr, &mut buf) {
                    return e as i64;
                }
                let mut fmt: V4l2Format = bytes_to_struct(&buf);
                if fmt.typ != V4L2_BUF_TYPE_VIDEO_CAPTURE {
                    return -(libc::EINVAL as i64);
                }
                let new_w = clamp_even(fmt.pix.width, CAMERA_MIN_WIDTH, CAMERA_MAX_WIDTH);
                let new_h = clamp_even(fmt.pix.height, CAMERA_MIN_HEIGHT, CAMERA_MAX_HEIGHT);
                let changed = self.width != new_w
                    || self.height != new_h
                    || self.pixelformat != CAMERA_FMT_YUYV;
                if changed {
                    self.stop_streaming();
                    self.width = new_w;
                    self.height = new_h;
                    self.pixelformat = CAMERA_FMT_YUYV;
                }
                // Lazily start streaming on S_FMT so callers using read() without
                // VIDIOC_STREAMON receive frames immediately (errors are deferred to STREAMON).
                if self.pump.is_none() {
                    let _ = self.ensure_streaming();
                }
                fmt.pix = self.to_pix_format();
                if let Err(e) = mem_write(pid, arg_addr, struct_as_bytes(&fmt)) {
                    return e as i64;
                }
                0
            }
            VIDIOC_STREAMON => {
                if arg_addr == 0 {
                    return -(libc::EFAULT as i64);
                }
                let mut buf = [0u8; 4];
                if let Err(e) = mem_read(pid, arg_addr, &mut buf) {
                    return e as i64;
                }
                if u32::from_ne_bytes(buf) != V4L2_BUF_TYPE_VIDEO_CAPTURE {
                    return -(libc::EINVAL as i64);
                }
                match self.ensure_streaming() {
                    Ok(()) => 0,
                    Err(e) => e as i64,
                }
            }
            VIDIOC_STREAMOFF => {
                if arg_addr == 0 {
                    return -(libc::EFAULT as i64);
                }
                let mut buf = [0u8; 4];
                if let Err(e) = mem_read(pid, arg_addr, &mut buf) {
                    return e as i64;
                }
                if u32::from_ne_bytes(buf) != V4L2_BUF_TYPE_VIDEO_CAPTURE {
                    return -(libc::EINVAL as i64);
                }
                self.stop_streaming();
                0
            }
            _ => -(libc::ENOTTY as i64),
        }
    }
}

impl Drop for V4l2Session {
    fn drop(&mut self) {
        self.stop_streaming();
        if self.write_fd >= 0 {
            unsafe {
                libc::close(self.write_fd);
            }
            self.write_fd = -1;
        }
    }
}

type SessionMap = HashMap<(u64, u64), Arc<Mutex<V4l2Session>>>;

pub struct V4l2Manager {
    nonempty: AtomicBool,
    next_seq: AtomicU64,
    sessions: Mutex<SessionMap>,
}

impl V4l2Manager {
    pub fn new() -> Self {
        Self {
            nonempty: AtomicBool::new(false),
            next_seq: AtomicU64::new(1),
            sessions: Mutex::new(HashMap::new()),
        }
    }

    pub fn prepare_open(
        &self,
        pid: libc::pid_t,
        rootfs_bytes: &[u8],
        paths: &PathCtx,
    ) -> Result<PendingV4l2Open, i32> {
        let host_sock_path =
            resolve_host_camera_sock(pid, rootfs_bytes, paths).ok_or(-libc::ENOENT)?;

        for _ in 0..8 {
            let seq = self.next_seq.fetch_add(1, Ordering::Relaxed);
            let fifo_path = make_fifo_path(rootfs_bytes, seq);
            let fifo_cstr = CString::new(fifo_path.as_slice()).map_err(|_| -libc::EINVAL)?;
            let _ = unsafe { libc::unlink(fifo_cstr.as_ptr()) };
            if unsafe { libc::mkfifo(fifo_cstr.as_ptr(), 0o600) } != 0 {
                let e = errno();
                if e == libc::EEXIST {
                    continue;
                }
                return Err(-e);
            }
            let keeper_fd = unsafe {
                libc::open(
                    fifo_cstr.as_ptr(),
                    libc::O_RDWR | libc::O_NONBLOCK | libc::O_CLOEXEC,
                )
            };
            if keeper_fd < 0 {
                let e = -errno();
                unsafe {
                    libc::unlink(fifo_cstr.as_ptr());
                }
                return Err(e);
            }
            return Ok(PendingV4l2Open {
                fifo_path,
                host_sock_path,
                keeper_fd,
            });
        }
        Err(-libc::EEXIST)
    }

    pub fn finish_open(&self, mut pending: PendingV4l2Open, tracee_fd: i64) {
        if tracee_fd < 0 {
            pending.cleanup();
            return;
        }
        let Ok(fifo_cstr) = CString::new(pending.fifo_path.as_slice()) else {
            pending.cleanup();
            return;
        };
        // Open writer end before closing keeper/unlinking so FIFO stays valid.
        let write_fd = unsafe {
            libc::open(
                fifo_cstr.as_ptr(),
                libc::O_WRONLY | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        };
        pending.cleanup();
        if write_fd < 0 {
            return;
        }
        unsafe {
            let _ = libc::fcntl(write_fd, F_SETPIPE_SZ, FIFO_PIPE_SIZE);
        }
        let mut st: libc::stat = unsafe { zeroed() };
        if unsafe { libc::fstat(write_fd, &mut st) } != 0 {
            unsafe {
                libc::close(write_fd);
            }
            return;
        }
        #[allow(clippy::unnecessary_cast)]
        let key = (st.st_dev as u64, st.st_ino as u64);
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        sessions.retain(|_, s| {
            let Ok(guard) = s.try_lock() else {
                return true;
            };
            !fifo_has_no_readers(guard.write_fd)
        });
        sessions.insert(
            key,
            Arc::new(Mutex::new(V4l2Session::new(
                write_fd,
                std::mem::take(&mut pending.host_sock_path),
            ))),
        );
        self.nonempty.store(true, Ordering::Release);
    }

    pub fn handle_ioctl(
        &self,
        pid: libc::pid_t,
        fd: libc::c_int,
        cmd: u32,
        arg_addr: u64,
    ) -> Option<i64> {
        if fd < 0 || !self.nonempty.load(Ordering::Acquire) {
            return None;
        }
        let proc_fd = format!("/proc/{pid}/fd/{fd}");
        let cpath = CString::new(proc_fd).ok()?;
        let mut st: libc::stat = unsafe { zeroed() };
        if unsafe { libc::stat(cpath.as_ptr(), &mut st) } != 0 {
            return None;
        }
        #[allow(clippy::unnecessary_cast)]
        let key = (st.st_dev as u64, st.st_ino as u64);
        let session = {
            let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let found = sessions.get(&key).cloned();
            if found.is_none() {
                sessions.retain(|_, s| {
                    let Ok(guard) = s.try_lock() else {
                        return true;
                    };
                    !fifo_has_no_readers(guard.write_fd)
                });
                if sessions.is_empty() {
                    self.nonempty.store(false, Ordering::Release);
                }
            }
            found?
        };
        let mut guard = session.lock().unwrap_or_else(|e| e.into_inner());
        Some(guard.handle_ioctl(pid, cmd, arg_addr))
    }
}

impl Default for V4l2Manager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::os::unix::net::UnixListener;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    fn pattern_byte(idx: usize) -> u8 {
        ((idx.wrapping_mul(37).wrapping_add(0x5A)) & 0xFF) as u8
    }

    #[test]
    fn v4l2_state_defaults_and_format_calc() {
        let sess = V4l2Session::new(-1, Vec::new());
        assert_eq!(sess.width, CAMERA_DEFAULT_WIDTH);
        assert_eq!(sess.height, CAMERA_DEFAULT_HEIGHT);
        assert_eq!(sess.pixelformat, CAMERA_FMT_YUYV);

        let pix = sess.to_pix_format();
        assert_eq!(pix.width, 640);
        assert_eq!(pix.height, 480);
        assert_eq!(pix.bytesperline, 1280);
        assert_eq!(pix.sizeimage, 640 * 480 * 2);
        assert_eq!(pix.field, V4L2_FIELD_NONE);
        assert_eq!(pix.colorspace, V4L2_COLORSPACE_SRGB);

        assert_eq!(clamp_even(10, CAMERA_MIN_WIDTH, CAMERA_MAX_WIDTH), 160);
        assert_eq!(clamp_even(641, CAMERA_MIN_WIDTH, CAMERA_MAX_WIDTH), 640);
        assert_eq!(clamp_even(9999, CAMERA_MIN_WIDTH, CAMERA_MAX_WIDTH), 1920);
        assert_eq!(clamp_even(121, CAMERA_MIN_HEIGHT, CAMERA_MAX_HEIGHT), 120);
    }

    #[test]
    fn fifo_pump_streams_chunks_and_tears_down_on_close() {
        unsafe {
            libc::signal(libc::SIGPIPE, libc::SIG_IGN);
        }
        let ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("caracal-v4l2-unit-{}-{ns}", unsafe {
            libc::getpid()
        }));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let sock_path = dir.join("camera.sock");
        let listener = UnixListener::bind(&sock_path).expect("bind mock socket");

        const FRAME_LEN: usize = 640 * 480 * 2;
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .expect("timeout");
            let mut req_bytes = [0u8; size_of::<CameraReq>()];
            stream.read_exact(&mut req_bytes).expect("read req");
            let req: CameraReq = bytes_to_struct(&req_bytes);
            assert_eq!(req.magic, MAGIC_CAM);
            assert_eq!(req.version, PROTO_VERSION);
            assert_eq!(req.width, 640);
            assert_eq!(req.height, 480);
            assert_eq!(req.format, CAMERA_FMT_YUYV);

            let frame: Vec<u8> = (0..FRAME_LEN).map(pattern_byte).collect();
            let chunks = [4096usize, 17_321, 65_536, 999];
            let mut off = 0usize;
            let mut ci = 0usize;
            while off < frame.len() {
                let step = chunks[ci % chunks.len()].min(frame.len() - off);
                stream.write_all(&frame[off..off + step]).expect("write");
                off += step;
                ci += 1;
            }
            let mut eof = [0u8; 8];
            let n = stream.read(&mut eof).expect("eof read");
            assert_eq!(n, 0, "expected immediate EOF on reader close");
        });

        let fifo_path = dir.join("vcam.fifo");
        let fifo_c = CString::new(fifo_path.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo_c.as_ptr(), 0o600) }, 0);
        let read_fd = unsafe { libc::open(fifo_c.as_ptr(), libc::O_RDONLY | libc::O_NONBLOCK) };
        assert!(read_fd >= 0);
        // Clear O_NONBLOCK for straightforward full-frame read.
        let fl = unsafe { libc::fcntl(read_fd, libc::F_GETFL) };
        assert_eq!(
            unsafe { libc::fcntl(read_fd, libc::F_SETFL, fl & !libc::O_NONBLOCK) },
            0
        );
        let write_fd = unsafe { libc::open(fifo_c.as_ptr(), libc::O_WRONLY | libc::O_NONBLOCK) };
        assert!(write_fd >= 0);
        let _ = std::fs::remove_file(&fifo_path);

        let mut sess = V4l2Session::new(write_fd, sock_path.to_str().unwrap().as_bytes().to_vec());
        sess.ensure_streaming().expect("start pump");

        let mut got = vec![0u8; FRAME_LEN];
        let mut read_off = 0usize;
        while read_off < FRAME_LEN {
            let n = unsafe {
                libc::read(
                    read_fd,
                    got[read_off..].as_mut_ptr().cast(),
                    FRAME_LEN - read_off,
                )
            };
            assert!(n > 0, "short read: n={n} errno={}", errno());
            read_off += n as usize;
        }
        for (i, &b) in got.iter().enumerate() {
            assert_eq!(b, pattern_byte(i), "mismatch at {i}");
        }

        // Closing reader fd must cause the pump to detect POLLERR and close camera.sock.
        unsafe {
            libc::close(read_fd);
        }
        server.join().expect("server thread panicked");
        drop(sess);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn streamoff_closes_camera_sock_while_fifo_stays_open() {
        unsafe {
            libc::signal(libc::SIGPIPE, libc::SIG_IGN);
        }
        let ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("caracal-v4l2-streamoff-{}-{ns}", unsafe {
            libc::getpid()
        }));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let sock_path = dir.join("camera.sock");
        let listener = UnixListener::bind(&sock_path).expect("bind mock socket");

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .expect("timeout");
            let mut req_bytes = [0u8; size_of::<CameraReq>()];
            stream.read_exact(&mut req_bytes).expect("read req");
            let mut eof = [0u8; 8];
            let n = stream.read(&mut eof).expect("eof read");
            assert_eq!(n, 0, "expected EOF on STREAMOFF");
        });

        let fifo_path = dir.join("vcam.fifo");
        let fifo_c = CString::new(fifo_path.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo_c.as_ptr(), 0o600) }, 0);
        let read_fd = unsafe { libc::open(fifo_c.as_ptr(), libc::O_RDONLY | libc::O_NONBLOCK) };
        assert!(read_fd >= 0);
        let write_fd = unsafe { libc::open(fifo_c.as_ptr(), libc::O_WRONLY | libc::O_NONBLOCK) };
        assert!(write_fd >= 0);
        let _ = std::fs::remove_file(&fifo_path);

        let mut sess = V4l2Session::new(write_fd, sock_path.to_str().unwrap().as_bytes().to_vec());
        sess.ensure_streaming().expect("start pump");
        sess.stop_streaming();
        server.join().expect("server thread panicked");
        // FIFO reader end is still valid and open.
        assert!(!fifo_has_no_readers(sess.write_fd));
        unsafe {
            libc::close(read_fd);
        }
        drop(sess);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
