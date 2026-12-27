//! Virtualizes `SCM_CREDENTIALS` ancillary data across `sendmsg`/`recvmsg`
//! so GLib/GDBus/portal/dconf callers carrying virtual UID/GID values under
//! `caracal-tracebox` do not fail with `EPERM` from the host kernel.
//!
//! Fast path: when `msg_control` is empty or contains no `SCM_CREDENTIALS`,
//! or when real host UID/GID already match virtual UID/GID, calls pass
//! straight through with zero copies and zero `/proc` reads.

#![allow(
    unknown_lints,
    invalid_runtime_symbol_definitions,
    clippy::unnecessary_cast
)]

use core::ffi::{c_int, c_uint, c_void, CStr};
use core::mem::size_of;
use core::ptr;
use core::sync::atomic::{AtomicPtr, AtomicU32, Ordering};

const MAX_CTRL_COPY: usize = 4096;
const MAX_CTRL_WORDS: usize = MAX_CTRL_COPY / size_of::<usize>();
const ID_UNSET: u32 = u32::MAX;

static REAL_UID: AtomicU32 = AtomicU32::new(ID_UNSET);
static REAL_GID: AtomicU32 = AtomicU32::new(ID_UNSET);

static REAL_SENDMSG: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
static REAL_RECVMSG: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());

type SendmsgFn = unsafe extern "C" fn(c_int, *const libc::msghdr, c_int) -> libc::ssize_t;
type RecvmsgFn = unsafe extern "C" fn(c_int, *mut libc::msghdr, c_int) -> libc::ssize_t;

#[inline]
const fn cmsg_align(len: usize) -> usize {
    let align = size_of::<usize>();
    len.saturating_add(align - 1) & !(align - 1)
}

fn parse_first_u32(bytes: &[u8]) -> Option<u32> {
    let mut i = 0usize;
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    let start = i;
    let mut val = 0u64;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        val = val
            .checked_mul(10)?
            .checked_add(u64::from(bytes[i] - b'0'))?;
        if val > u64::from(u32::MAX) {
            return None;
        }
        i += 1;
    }
    if i == start {
        None
    } else {
        Some(val as u32)
    }
}

/// Parses real `(uid, gid)` from `/proc/self/status` contents.
pub(crate) fn parse_proc_status_ids(buf: &[u8]) -> Option<(u32, u32)> {
    let mut uid = None;
    let mut gid = None;
    for line in buf.split(|&b| b == b'\n') {
        if let Some(rest) = line.strip_prefix(b"Uid:") {
            uid = parse_first_u32(rest);
        } else if let Some(rest) = line.strip_prefix(b"Gid:") {
            gid = parse_first_u32(rest);
        }
        if let (Some(u), Some(g)) = (uid, gid) {
            return Some((u, g));
        }
    }
    None
}

unsafe fn read_real_ids_uncached() -> Option<(u32, u32)> {
    let fd = libc::syscall(
        libc::SYS_openat,
        libc::AT_FDCWD,
        c"/proc/self/status".as_ptr(),
        libc::O_RDONLY | libc::O_CLOEXEC,
        0 as c_uint,
    ) as c_int;
    if fd < 0 {
        return None;
    }
    let mut buf = [0u8; 4096];
    let mut used = 0usize;
    while used < buf.len() {
        let n = libc::syscall(
            libc::SYS_read,
            fd,
            buf.as_mut_ptr().add(used),
            buf.len() - used,
        ) as isize;
        if n <= 0 {
            break;
        }
        used += n as usize;
    }
    let _ = libc::syscall(libc::SYS_close, fd);
    parse_proc_status_ids(&buf[..used])
}

#[inline]
unsafe fn get_real_ids() -> Option<(u32, u32)> {
    let u = REAL_UID.load(Ordering::Relaxed);
    let g = REAL_GID.load(Ordering::Relaxed);
    if u != ID_UNSET && g != ID_UNSET {
        return Some((u, g));
    }
    let (ru, rg) = read_real_ids_uncached()?;
    REAL_UID.store(ru, Ordering::Relaxed);
    REAL_GID.store(rg, Ordering::Relaxed);
    Some((ru, rg))
}

#[inline]
unsafe fn resolve_next(slot: &AtomicPtr<c_void>, sym: &CStr) -> *mut c_void {
    let cached = slot.load(Ordering::Acquire);
    if !cached.is_null() {
        return cached;
    }
    let p = libc::dlsym(libc::RTLD_NEXT, sym.as_ptr());
    if !p.is_null() {
        slot.store(p, Ordering::Release);
    }
    p
}

