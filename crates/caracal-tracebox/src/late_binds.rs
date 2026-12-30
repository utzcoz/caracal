use crate::path_translate::PathCtx;

use std::ffi::CString;
use std::mem::{offset_of, size_of, zeroed};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::io::RawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

pub const PROTO_VERSION: u16 = 1;
pub const MAGIC_BIND: u32 = 0x424C_5243; // "CRLB"
pub const BIND_OP_ADD: u16 = 1;
pub const BIND_OP_REMOVE: u16 = 2;
pub const BIND_FLAG_READONLY: u32 = 1;
pub const MAX_BIND_PATH_LEN: usize = 4096;

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct BindMountReq {
    pub magic: u32,
    pub version: u16,
    pub op: u16,
    pub flags: u32,
    pub host_len: u32,
    pub guest_len: u32,
    pub reserved: u32,
}

const _: () = assert!(size_of::<BindMountReq>() == 24);

fn last_errno() -> i32 {
    std::io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EIO)
}

fn check_peercred(sock_fd: RawFd, expected_uid: u32) -> Result<(), i32> {
    let mut cred: libc::ucred = unsafe { zeroed() };
    let mut len = size_of::<libc::ucred>() as libc::socklen_t;
    let rc = unsafe {
        libc::getsockopt(
            sock_fd,
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    if rc != 0 {
        return Err(-last_errno());
    }
    if len as usize != size_of::<libc::ucred>() || cred.uid != expected_uid {
        return Err(-libc::EACCES);
    }
    Ok(())
}

fn set_io_timeouts(fd: RawFd, secs: libc::time_t) {
    let tv = libc::timeval {
        tv_sec: secs,
        tv_usec: 0,
    };
    unsafe {
        let _ = libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_RCVTIMEO,
            (&tv as *const libc::timeval).cast(),
            size_of::<libc::timeval>() as libc::socklen_t,
        );
        let _ = libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_SNDTIMEO,
            (&tv as *const libc::timeval).cast(),
            size_of::<libc::timeval>() as libc::socklen_t,
        );
    }
}

fn read_exact_fd(fd: RawFd, buf: &mut [u8]) -> Result<(), i32> {
    let mut done = 0usize;
    while done < buf.len() {
        let n = unsafe { libc::read(fd, buf[done..].as_mut_ptr().cast(), buf.len() - done) };
        if n < 0 {
            let e = last_errno();
            if e == libc::EINTR {
                continue;
            }
            return Err(-e);
        }
        if n == 0 {
            return Err(-libc::EPIPE);
        }
        done += n as usize;
    }
    Ok(())
}

fn write_all_fd(fd: RawFd, buf: &[u8]) -> Result<(), i32> {
    let mut done = 0usize;
    while done < buf.len() {
        let n = unsafe {
            libc::send(
                fd,
                buf[done..].as_ptr().cast(),
                buf.len() - done,
                libc::MSG_NOSIGNAL,
            )
        };
        if n < 0 {
            let e = last_errno();
            if e == libc::EINTR {
                continue;
            }
            return Err(-e);
        }
        if n == 0 {
            return Err(-libc::EPIPE);
        }
        done += n as usize;
    }
    Ok(())
}

fn parse_req(bytes: &[u8; size_of::<BindMountReq>()]) -> BindMountReq {
    unsafe { std::ptr::read_unaligned(bytes.as_ptr().cast::<BindMountReq>()) }
}

fn validate_path_bytes(bytes: &[u8]) -> Result<(), i32> {
    if bytes.is_empty() || bytes.len() > MAX_BIND_PATH_LEN {
        return Err(-libc::EINVAL);
    }
    if bytes[0] != b'/' || bytes.contains(&0) {
        return Err(-libc::EINVAL);
    }
    Ok(())
}

