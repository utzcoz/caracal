//! Virtual `/dev/video0` V4L2 camera bridge for `LD_PRELOAD` guests.
//!
//! Interposes `open`, `open64`, `openat`, `openat64`, `close`, `ioctl`, and
//! `read` ONLY when opening `/dev/video0` or operating on a tracked virtual
//! V4L2 file descriptor. Every other path/fd is forwarded straight to the next
//! symbol in the dynamic link chain via `dlsym(RTLD_NEXT, ...)`.
//!
//! Streaming connects to `$CARACAL_CAPS_DIR/camera.sock` (default
//! `/run/caracal-host/caps/camera.sock`), sends a 20-byte `CameraReq` (`CRCM`),
//! reads raw `YUYV` frames, and closes the socket immediately on
//! `VIDIOC_STREAMOFF` or `close()` so the host clears its privacy indicator.

#![allow(unknown_lints, invalid_runtime_symbol_definitions)]

use core::cell::UnsafeCell;
use core::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void, CStr};
use core::mem::{offset_of, size_of, zeroed};
use core::ptr;
use core::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};

use crate::{c_strlen, get_errno, set_errno, FutexGuard, FutexMutex};

const PROTO_VERSION: u16 = 1;
const MAGIC_CAM: u32 = 0x4D43_5243; // "CRCM"
const CAMERA_FMT_YUYV: u32 = 0x5659_5559;
const CAMERA_DEFAULT_WIDTH: u32 = 640;
const CAMERA_DEFAULT_HEIGHT: u32 = 480;
const CAMERA_MIN_WIDTH: u32 = 160;
const CAMERA_MIN_HEIGHT: u32 = 120;
const CAMERA_MAX_WIDTH: u32 = 1920;
const CAMERA_MAX_HEIGHT: u32 = 1080;

const DEFAULT_CAMERA_SOCK: &[u8] = b"/run/caracal-host/caps/camera.sock";
const CAMERA_SOCK_SUFFIX: &[u8] = b"/camera.sock";
const VDEV_PATH: &[u8] = b"/dev/video0";
const MAX_V4L2_FDS: usize = 32;

// Linux 64-bit (x86_64 & aarch64) V4L2 ioctl request numbers.
const VIDIOC_QUERYCAP: c_ulong = 0x8068_5600;
const VIDIOC_ENUM_FMT: c_ulong = 0xC040_5602;
const VIDIOC_G_FMT: c_ulong = 0xC0D0_5604;
const VIDIOC_S_FMT: c_ulong = 0xC0D0_5605;
const VIDIOC_STREAMON: c_ulong = 0x4004_5612;
const VIDIOC_STREAMOFF: c_ulong = 0x4004_5613;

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

#[derive(Copy, Clone)]
struct V4l2FdState {
    used: bool,
    vfd: c_int,
    sock_fd: c_int,
    width: u32,
    height: u32,
    pixelformat: u32,
}

impl V4l2FdState {
    const fn empty() -> Self {
        Self {
            used: false,
            vfd: -1,
            sock_fd: -1,
            width: CAMERA_DEFAULT_WIDTH,
            height: CAMERA_DEFAULT_HEIGHT,
            pixelformat: CAMERA_FMT_YUYV,
        }
    }

    fn frame_len(&self) -> usize {
        (self.width as usize) * (self.height as usize) * 2
    }

    fn to_pix_format(self) -> V4l2PixFormat {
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
}

struct SyncV4l2Table(UnsafeCell<[V4l2FdState; MAX_V4L2_FDS]>);
unsafe impl Sync for SyncV4l2Table {}

static G_V4L2_LOCK: FutexMutex = FutexMutex::new();
static G_V4L2_TABLE: SyncV4l2Table =
    SyncV4l2Table(UnsafeCell::new([V4l2FdState::empty(); MAX_V4L2_FDS]));
static G_V4L2_COUNT: AtomicUsize = AtomicUsize::new(0);

static REAL_OPEN: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
static REAL_OPEN64: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
static REAL_OPENAT: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
static REAL_OPENAT64: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
static REAL_CLOSE: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
static REAL_IOCTL: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
static REAL_READ: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());

