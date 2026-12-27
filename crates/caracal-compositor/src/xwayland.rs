use caracal_proto::check_peercred;
use std::ffi::CString;
use std::io;
use std::mem::{size_of, zeroed};
use std::os::unix::io::RawFd;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::ptr;

const XWAYLAND_BIN: &str = "/usr/bin/Xwayland";
const X11_IME_SOCK_NAME: &str = "x11-ime.sock";

fn last_errno() -> i32 {
    io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EIO)
}

fn set_nonblock(fd: RawFd) {
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL, 0);
        if flags >= 0 {
            let _ = libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
        }
    }
}

fn bind_unix_listener(path: &str) -> Result<RawFd, i32> {
    let bytes = path.as_bytes();
    let mut addr: libc::sockaddr_un = unsafe { zeroed() };
    if bytes.len() >= addr.sun_path.len() {
        return Err(-libc::ENAMETOOLONG);
    }
    let cpath = CString::new(path).map_err(|_| -libc::EINVAL)?;
    unsafe {
        libc::unlink(cpath.as_ptr());
    }
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (i, &b) in bytes.iter().enumerate() {
        addr.sun_path[i] = b as libc::c_char;
    }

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
    let rc = unsafe {
        libc::bind(
            fd,
            (&addr as *const libc::sockaddr_un).cast(),
            size_of::<libc::sockaddr_un>() as libc::socklen_t,
        )
    };
    if rc != 0 {
        let e = -last_errno();
        unsafe { libc::close(fd) };
        return Err(e);
    }
    unsafe {
        libc::chmod(cpath.as_ptr(), 0o600);
    }
    if unsafe { libc::listen(fd, 8) } != 0 {
        let e = -last_errno();
        unsafe { libc::close(fd) };
        return Err(e);
    }
    Ok(fd)
}

fn write_nonblock_all(fd: RawFd, data: &[u8]) -> Result<(), ()> {
    let mut off = 0usize;
    while off < data.len() {
        let rc = unsafe {
            libc::send(
                fd,
                data[off..].as_ptr().cast(),
                data.len() - off,
                libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
            )
        };
        if rc < 0 {
            let e = last_errno();
            if e == libc::EINTR {
                continue;
            }
            return Err(());
        }
        if rc == 0 {
            return Err(());
        }
        off += rc as usize;
    }
    Ok(())
}

/// Optional rootless Xwayland process manager and X11 IME helper bridge socket.
///
/// Connected helper clients on `$CARACAL_HOST_DIR/x11-ime.sock` receive framed
/// committed UTF-8 strings: `[len_le: u32][utf8_bytes]`.
pub struct XwaylandManager {
    child: Option<Child>,
    ime_sock_path: String,
    ime_listen_fd: RawFd,
    ime_clients: Vec<RawFd>,
}

impl XwaylandManager {
    pub fn start(host_dir: &str, wayland_display: &str) -> Self {
        let ime_sock_path = format!("{host_dir}/{X11_IME_SOCK_NAME}");
        let ime_listen_fd = match bind_unix_listener(&ime_sock_path) {
            Ok(fd) => fd,
            Err(e) => {
                eprintln!("caracal-compositor: warning: failed to bind {ime_sock_path} (err={e})");
                -1
            }
        };

        let want_xwayland = std::env::var("CARACAL_XWAYLAND").is_ok_and(|v| v == "1");
        let child = if want_xwayland {
            Self::try_spawn_xwayland(wayland_display)
        } else {
            None
        };

        Self {
            child,
            ime_sock_path,
            ime_listen_fd,
            ime_clients: Vec::new(),
        }
    }

    pub fn child_pid(&self) -> Option<u32> {
        self.child.as_ref().map(Child::id)
    }