#[inline]
unsafe fn call_real_sendmsg(fd: c_int, msg: *const libc::msghdr, flags: c_int) -> libc::ssize_t {
    let fp = resolve_next(&REAL_SENDMSG, c"sendmsg");
    if !fp.is_null() {
        let f: SendmsgFn = core::mem::transmute(fp);
        f(fd, msg, flags)
    } else {
        libc::syscall(libc::SYS_sendmsg, fd, msg, flags) as libc::ssize_t
    }
}

#[inline]
unsafe fn call_real_recvmsg(fd: c_int, msg: *mut libc::msghdr, flags: c_int) -> libc::ssize_t {
    let fp = resolve_next(&REAL_RECVMSG, c"recvmsg");
    if !fp.is_null() {
        let f: RecvmsgFn = core::mem::transmute(fp);
        f(fd, msg, flags)
    } else {
        libc::syscall(libc::SYS_recvmsg, fd, msg, flags) as libc::ssize_t
    }
}

#[inline]
fn cmsg_hdr_size() -> usize {
    cmsg_align(size_of::<libc::cmsghdr>())
}

/// Returns `true` if `ctrl[..ctrl_len]` contains at least one valid `SCM_CREDENTIALS` item.
unsafe fn has_scm_credentials(ctrl: *const u8, ctrl_len: usize) -> bool {
    let hdr_sz = cmsg_hdr_size();
    let ucred_sz = size_of::<libc::ucred>();
    let mut off = 0usize;
    while let Some(hdr_end) = off.checked_add(size_of::<libc::cmsghdr>()) {
        if hdr_end > ctrl_len {
            break;
        }
        let hdr: libc::cmsghdr = ptr::read_unaligned(ctrl.add(off).cast::<libc::cmsghdr>());
        let clen = hdr.cmsg_len as usize;
        if clen < size_of::<libc::cmsghdr>() {
            break;
        }
        let Some(end) = off.checked_add(clen) else {
            break;
        };
        if end > ctrl_len {
            break;
        }
        if hdr.cmsg_level == libc::SOL_SOCKET
            && hdr.cmsg_type == libc::SCM_CREDENTIALS
            && clen >= hdr_sz.saturating_add(ucred_sz)
        {
            return true;
        }
        let step = cmsg_align(clen);
        if step == 0 {
            break;
        }
        let Some(next) = off.checked_add(step) else {
            break;
        };
        off = next;
    }
    false
}

/// Rewrites `ucred.{uid,gid}` inside `SCM_CREDENTIALS` control messages.
/// Returns `true` if any field was modified.
pub(crate) fn rewrite_cmsg_ucreds(
    ctrl: &mut [u8],
    match_uid1: u32,
    match_uid2: u32,
    to_uid: u32,
    match_gid1: u32,
    match_gid2: u32,
    to_gid: u32,
) -> bool {
    let hdr_sz = cmsg_hdr_size();
    let ucred_sz = size_of::<libc::ucred>();
    let ctrl_len = ctrl.len();
    let mut changed = false;
    let mut off = 0usize;

    while let Some(hdr_end) = off.checked_add(size_of::<libc::cmsghdr>()) {
        if hdr_end > ctrl_len {
            break;
        }
        let hdr: libc::cmsghdr =
            unsafe { ptr::read_unaligned(ctrl.as_ptr().add(off).cast::<libc::cmsghdr>()) };
        let clen = hdr.cmsg_len as usize;
        if clen < size_of::<libc::cmsghdr>() {
            break;
        }
        let Some(end) = off.checked_add(clen) else {
            break;
        };
        if end > ctrl_len {
            break;
        }
        if hdr.cmsg_level == libc::SOL_SOCKET
            && hdr.cmsg_type == libc::SCM_CREDENTIALS
            && clen >= hdr_sz.saturating_add(ucred_sz)
        {
            let cred_off = off + hdr_sz;
            if let Some(cred_end) = cred_off.checked_add(ucred_sz) {
                if cred_end <= ctrl_len {
                    let mut cred: libc::ucred = unsafe {
                        ptr::read_unaligned(ctrl.as_ptr().add(cred_off).cast::<libc::ucred>())
                    };
                    let mut item_changed = false;
                    if (cred.uid == match_uid1 || cred.uid == match_uid2) && cred.uid != to_uid {
                        cred.uid = to_uid;
                        item_changed = true;
                    }
                    if (cred.gid == match_gid1 || cred.gid == match_gid2) && cred.gid != to_gid {
                        cred.gid = to_gid;
                        item_changed = true;
                    }
                    if item_changed {
                        unsafe {
                            ptr::write_unaligned(
                                ctrl.as_mut_ptr().add(cred_off).cast::<libc::ucred>(),
                                cred,
                            );
                        }
                        changed = true;
                    }
                }
            }
        }
        let step = cmsg_align(clen);
        if step == 0 {
            break;
        }
        let Some(next) = off.checked_add(step) else {
            break;
        };
        off = next;
    }
    changed
}