type OpenFn = unsafe extern "C" fn(*const c_char, c_int, c_uint) -> c_int;
type OpenatFn = unsafe extern "C" fn(c_int, *const c_char, c_int, c_uint) -> c_int;
type CloseFn = unsafe extern "C" fn(c_int) -> c_int;
type IoctlFn = unsafe extern "C" fn(c_int, c_ulong, usize) -> c_int;
type ReadFn = unsafe extern "C" fn(c_int, *mut c_void, libc::size_t) -> libc::ssize_t;

#[inline]
unsafe fn resolve_next(slot: &AtomicPtr<c_void>, sym: &CStr) -> *mut c_void {
    let cached = slot.load(Ordering::Acquire);
    if !cached.is_null() {
        return cached;
    }
    let ptr = libc::dlsym(libc::RTLD_NEXT, sym.as_ptr());
    if !ptr.is_null() {
        slot.store(ptr, Ordering::Release);
    }
    ptr
}

#[inline]
unsafe fn sys_open_dev_null() -> c_int {
    libc::syscall(
        libc::SYS_openat,
        libc::AT_FDCWD,
        c"/dev/null".as_ptr(),
        libc::O_RDONLY | libc::O_CLOEXEC,
        0 as c_uint,
    ) as c_int
}

#[inline]
unsafe fn sys_close(fd: c_int) -> c_int {
    libc::syscall(libc::SYS_close, fd) as c_int
}

#[inline]
unsafe fn sys_read(fd: c_int, buf: *mut c_void, count: libc::size_t) -> libc::ssize_t {
    libc::syscall(libc::SYS_read, fd, buf, count) as libc::ssize_t
}

#[inline]
unsafe fn cstr_eq(ptr: *const c_char, expected: &[u8]) -> bool {
    if ptr.is_null() {
        return false;
    }
    for (i, &b) in expected.iter().enumerate() {
        if *ptr.add(i) as u8 != b {
            return false;
        }
    }
    *ptr.add(expected.len()) == 0
}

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

unsafe fn open_virtual_video() -> c_int {
    let vfd = sys_open_dev_null();
    if vfd < 0 {
        return -1;
    }

    let _guard = FutexGuard::acquire(&G_V4L2_LOCK);
    let table = &mut *G_V4L2_TABLE.0.get();
    let Some(slot) = table.iter_mut().find(|s| !s.used) else {
        let _ = sys_close(vfd);
        set_errno(libc::EMFILE);
        return -1;
    };

    *slot = V4l2FdState::empty();
    slot.used = true;
    slot.vfd = vfd;
    G_V4L2_COUNT.fetch_add(1, Ordering::Release);
    vfd
}

fn find_slot_mut(table: &mut [V4l2FdState; MAX_V4L2_FDS], fd: c_int) -> Option<&mut V4l2FdState> {
    if fd < 0 {
        return None;
    }
    table.iter_mut().find(|s| s.used && s.vfd == fd)
}

unsafe fn is_virtual_fd(fd: c_int) -> bool {
    if fd < 0 || G_V4L2_COUNT.load(Ordering::Acquire) == 0 {
        return false;
    }
    let _guard = FutexGuard::acquire(&G_V4L2_LOCK);
    let table = &mut *G_V4L2_TABLE.0.get();
    find_slot_mut(table, fd).is_some()
}

unsafe fn build_camera_sock_path(dst: &mut [u8]) -> Result<usize, c_int> {
    let env = libc::getenv(c"CARACAL_CAPS_DIR".as_ptr());
    if !env.is_null() && *env != 0 {
        let mut dir_len = c_strlen(env);
        let dir = core::slice::from_raw_parts(env.cast::<u8>(), dir_len);
        while dir_len > 1 && dir[dir_len - 1] == b'/' {
            dir_len -= 1;
        }
        let needed = dir_len + CAMERA_SOCK_SUFFIX.len();
        if needed >= dst.len() {
            return Err(libc::ENAMETOOLONG);
        }
        dst[..dir_len].copy_from_slice(&dir[..dir_len]);
        dst[dir_len..needed].copy_from_slice(CAMERA_SOCK_SUFFIX);
        dst[needed] = 0;
        Ok(needed)
    } else {
        if DEFAULT_CAMERA_SOCK.len() >= dst.len() {
            return Err(libc::ENAMETOOLONG);
        }
        dst[..DEFAULT_CAMERA_SOCK.len()].copy_from_slice(DEFAULT_CAMERA_SOCK);
        dst[DEFAULT_CAMERA_SOCK.len()] = 0;
        Ok(DEFAULT_CAMERA_SOCK.len())
    }
}