fn handle_client(fd: RawFd, expected_uid: u32, paths: &Arc<Mutex<PathCtx>>) -> i32 {
    set_io_timeouts(fd, 2);

    if let Err(e) = check_peercred(fd, expected_uid) {
        return e;
    }

    let mut hdr_buf = [0u8; size_of::<BindMountReq>()];
    if let Err(e) = read_exact_fd(fd, &mut hdr_buf) {
        return e;
    }
    let req = parse_req(&hdr_buf);
    if req.magic != MAGIC_BIND {
        return -libc::EPROTO;
    }
    if req.version != PROTO_VERSION {
        return -libc::EPROTONOSUPPORT;
    }
    if req.op != BIND_OP_ADD && req.op != BIND_OP_REMOVE {
        return -libc::EINVAL;
    }

    let host_len = req.host_len as usize;
    let guest_len = req.guest_len as usize;
    if host_len > MAX_BIND_PATH_LEN || guest_len > MAX_BIND_PATH_LEN {
        return -libc::EMSGSIZE;
    }
    if guest_len == 0 {
        return -libc::EINVAL;
    }
    if req.op == BIND_OP_ADD && host_len == 0 {
        return -libc::EINVAL;
    }

    let mut host = vec![0u8; host_len];
    if host_len > 0 {
        if let Err(e) = read_exact_fd(fd, &mut host) {
            return e;
        }
    }
    let mut guest = vec![0u8; guest_len];
    if let Err(e) = read_exact_fd(fd, &mut guest) {
        return e;
    }

    if let Err(e) = validate_path_bytes(&guest) {
        return e;
    }
    if req.op == BIND_OP_ADD {
        if let Err(e) = validate_path_bytes(&host) {
            return e;
        }
    }

    let Ok(gnorm) = crate::path_translate::path_normalize(&guest) else {
        return -libc::EINVAL;
    };
    if gnorm == b"/" {
        return -libc::EINVAL;
    }

    let mut ctx = paths.lock().unwrap_or_else(|e| e.into_inner());
    let res = match req.op {
        BIND_OP_ADD => {
            let readonly = (req.flags & BIND_FLAG_READONLY) != 0;
            ctx.add_bind_with_flags(&host, &guest, readonly)
        }
        BIND_OP_REMOVE => ctx.remove_bind(&guest),
        _ => Err(-libc::EINVAL),
    };
    match res {
        Ok(()) => 0,
        Err(e) => e,
    }
}

fn bind_unix_listener(path: &Path) -> Result<RawFd, i32> {
    let raw = path.as_os_str().as_bytes();
    let sun_path_off = offset_of!(libc::sockaddr_un, sun_path);
    let sun_size = size_of::<libc::sockaddr_un>();
    let sun_path_len = sun_size - sun_path_off;
    if raw.is_empty() || raw.len() >= sun_path_len {
        return Err(-libc::ENAMETOOLONG);
    }
    let cpath = CString::new(raw).map_err(|_| -libc::EINVAL)?;

    let fd = unsafe {
        libc::socket(
            libc::AF_UNIX,
            libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            0,
        )
    };
    if fd < 0 {
        return Err(-last_errno());
    }

    unsafe {
        let _ = libc::unlink(cpath.as_ptr());
    }

    let mut addr: libc::sockaddr_un = unsafe { zeroed() };
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    unsafe {
        std::ptr::copy_nonoverlapping(
            raw.as_ptr(),
            addr.sun_path.as_mut_ptr().cast::<u8>(),
            raw.len(),
        );
    }
    let addr_len = (sun_path_off + raw.len() + 1) as libc::socklen_t;

    if unsafe { libc::bind(fd, (&addr as *const libc::sockaddr_un).cast(), addr_len) } != 0 {
        let e = -last_errno();
        unsafe {
            libc::close(fd);
        }
        return Err(e);
    }

    if unsafe { libc::chmod(cpath.as_ptr(), 0o600) } != 0 {
        let e = -last_errno();
        unsafe {
            libc::unlink(cpath.as_ptr());
            libc::close(fd);
        }
        return Err(e);
    }

    if unsafe { libc::listen(fd, 16) } != 0 {
        let e = -last_errno();
        unsafe {
            libc::unlink(cpath.as_ptr());
            libc::close(fd);
        }
        return Err(e);
    }

    Ok(fd)
}

pub struct LateBindServer {
    sock_path: PathBuf,
    stop: Arc<AtomicBool>,
    wake_wr: RawFd,
    thread: Option<JoinHandle<()>>,
}