    fn try_spawn_xwayland(wayland_display: &str) -> Option<Child> {
        if !Path::new(XWAYLAND_BIN).exists() {
            eprintln!("caracal-compositor: CARACAL_XWAYLAND=1 set but {XWAYLAND_BIN} not found");
            return None;
        }
        let _ = std::fs::create_dir_all("/tmp/.X11-unix");
        let display_num = std::env::var("CARACAL_X11_DISPLAY").unwrap_or_else(|_| ":1".to_string());
        if let Some(num) = display_num.strip_prefix(':') {
            if !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()) {
                let _ = std::fs::remove_file(format!("/tmp/.X{num}-lock"));
                let _ = std::fs::remove_file(format!("/tmp/.X11-unix/X{num}"));
            }
        }
        match Command::new(XWAYLAND_BIN)
            .args([display_num.as_str(), "-rootless", "-noreset"])
            .env("WAYLAND_DISPLAY", wayland_display)
            .env("TMPDIR", "/tmp")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
        {
            Ok(child) => {
                eprintln!(
                    "caracal-compositor: started rootless Xwayland {display_num} pid={}",
                    child.id()
                );
                Some(child)
            }
            Err(e) => {
                eprintln!("caracal-compositor: failed to spawn {XWAYLAND_BIN}: {e}");
                None
            }
        }
    }

    pub fn ime_listen_fd(&self) -> RawFd {
        self.ime_listen_fd
    }

    pub fn ime_clients(&self) -> &[RawFd] {
        &self.ime_clients
    }

    pub fn accept_ime_clients(&mut self) {
        if self.ime_listen_fd < 0 {
            return;
        }
        let euid = unsafe { libc::geteuid() };
        loop {
            let cfd = unsafe {
                libc::accept4(
                    self.ime_listen_fd,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
                )
            };
            if cfd < 0 {
                let e = last_errno();
                if e == libc::EAGAIN || e == libc::EWOULDBLOCK {
                    break;
                }
                if e == libc::EINTR {
                    continue;
                }
                break;
            }
            if check_peercred(cfd, euid).is_err() {
                unsafe { libc::close(cfd) };
                continue;
            }
            set_nonblock(cfd);
            self.ime_clients.push(cfd);
        }
    }

    pub fn handle_ime_client_event(&mut self, fd: RawFd, revents: i16) {
        let mut disconnect = (revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0;
        if !disconnect && (revents & libc::POLLIN) != 0 {
            let mut tmp = [0u8; 256];
            let n =
                unsafe { libc::recv(fd, tmp.as_mut_ptr().cast(), tmp.len(), libc::MSG_DONTWAIT) };
            if n == 0 {
                disconnect = true;
            } else if n < 0 {
                let e = last_errno();
                if e != libc::EAGAIN && e != libc::EWOULDBLOCK && e != libc::EINTR {
                    disconnect = true;
                }
            }
        }
        if disconnect {
            self.ime_clients.retain(|&c| c != fd);
            unsafe { libc::close(fd) };
        }
    }

    pub fn forward_ime_commit(&mut self, text: &str) {
        if self.ime_clients.is_empty() || text.is_empty() {
            return;
        }
        let bytes = text.as_bytes();
        let len_u32 = bytes.len().min(u32::MAX as usize) as u32;
        let len_hdr = len_u32.to_le_bytes();
        let mut frame = Vec::with_capacity(4 + bytes.len());
        frame.extend_from_slice(&len_hdr);
        frame.extend_from_slice(&bytes[..len_u32 as usize]);

        let mut i = 0;
        while i < self.ime_clients.len() {
            let fd = self.ime_clients[i];
            if write_nonblock_all(fd, &frame).is_err() {
                self.ime_clients.swap_remove(i);
                unsafe { libc::close(fd) };
            } else {
                i += 1;
            }
        }
    }
}

impl Drop for XwaylandManager {
    fn drop(&mut self) {
        for fd in self.ime_clients.drain(..) {
            unsafe { libc::close(fd) };
        }
        if self.ime_listen_fd >= 0 {
            unsafe { libc::close(self.ime_listen_fd) };
            self.ime_listen_fd = -1;
            let _ = std::fs::remove_file(&self.ime_sock_path);
        }
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixStream;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    #[test]
    fn x11_ime_socket_lifecycle_and_framing() {
        let ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("caracal-xw-{}-{ns}", unsafe { libc::getpid() }));
        std::fs::create_dir_all(&dir).unwrap();
        let sock_path = dir.join(X11_IME_SOCK_NAME);

        {
            let mut mgr = XwaylandManager::start(dir.to_str().unwrap(), "wayland-test");
            assert!(mgr.ime_listen_fd() >= 0);
            let mode = std::fs::metadata(&sock_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);

            let mut client = UnixStream::connect(&sock_path).unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            mgr.accept_ime_clients();
            assert_eq!(mgr.ime_clients().len(), 1);

            // Empty text must emit nothing.
            mgr.forward_ime_commit("");
            mgr.forward_ime_commit("café");

            let mut len_buf = [0u8; 4];
            client.read_exact(&mut len_buf).unwrap();
            let len = u32::from_le_bytes(len_buf) as usize;
            let mut payload = vec![0u8; len];
            client.read_exact(&mut payload).unwrap();
            assert_eq!(payload, "café".as_bytes());

            let cfd = mgr.ime_clients()[0];
            mgr.handle_ime_client_event(cfd, libc::POLLHUP);
            assert!(mgr.ime_clients().is_empty());
        }

        assert!(!sock_path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