unsafe fn connect_camera_sock(width: u32, height: u32, format: u32) -> Result<c_int, c_int> {
    let sun_path_off = offset_of!(libc::sockaddr_un, sun_path);
    let sun_path_len = size_of::<libc::sockaddr_un>() - sun_path_off;
    let mut path_buf = [0u8; 108];
    let path_len = build_camera_sock_path(&mut path_buf)?;
    if path_len >= sun_path_len {
        return Err(libc::ENAMETOOLONG);
    }

    let mut addr: libc::sockaddr_un = zeroed();
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    ptr::copy_nonoverlapping(
        path_buf.as_ptr(),
        addr.sun_path.as_mut_ptr().cast::<u8>(),
        path_len,
    );
    let addr_len = (sun_path_off + path_len + 1) as libc::socklen_t;

    let sock_fd = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0);
    if sock_fd < 0 {
        return Err(get_errno());
    }

    let rc = libc::connect(
        sock_fd,
        (&addr as *const libc::sockaddr_un).cast(),
        addr_len,
    );
    if rc != 0 {
        let e = get_errno();
        let _ = sys_close(sock_fd);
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
    let bytes = core::slice::from_raw_parts(
        (&req as *const CameraReq).cast::<u8>(),
        size_of::<CameraReq>(),
    );
    let mut done = 0usize;
    while done < bytes.len() {
        let n = libc::send(
            sock_fd,
            bytes[done..].as_ptr().cast(),
            bytes.len() - done,
            libc::MSG_NOSIGNAL,
        );
        if n < 0 {
            let e = get_errno();
            if e == libc::EINTR {
                continue;
            }
            let _ = sys_close(sock_fd);
            return Err(e);
        }
        if n == 0 {
            let _ = sys_close(sock_fd);
            return Err(libc::EPIPE);
        }
        done += n as usize;
    }

    Ok(sock_fd)
}