/// Intercepts `sendmsg` to translate virtual `SCM_CREDENTIALS` UID/GID to the
/// real host UID/GID so the kernel accepts peer credential messages.
///
/// # Safety
/// `msg` must follow the POSIX `sendmsg(2)` contract.
#[no_mangle]
pub unsafe extern "C" fn sendmsg(
    fd: c_int,
    msg: *const libc::msghdr,
    flags: c_int,
) -> libc::ssize_t {
    if !msg.is_null() {
        let mh = &*msg;
        let ctrl_len = mh.msg_controllen as usize;
        if !mh.msg_control.is_null()
            && ctrl_len >= size_of::<libc::cmsghdr>()
            && ctrl_len <= MAX_CTRL_COPY
            && has_scm_credentials(mh.msg_control.cast::<u8>(), ctrl_len)
        {
            if let Some((real_uid, real_gid)) = get_real_ids() {
                let vuid = libc::getuid();
                let veuid = libc::geteuid();
                let vgid = libc::getgid();
                let vegid = libc::getegid();
                if real_uid != vuid || real_uid != veuid || real_gid != vgid || real_gid != vegid {
                    let mut aligned = [0usize; MAX_CTRL_WORDS];
                    let buf = core::slice::from_raw_parts_mut(
                        aligned.as_mut_ptr().cast::<u8>(),
                        ctrl_len,
                    );
                    ptr::copy_nonoverlapping(
                        mh.msg_control.cast::<u8>(),
                        buf.as_mut_ptr(),
                        ctrl_len,
                    );
                    if rewrite_cmsg_ucreds(buf, vuid, veuid, real_uid, vgid, vegid, real_gid) {
                        let mut copy = *mh;
                        copy.msg_control = buf.as_mut_ptr().cast::<c_void>();
                        return call_real_sendmsg(fd, &copy, flags);
                    }
                }
            }
        }
    }
    call_real_sendmsg(fd, msg, flags)
}