impl LateBindServer {
    pub fn start(
        sock_path: PathBuf,
        paths: Arc<Mutex<PathCtx>>,
        verbose: bool,
    ) -> Result<Self, i32> {
        let listen_fd = bind_unix_listener(&sock_path)?;

        let mut pipe_fds = [0 as RawFd; 2];
        if unsafe { libc::pipe2(pipe_fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) } != 0 {
            let e = -last_errno();
            unsafe {
                libc::close(listen_fd);
            }
            let _ = std::fs::remove_file(&sock_path);
            return Err(e);
        }
        let wake_rd = pipe_fds[0];
        let wake_wr = pipe_fds[1];
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let expected_uid = unsafe { libc::getuid() };

        let thread = thread::spawn(move || {
            let mut pfds = [
                libc::pollfd {
                    fd: listen_fd,
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: wake_rd,
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];

            while !stop_bg.load(Ordering::Acquire) {
                pfds[0].revents = 0;
                pfds[1].revents = 0;
                let prc = unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as libc::nfds_t, -1) };
                if prc < 0 {
                    if last_errno() == libc::EINTR {
                        continue;
                    }
                    break;
                }
                if (pfds[1].revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR)) != 0 {
                    break;
                }
                if (pfds[0].revents & libc::POLLIN) != 0 {
                    loop {
                        let client = unsafe {
                            libc::accept4(
                                listen_fd,
                                std::ptr::null_mut(),
                                std::ptr::null_mut(),
                                libc::SOCK_CLOEXEC,
                            )
                        };
                        if client < 0 {
                            let e = last_errno();
                            if e == libc::EINTR {
                                continue;
                            }
                            break;
                        }
                        let status = handle_client(client, expected_uid, &paths);
                        if verbose {
                            safe_eprintln!("caracal-tracebox: late-bind rpc status={status}");
                        }
                        let _ = write_all_fd(client, &status.to_le_bytes());
                        unsafe {
                            libc::close(client);
                        }
                    }
                }
            }

            unsafe {
                libc::close(listen_fd);
                libc::close(wake_rd);
            }
        });

        Ok(Self {
            sock_path,
            stop,
            wake_wr,
            thread: Some(thread),
        })
    }
}