unsafe fn handle_v4l2_ioctl(vfd: c_int, request: c_ulong, arg: usize) -> c_int {
    let mut close_sock: c_int = -1;
    let res = match request {
        VIDIOC_QUERYCAP => {
            if arg == 0 {
                set_errno(libc::EFAULT);
                return -1;
            }
            let cap = arg as *mut V4l2Capability;
            let mut out: V4l2Capability = zeroed();
            copy_padded(&mut out.driver, b"caracal_vcam");
            copy_padded(&mut out.card, b"Caracal Virtual Camera");
            copy_padded(&mut out.bus_info, b"platform:caracal");
            out.version = 1 << 16;
            out.device_caps = V4L2_CAP_VIDEO_CAPTURE | V4L2_CAP_READWRITE | V4L2_CAP_STREAMING;
            out.capabilities = out.device_caps | V4L2_CAP_DEVICE_CAPS;
            ptr::write_unaligned(cap, out);
            0
        }
        VIDIOC_ENUM_FMT => {
            if arg == 0 {
                set_errno(libc::EFAULT);
                return -1;
            }
            let desc_ptr = arg as *mut V4l2FmtDesc;
            let mut desc = ptr::read_unaligned(desc_ptr);
            if desc.typ != V4L2_BUF_TYPE_VIDEO_CAPTURE || desc.index != 0 {
                set_errno(libc::EINVAL);
                return -1;
            }
            desc.flags = 0;
            copy_padded(&mut desc.description, b"YUYV 4:2:2");
            desc.pixelformat = CAMERA_FMT_YUYV;
            desc.mbus_code = 0;
            desc.reserved = [0; 3];
            ptr::write_unaligned(desc_ptr, desc);
            0
        }
        VIDIOC_G_FMT => {
            if arg == 0 {
                set_errno(libc::EFAULT);
                return -1;
            }
            let fmt_ptr = arg as *mut V4l2Format;
            let mut fmt = ptr::read_unaligned(fmt_ptr);
            if fmt.typ != V4L2_BUF_TYPE_VIDEO_CAPTURE {
                set_errno(libc::EINVAL);
                return -1;
            }
            let _guard = FutexGuard::acquire(&G_V4L2_LOCK);
            let table = &mut *G_V4L2_TABLE.0.get();
            let Some(slot) = find_slot_mut(table, vfd) else {
                set_errno(libc::EBADF);
                return -1;
            };
            fmt.pix = slot.to_pix_format();
            ptr::write_unaligned(fmt_ptr, fmt);
            0
        }
        VIDIOC_S_FMT => {
            if arg == 0 {
                set_errno(libc::EFAULT);
                return -1;
            }
            let fmt_ptr = arg as *mut V4l2Format;
            let mut fmt = ptr::read_unaligned(fmt_ptr);
            if fmt.typ != V4L2_BUF_TYPE_VIDEO_CAPTURE {
                set_errno(libc::EINVAL);
                return -1;
            }
            let new_w = clamp_even(fmt.pix.width, CAMERA_MIN_WIDTH, CAMERA_MAX_WIDTH);
            let new_h = clamp_even(fmt.pix.height, CAMERA_MIN_HEIGHT, CAMERA_MAX_HEIGHT);
            let _guard = FutexGuard::acquire(&G_V4L2_LOCK);
            let table = &mut *G_V4L2_TABLE.0.get();
            let Some(slot) = find_slot_mut(table, vfd) else {
                set_errno(libc::EBADF);
                return -1;
            };
            if slot.width != new_w || slot.height != new_h || slot.pixelformat != CAMERA_FMT_YUYV {
                slot.width = new_w;
                slot.height = new_h;
                slot.pixelformat = CAMERA_FMT_YUYV;
                if slot.sock_fd >= 0 {
                    close_sock = slot.sock_fd;
                    slot.sock_fd = -1;
                }
            }
            fmt.pix = slot.to_pix_format();
            ptr::write_unaligned(fmt_ptr, fmt);
            0
        }
        VIDIOC_STREAMON => {
            if arg == 0 {
                set_errno(libc::EFAULT);
                return -1;
            }
            let typ = ptr::read_unaligned(arg as *const u32);
            if typ != V4L2_BUF_TYPE_VIDEO_CAPTURE {
                set_errno(libc::EINVAL);
                return -1;
            }
            let (already_open, w, h, fmt) = {
                let _guard = FutexGuard::acquire(&G_V4L2_LOCK);
                let table = &mut *G_V4L2_TABLE.0.get();
                let Some(slot) = find_slot_mut(table, vfd) else {
                    set_errno(libc::EBADF);
                    return -1;
                };
                (slot.sock_fd >= 0, slot.width, slot.height, slot.pixelformat)
            };
            if already_open {
                return 0;
            }
            let sock = match connect_camera_sock(w, h, fmt) {
                Ok(fd) => fd,
                Err(e) => {
                    set_errno(e);
                    return -1;
                }
            };
            let _guard = FutexGuard::acquire(&G_V4L2_LOCK);
            let table = &mut *G_V4L2_TABLE.0.get();
            if let Some(slot) = find_slot_mut(table, vfd) {
                if slot.sock_fd >= 0 {
                    close_sock = sock;
                } else {
                    slot.sock_fd = sock;
                }
                0
            } else {
                close_sock = sock;
                set_errno(libc::EBADF);
                -1
            }
        }
        VIDIOC_STREAMOFF => {
            if arg == 0 {
                set_errno(libc::EFAULT);
                return -1;
            }
            let typ = ptr::read_unaligned(arg as *const u32);
            if typ != V4L2_BUF_TYPE_VIDEO_CAPTURE {
                set_errno(libc::EINVAL);
                return -1;
            }
            let _guard = FutexGuard::acquire(&G_V4L2_LOCK);
            let table = &mut *G_V4L2_TABLE.0.get();
            let Some(slot) = find_slot_mut(table, vfd) else {
                set_errno(libc::EBADF);
                return -1;
            };
            if slot.sock_fd >= 0 {
                close_sock = slot.sock_fd;
                slot.sock_fd = -1;
            }
            0
        }
        _ => {
            set_errno(libc::ENOTTY);
            -1
        }
    };
    if close_sock >= 0 {
        let _ = sys_close(close_sock);
    }
    res
}