/// Intercepts `recvmsg` to translate real host `SCM_CREDENTIALS` UID/GID back
/// to the virtual UID/GID seen by guest processes.
///
/// # Safety
/// `msg` must follow the POSIX `recvmsg(2)` contract.
#[no_mangle]
pub unsafe extern "C" fn recvmsg(fd: c_int, msg: *mut libc::msghdr, flags: c_int) -> libc::ssize_t {
    let n = call_real_recvmsg(fd, msg, flags);
    if n >= 0 && !msg.is_null() {
        let mh = &mut *msg;
        let ctrl_len = mh.msg_controllen as usize;
        if !mh.msg_control.is_null()
            && ctrl_len >= size_of::<libc::cmsghdr>()
            && has_scm_credentials(mh.msg_control.cast::<u8>(), ctrl_len)
        {
            if let Some((real_uid, real_gid)) = get_real_ids() {
                let veuid = libc::geteuid();
                let vegid = libc::getegid();
                if real_uid != veuid || real_gid != vegid {
                    let buf =
                        core::slice::from_raw_parts_mut(mh.msg_control.cast::<u8>(), ctrl_len);
                    let _ = rewrite_cmsg_ucreds(
                        buf, real_uid, real_uid, veuid, real_gid, real_gid, vegid,
                    );
                }
            }
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_ucred_cmsg(pid: i32, uid: u32, gid: u32) -> Vec<u8> {
        let hdr_sz = cmsg_hdr_size();
        let data_sz = size_of::<libc::ucred>();
        let space = cmsg_align(hdr_sz + data_sz);
        let mut buf = vec![0u8; space];
        let hdr = libc::cmsghdr {
            cmsg_len: (hdr_sz + data_sz) as _,
            cmsg_level: libc::SOL_SOCKET,
            cmsg_type: libc::SCM_CREDENTIALS,
        };
        let cred = libc::ucred { pid, uid, gid };
        unsafe {
            ptr::write_unaligned(buf.as_mut_ptr().cast::<libc::cmsghdr>(), hdr);
            ptr::write_unaligned(buf.as_mut_ptr().add(hdr_sz).cast::<libc::ucred>(), cred);
        }
        buf
    }

    fn read_ucred_at(buf: &[u8], off: usize) -> libc::ucred {
        let hdr_sz = cmsg_hdr_size();
        unsafe { ptr::read_unaligned(buf.as_ptr().add(off + hdr_sz).cast::<libc::ucred>()) }
    }

    #[test]
    fn parse_status_uids_and_gids() {
        let sample = b"Name:\tapp\nState:\tS (sleeping)\nUid:\t10112\t10112\t10112\t10112\nGid:\t10112\t10112\t10112\t10112\n";
        assert_eq!(parse_proc_status_ids(sample), Some((10112, 10112)));
        assert_eq!(parse_proc_status_ids(b"Name:\tapp\n"), None);
        assert_eq!(parse_proc_status_ids(b"Uid:\tnotnum\nGid:\t0\n"), None);
    }

    #[test]
    fn rewrite_standalone_and_combined_cmsgs() {
        // Standalone SCM_CREDENTIALS: virtual 1000 -> host 10112.
        let mut single = build_ucred_cmsg(42, 1000, 1000);
        assert!(unsafe { has_scm_credentials(single.as_ptr(), single.len()) });
        assert!(rewrite_cmsg_ucreds(
            &mut single,
            1000,
            1000,
            10112,
            1000,
            1000,
            10112
        ));
        let c = read_ucred_at(&single, 0);
        assert_eq!((c.pid, c.uid, c.gid), (42, 10112, 10112));

        // Second rewrite with same target is a no-op.
        assert!(!rewrite_cmsg_ucreds(
            &mut single,
            1000,
            1000,
            10112,
            1000,
            1000,
            10112
        ));

        // Combined SCM_RIGHTS followed by SCM_CREDENTIALS.
        let hdr_sz = cmsg_hdr_size();
        let rights_space = cmsg_align(hdr_sz + size_of::<c_int>());
        let mut combined = vec![0u8; rights_space];
        let rights_hdr = libc::cmsghdr {
            cmsg_len: (hdr_sz + size_of::<c_int>()) as _,
            cmsg_level: libc::SOL_SOCKET,
            cmsg_type: libc::SCM_RIGHTS,
        };
        unsafe {
            ptr::write_unaligned(combined.as_mut_ptr().cast::<libc::cmsghdr>(), rights_hdr);
            ptr::write_unaligned(combined.as_mut_ptr().add(hdr_sz).cast::<c_int>(), 7);
        }
        combined.extend_from_slice(&build_ucred_cmsg(99, 10112, 10112));
        assert!(unsafe { has_scm_credentials(combined.as_ptr(), combined.len()) });
        assert!(rewrite_cmsg_ucreds(
            &mut combined,
            10112,
            10112,
            0,
            10112,
            10112,
            0
        ));
        let c2 = read_ucred_at(&combined, rights_space);
        assert_eq!((c2.pid, c2.uid, c2.gid), (99, 0, 0));
        let fd_back = unsafe { ptr::read_unaligned(combined.as_ptr().add(hdr_sz).cast::<c_int>()) };
        assert_eq!(fd_back, 7);
    }

    #[test]
    fn malformed_and_truncated_cmsgs_are_safe() {
        let mut empty = Vec::new();
        assert!(!unsafe { has_scm_credentials(empty.as_ptr(), 0) });
        assert!(!rewrite_cmsg_ucreds(&mut empty, 0, 0, 1, 0, 0, 1));

        let mut short = vec![0u8; 4];
        assert!(!unsafe { has_scm_credentials(short.as_ptr(), short.len()) });
        assert!(!rewrite_cmsg_ucreds(&mut short, 0, 0, 1, 0, 0, 1));

        // Zero cmsg_len must terminate cleanly without looping.
        let mut zero_len = vec![0u8; size_of::<libc::cmsghdr>() + 16];
        assert!(!unsafe { has_scm_credentials(zero_len.as_ptr(), zero_len.len()) });
        assert!(!rewrite_cmsg_ucreds(&mut zero_len, 0, 0, 1, 0, 0, 1));
    }
}