impl Drop for LateBindServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let b = 1u8;
        unsafe {
            let _ = libc::write(self.wake_wr, (&b as *const u8).cast(), 1);
            libc::close(self.wake_wr);
        }
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
        let _ = std::fs::remove_file(&self.sock_path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixStream;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn send_rpc(sock: &Path, req: BindMountReq, host: &[u8], guest: &[u8]) -> i32 {
        let mut s = UnixStream::connect(sock).expect("connect late-binds sock");
        let hdr = unsafe {
            std::slice::from_raw_parts(
                (&req as *const BindMountReq).cast::<u8>(),
                size_of::<BindMountReq>(),
            )
        };
        let mut msg = Vec::with_capacity(hdr.len() + host.len() + guest.len());
        msg.extend_from_slice(hdr);
        msg.extend_from_slice(host);
        msg.extend_from_slice(guest);
        if let Err(e) = s.write_all(&msg) {
            if !matches!(
                e.kind(),
                std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset
            ) {
                panic!("write rpc: {e}");
            }
        }
        let mut resp = [0u8; 4];
        s.read_exact(&mut resp).expect("read status");
        i32::from_le_bytes(resp)
    }

    fn unique_sock_path(tag: &str) -> PathBuf {
        let ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        std::env::temp_dir().join(format!("caracal-lb-{tag}-{}-{ns}.sock", unsafe {
            libc::getpid()
        }))
    }

    #[test]
    fn late_bind_socket_roundtrip_and_validation() {
        let sock = unique_sock_path("rt");
        let ctx = PathCtx::new(b"/tmp").expect("PathCtx::new");
        let paths = Arc::new(Mutex::new(ctx));
        let pid = unsafe { libc::getpid() };

        {
            let _srv =
                LateBindServer::start(sock.clone(), Arc::clone(&paths), false).expect("start");
            let mode = std::fs::metadata(&sock).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);

            // ADD read-only bind.
            let host = b"/etc";
            let guest = b"/mnt/ro_etc";
            let req_add = BindMountReq {
                magic: MAGIC_BIND,
                version: PROTO_VERSION,
                op: BIND_OP_ADD,
                flags: BIND_FLAG_READONLY,
                host_len: host.len() as u32,
                guest_len: guest.len() as u32,
                reserved: 0,
            };
            assert_eq!(send_rpc(&sock, req_add, host, guest), 0);
            assert_eq!(
                paths.lock().unwrap().guest_to_host_ex(
                    pid,
                    libc::AT_FDCWD,
                    b"/mnt/ro_etc/hosts",
                    false
                ),
                Ok((b"/etc/hosts".to_vec(), true))
            );

            // Bad magic -> -EPROTO.
            let mut bad = req_add;
            bad.magic = 0xDEAD_BEEF;
            assert_eq!(send_rpc(&sock, bad, host, guest), -libc::EPROTO);

            // Bad version -> -EPROTONOSUPPORT.
            let mut bad_ver = req_add;
            bad_ver.version = 99;
            assert_eq!(
                send_rpc(&sock, bad_ver, host, guest),
                -libc::EPROTONOSUPPORT
            );

            // Oversized host_len -> -EMSGSIZE.
            let mut big = req_add;
            big.host_len = (MAX_BIND_PATH_LEN + 1) as u32;
            assert_eq!(send_rpc(&sock, big, &[], &[]), -libc::EMSGSIZE);

            // Relative guest path -> -EINVAL.
            let rel = b"relative/path";
            let mut rel_req = req_add;
            rel_req.guest_len = rel.len() as u32;
            assert_eq!(send_rpc(&sock, rel_req, host, rel), -libc::EINVAL);

            // REMOVE bind (empty host_len allowed).
            let req_rm = BindMountReq {
                magic: MAGIC_BIND,
                version: PROTO_VERSION,
                op: BIND_OP_REMOVE,
                flags: 0,
                host_len: 0,
                guest_len: guest.len() as u32,
                reserved: 0,
            };
            assert_eq!(send_rpc(&sock, req_rm, &[], guest), 0);
            assert_eq!(send_rpc(&sock, req_rm, &[], guest), -libc::ENOENT);
        }

        // Socket must be unlinked on server drop.
        assert!(!sock.exists());
    }

    #[test]
    fn late_bind_validation_rejects_bad_ops_nul_and_truncated_clients() {
        let sock = unique_sock_path("val");
        let ctx = PathCtx::new(b"/tmp").expect("PathCtx::new");
        let paths = Arc::new(Mutex::new(ctx));
        let _srv = LateBindServer::start(sock.clone(), Arc::clone(&paths), false).expect("start");

        let base = BindMountReq {
            magic: MAGIC_BIND,
            version: PROTO_VERSION,
            op: BIND_OP_ADD,
            flags: 0,
            host_len: 4,
            guest_len: 4,
            reserved: 0,
        };

        // Unknown op -> -EINVAL.
        assert_eq!(
            send_rpc(&sock, BindMountReq { op: 99, ..base }, b"/etc", b"/mnt"),
            -libc::EINVAL
        );

        // NUL byte inside host or guest path -> -EINVAL.
        assert_eq!(send_rpc(&sock, base, b"/e\0c", b"/mnt"), -libc::EINVAL);
        assert_eq!(send_rpc(&sock, base, b"/etc", b"/m\0t"), -libc::EINVAL);

        // Relative host path -> -EINVAL.
        let rel_host = b"rel/path";
        assert_eq!(
            send_rpc(
                &sock,
                BindMountReq {
                    host_len: rel_host.len() as u32,
                    ..base
                },
                rel_host,
                b"/mnt"
            ),
            -libc::EINVAL
        );

        // Oversized guest path -> -EMSGSIZE.
        assert_eq!(
            send_rpc(
                &sock,
                BindMountReq {
                    guest_len: (MAX_BIND_PATH_LEN + 1) as u32,
                    ..base
                },
                b"/etc",
                &[]
            ),
            -libc::EMSGSIZE
        );

        // Remove "/" -> -EINVAL.
        assert_eq!(
            send_rpc(
                &sock,
                BindMountReq {
                    op: BIND_OP_REMOVE,
                    host_len: 0,
                    guest_len: 1,
                    ..base
                },
                &[],
                b"/"
            ),
            -libc::EINVAL
        );

        // Truncated header disconnect must not crash server.
        {
            let mut trunc = UnixStream::connect(&sock).expect("connect trunc");
            trunc.write_all(&[1, 2, 3]).expect("write trunc");
        }
        assert_eq!(send_rpc(&sock, base, b"/etc", b"/mnt"), 0);
    }
}