unsafe fn handle_v4l2_read(vfd: c_int, buf: *mut c_void, count: libc::size_t) -> libc::ssize_t {
    if count == 0 {
        return 0;
    }
    if buf.is_null() {
        set_errno(libc::EFAULT);
        return -1;
    }

    let (mut sock_fd, w, h, fmt, frame_len) = {
        let _guard = FutexGuard::acquire(&G_V4L2_LOCK);
        let table = &mut *G_V4L2_TABLE.0.get();
        let Some(slot) = find_slot_mut(table, vfd) else {
            set_errno(libc::EBADF);
            return -1;
        };
        (
            slot.sock_fd,
            slot.width,
            slot.height,
            slot.pixelformat,
            slot.frame_len(),
        )
    };

    if sock_fd < 0 {
        let new_sock = match connect_camera_sock(w, h, fmt) {
            Ok(fd) => fd,
            Err(e) => {
                set_errno(e);
                return -1;
            }
        };
        let _guard = FutexGuard::acquire(&G_V4L2_LOCK);
        let table = &mut *G_V4L2_TABLE.0.get();
        if let Some(slot) = find_slot_mut(table, vfd) {
            if slot.sock_fd >= 0 {
                let _ = sys_close(new_sock);
                sock_fd = slot.sock_fd;
            } else {
                slot.sock_fd = new_sock;
                sock_fd = new_sock;
            }
        } else {
            let _ = sys_close(new_sock);
            set_errno(libc::EBADF);
            return -1;
        }
    }

    let target = count.min(frame_len);
    let out = buf.cast::<u8>();
    let mut done = 0usize;
    while done < target {
        let n = sys_read(sock_fd, out.add(done).cast(), target - done);
        if n < 0 {
            let e = get_errno();
            if e == libc::EINTR {
                continue;
            }
            if done > 0 {
                return done as libc::ssize_t;
            }
            return -1;
        }
        if n == 0 {
            break;
        }
        done += n as usize;
    }
    done as libc::ssize_t
}

unsafe fn handle_v4l2_close(vfd: c_int) -> c_int {
    let sock_fd = {
        let _guard = FutexGuard::acquire(&G_V4L2_LOCK);
        let table = &mut *G_V4L2_TABLE.0.get();
        let Some(slot) = find_slot_mut(table, vfd) else {
            return sys_close(vfd);
        };
        let s = slot.sock_fd;
        *slot = V4l2FdState::empty();
        G_V4L2_COUNT.fetch_sub(1, Ordering::Release);
        s
    };
    if sock_fd >= 0 {
        let _ = sys_close(sock_fd);
    }
    sys_close(vfd)
}

/// Interposes `open(2)` only for `/dev/video0`; forwards everything else.
///
/// # Safety
/// Matches the standard C `open(2)` contract.
#[no_mangle]
pub unsafe extern "C" fn open(pathname: *const c_char, flags: c_int, mode: c_uint) -> c_int {
    if cstr_eq(pathname, VDEV_PATH) {
        return open_virtual_video();
    }
    let ptr = resolve_next(&REAL_OPEN, c"open");
    if ptr.is_null() {
        return libc::syscall(libc::SYS_openat, libc::AT_FDCWD, pathname, flags, mode) as c_int;
    }
    let f: OpenFn = core::mem::transmute(ptr);
    f(pathname, flags, mode)
}

/// Interposes `open64(2)` only for `/dev/video0`; forwards everything else.
///
/// # Safety
/// Matches the standard C `open64(2)` contract.
#[no_mangle]
pub unsafe extern "C" fn open64(pathname: *const c_char, flags: c_int, mode: c_uint) -> c_int {
    if cstr_eq(pathname, VDEV_PATH) {
        return open_virtual_video();
    }
    let ptr = resolve_next(&REAL_OPEN64, c"open64");
    if ptr.is_null() {
        return libc::syscall(libc::SYS_openat, libc::AT_FDCWD, pathname, flags, mode) as c_int;
    }
    let f: OpenFn = core::mem::transmute(ptr);
    f(pathname, flags, mode)
}

/// Interposes `openat(2)` only for `/dev/video0`; forwards everything else.
///
/// # Safety
/// Matches the standard C `openat(2)` contract.
#[no_mangle]
pub unsafe extern "C" fn openat(
    dirfd: c_int,
    pathname: *const c_char,
    flags: c_int,
    mode: c_uint,
) -> c_int {
    if cstr_eq(pathname, VDEV_PATH) {
        return open_virtual_video();
    }
    let ptr = resolve_next(&REAL_OPENAT, c"openat");
    if ptr.is_null() {
        return libc::syscall(libc::SYS_openat, dirfd, pathname, flags, mode) as c_int;
    }
    let f: OpenatFn = core::mem::transmute(ptr);
    f(dirfd, pathname, flags, mode)
}

/// Interposes `openat64(2)` only for `/dev/video0`; forwards everything else.
///
/// # Safety
/// Matches the standard C `openat64(2)` contract.
#[no_mangle]
pub unsafe extern "C" fn openat64(
    dirfd: c_int,
    pathname: *const c_char,
    flags: c_int,
    mode: c_uint,
) -> c_int {
    if cstr_eq(pathname, VDEV_PATH) {
        return open_virtual_video();
    }
    let ptr = resolve_next(&REAL_OPENAT64, c"openat64");
    if ptr.is_null() {
        return libc::syscall(libc::SYS_openat, dirfd, pathname, flags, mode) as c_int;
    }
    let f: OpenatFn = core::mem::transmute(ptr);
    f(dirfd, pathname, flags, mode)
}

/// Interposes `close(2)` only for tracked virtual `/dev/video0` fds.
///
/// # Safety
/// Matches the standard C `close(2)` contract.
#[no_mangle]
pub unsafe extern "C" fn close(fd: c_int) -> c_int {
    if is_virtual_fd(fd) {
        return handle_v4l2_close(fd);
    }
    let ptr = resolve_next(&REAL_CLOSE, c"close");
    if ptr.is_null() {
        return sys_close(fd);
    }
    let f: CloseFn = core::mem::transmute(ptr);
    f(fd)
}

/// Interposes `ioctl(2)` only for tracked virtual `/dev/video0` fds.
///
/// # Safety
/// Matches the standard C `ioctl(2)` contract.
#[no_mangle]
pub unsafe extern "C" fn ioctl(fd: c_int, request: c_ulong, arg: usize) -> c_int {
    if is_virtual_fd(fd) {
        return handle_v4l2_ioctl(fd, request, arg);
    }
    let ptr = resolve_next(&REAL_IOCTL, c"ioctl");
    if ptr.is_null() {
        return libc::syscall(libc::SYS_ioctl, fd, request, arg) as c_long as c_int;
    }
    let f: IoctlFn = core::mem::transmute(ptr);
    f(fd, request, arg)
}

/// Interposes `read(2)` only for tracked virtual `/dev/video0` fds.
///
/// # Safety
/// Matches the standard C `read(2)` contract.
#[no_mangle]
pub unsafe extern "C" fn read(fd: c_int, buf: *mut c_void, count: libc::size_t) -> libc::ssize_t {
    if is_virtual_fd(fd) {
        return handle_v4l2_read(fd, buf, count);
    }
    let ptr = resolve_next(&REAL_READ, c"read");
    if ptr.is_null() {
        return sys_read(fd, buf, count);
    }
    let f: ReadFn = core::mem::transmute(ptr);
    f(fd, buf, count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v4l2_state_defaults_and_format_calc() {
        let st = V4l2FdState::empty();
        assert!(!st.used);
        assert_eq!(st.vfd, -1);
        assert_eq!(st.sock_fd, -1);
        assert_eq!(st.width, CAMERA_DEFAULT_WIDTH);
        assert_eq!(st.height, CAMERA_DEFAULT_HEIGHT);
        assert_eq!(st.pixelformat, CAMERA_FMT_YUYV);
        assert_eq!(st.frame_len(), 640 * 480 * 2);

        let pix = st.to_pix_format();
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
}
