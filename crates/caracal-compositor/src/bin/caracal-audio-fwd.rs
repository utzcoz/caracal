use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::io::RawFd;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

const AUDIO_BUF_CAP: usize = 65_536;
const POLL_TIMEOUT_ACTIVE_MS: i32 = 50;
const POLL_TIMEOUT_IDLE_MS: i32 = 500;

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_sig: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
}

struct SockStream {
    fd: RawFd,
    connecting: bool,
    path: String,
    buf: Vec<u8>,
    len: usize,
    off: usize,
}

impl SockStream {
    fn new(path: String) -> Self {
        Self {
            fd: -1,
            connecting: false,
            path,
            buf: vec![0u8; AUDIO_BUF_CAP],
            len: 0,
            off: 0,
        }
    }

    fn close(&mut self) {
        if self.fd >= 0 {
            unsafe {
                libc::close(self.fd);
            }
            self.fd = -1;
        }
        self.connecting = false;
    }

    fn compact(&mut self) {
        if self.off > 0 {
            let rem = self.len - self.off;
            if rem > 0 {
                self.buf.copy_within(self.off..self.len, 0);
            }
            self.off = 0;
            self.len = rem;
        }
    }
}

impl Drop for SockStream {
    fn drop(&mut self) {
        self.close();
    }
}

fn close_fd(fd: &mut RawFd) {
    if *fd >= 0 {
        unsafe {
            libc::close(*fd);
        }
        *fd = -1;
    }
}

fn last_errno() -> i32 {
    std::io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EIO)
}

fn ensure_fifo_open(path: &str, fd: &mut RawFd) {
    if *fd >= 0 {
        return;
    }
    let Ok(cpath) = CString::new(Path::new(path).as_os_str().as_bytes()) else {
        return;
    };
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::stat(cpath.as_ptr(), &mut st) } != 0 {
        return;
    }
    if (st.st_mode & libc::S_IFMT) != libc::S_IFIFO {
        return;
    }
    // O_RDWR | O_NONBLOCK prevents ENXIO on writer open and POLLHUP spin when peers close.
    let nfd = unsafe {
        libc::open(
            cpath.as_ptr(),
            libc::O_RDWR | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    };
    if nfd >= 0 {
        *fd = nfd;
    }
}

fn ensure_sock_connect(s: &mut SockStream) {
    if s.fd >= 0 {
        return;
    }
    let bytes = s.path.as_bytes();
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    if bytes.len() >= addr.sun_path.len() {
        return;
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
        return;
    }
    let rc = unsafe {
        libc::connect(
            fd,
            (&addr as *const libc::sockaddr_un).cast(),
            std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t,
        )
    };
    if rc == 0 {
        s.fd = fd;
        s.connecting = false;
        return;
    }
    if last_errno() == libc::EINPROGRESS {
        s.fd = fd;
        s.connecting = true;
        return;
    }
    unsafe {
        libc::close(fd);
    }
}

fn check_sock_connected(s: &mut SockStream) {
    if !s.connecting || s.fd < 0 {
        return;
    }
    let mut err: libc::c_int = 0;
    let mut elen = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
    let rc = unsafe {
        libc::getsockopt(
            s.fd,
            libc::SOL_SOCKET,
            libc::SO_ERROR,
            (&mut err as *mut libc::c_int).cast(),
            &mut elen,
        )
    };
    if rc != 0 || err != 0 {
        s.close();
        return;
    }
    s.connecting = false;
}

fn env_or(key: &str, default: &str) -> String {
    match std::env::var(key) {
        Ok(v) if !v.is_empty() => v,
        _ => default.to_string(),
    }
}

fn main() {
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
        libc::signal(libc::SIGINT, on_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGTERM, on_signal as *const () as libc::sighandler_t);
    }

    let host_dir = env_or("CARACAL_HOST_DIR", "/run/caracal-host/session");
    let default_pulse_dir = match std::env::var("XDG_RUNTIME_DIR") {
        Ok(v) if !v.is_empty() => format!("{v}/pulse"),
        _ => "/run/user/1000/pulse".to_string(),
    };
    let pulse_dir = env_or("CARACAL_PULSE_DIR", &default_pulse_dir);

    let mut out_sock = SockStream::new(format!("{host_dir}/audio_out.sock"));
    let mut in_sock = SockStream::new(format!("{host_dir}/audio_in.sock"));
    let out_fifo_path = format!("{pulse_dir}/audio_out.fifo");
    let in_fifo_path = format!("{pulse_dir}/audio_in.fifo");

    let mut out_fifo_fd: RawFd = -1;
    let mut in_fifo_fd: RawFd = -1;

    while !STOP.load(Ordering::Relaxed) {
        ensure_fifo_open(&out_fifo_path, &mut out_fifo_fd);
        ensure_fifo_open(&in_fifo_path, &mut in_fifo_fd);
        ensure_sock_connect(&mut out_sock);
        ensure_sock_connect(&mut in_sock);

        let mut pfds = [libc::pollfd {
            fd: -1,
            events: 0,
            revents: 0,
        }; 4];
        let mut nfds = 0usize;
        let mut idx_out_fifo: Option<usize> = None;
        let mut idx_out_sock: Option<usize> = None;
        let mut idx_in_sock: Option<usize> = None;
        let mut idx_in_fifo: Option<usize> = None;

        // audio_out.fifo -> out_sock.buf -> audio_out.sock
        if out_fifo_fd >= 0 && out_sock.len < out_sock.buf.len() {
            idx_out_fifo = Some(nfds);
            pfds[nfds] = libc::pollfd {
                fd: out_fifo_fd,
                events: libc::POLLIN,
                revents: 0,
            };
            nfds += 1;
        }
        if out_sock.fd >= 0 {
            let events = if out_sock.connecting {
                libc::POLLOUT
            } else if out_sock.off < out_sock.len {
                libc::POLLOUT | libc::POLLIN
            } else {
                libc::POLLIN
            };
            idx_out_sock = Some(nfds);
            pfds[nfds] = libc::pollfd {
                fd: out_sock.fd,
                events,
                revents: 0,
            };
            nfds += 1;
        }

        // audio_in.sock -> in_sock.buf -> audio_in.fifo
        if in_sock.fd >= 0 {
            if in_sock.connecting {
                idx_in_sock = Some(nfds);
                pfds[nfds] = libc::pollfd {
                    fd: in_sock.fd,
                    events: libc::POLLOUT,
                    revents: 0,
                };
                nfds += 1;
            } else if in_sock.len < in_sock.buf.len() {
                idx_in_sock = Some(nfds);
                pfds[nfds] = libc::pollfd {
                    fd: in_sock.fd,
                    events: libc::POLLIN,
                    revents: 0,
                };
                nfds += 1;
            }
        }
        if in_fifo_fd >= 0 && in_sock.off < in_sock.len {
            idx_in_fifo = Some(nfds);
            pfds[nfds] = libc::pollfd {
                fd: in_fifo_fd,
                events: libc::POLLOUT,
                revents: 0,
            };
            nfds += 1;
        }

        let timeout_ms = if nfds == 0 || (out_fifo_fd < 0 && in_fifo_fd < 0) {
            POLL_TIMEOUT_IDLE_MS
        } else {
            POLL_TIMEOUT_ACTIVE_MS
        };
        let rc = unsafe { libc::poll(pfds.as_mut_ptr(), nfds as libc::nfds_t, timeout_ms) };
        if rc < 0 {
            if last_errno() == libc::EINTR {
                continue;
            }
            break;
        }
        if rc == 0 {
            continue;
        }

        // Handle out_sock events
        if let Some(i) = idx_out_sock {
            let re = pfds[i].revents;
            if re != 0 {
                if out_sock.connecting {
                    if (re & (libc::POLLERR | libc::POLLHUP)) != 0 {
                        out_sock.close();
                    } else if (re & libc::POLLOUT) != 0 {
                        check_sock_connected(&mut out_sock);
                    }
                } else if (re & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
                    out_sock.close();
                } else {
                    if (re & libc::POLLIN) != 0 {
                        let mut sink = [0u8; 128];
                        let r = unsafe {
                            libc::recv(
                                out_sock.fd,
                                sink.as_mut_ptr().cast(),
                                sink.len(),
                                libc::MSG_DONTWAIT,
                            )
                        };
                        if r == 0
                            || (r < 0 && {
                                let e = last_errno();
                                e != libc::EAGAIN && e != libc::EWOULDBLOCK && e != libc::EINTR
                            })
                        {
                            out_sock.close();
                        }
                    }
                    if out_sock.fd >= 0 && (re & libc::POLLOUT) != 0 && out_sock.off < out_sock.len
                    {
                        let rem = &out_sock.buf[out_sock.off..out_sock.len];
                        let w = unsafe {
                            libc::send(
                                out_sock.fd,
                                rem.as_ptr().cast(),
                                rem.len(),
                                libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
                            )
                        };
                        if w > 0 {
                            out_sock.off += w as usize;
                            if out_sock.off == out_sock.len {
                                out_sock.off = 0;
                                out_sock.len = 0;
                            }
                        } else if w < 0 {
                            let e = last_errno();
                            if e != libc::EAGAIN && e != libc::EWOULDBLOCK && e != libc::EINTR {
                                out_sock.close();
                            }
                        }
                    }
                }
            }
        }

        // Handle out_fifo read
        if let Some(i) = idx_out_fifo {
            let re = pfds[i].revents;
            if (re & (libc::POLLERR | libc::POLLNVAL)) != 0 {
                close_fd(&mut out_fifo_fd);
            } else if (re & libc::POLLIN) != 0 {
                out_sock.compact();
                if out_sock.len < out_sock.buf.len() {
                    let dst = &mut out_sock.buf[out_sock.len..];
                    let r = unsafe { libc::read(out_fifo_fd, dst.as_mut_ptr().cast(), dst.len()) };
                    if r > 0 {
                        out_sock.len += r as usize;
                    } else if r < 0 {
                        let e = last_errno();
                        if e != libc::EAGAIN && e != libc::EWOULDBLOCK && e != libc::EINTR {
                            close_fd(&mut out_fifo_fd);
                        }
                    }
                }
            }
        }

        // Handle in_sock events
        if let Some(i) = idx_in_sock {
            let re = pfds[i].revents;
            if re != 0 {
                if in_sock.connecting {
                    if (re & (libc::POLLERR | libc::POLLHUP)) != 0 {
                        in_sock.close();
                    } else if (re & libc::POLLOUT) != 0 {
                        check_sock_connected(&mut in_sock);
                    }
                } else if (re & (libc::POLLERR | libc::POLLNVAL)) != 0 {
                    in_sock.close();
                } else if (re & (libc::POLLIN | libc::POLLHUP)) != 0 {
                    in_sock.compact();
                    if in_sock.len < in_sock.buf.len() {
                        let dst = &mut in_sock.buf[in_sock.len..];
                        let r = unsafe {
                            libc::recv(
                                in_sock.fd,
                                dst.as_mut_ptr().cast(),
                                dst.len(),
                                libc::MSG_DONTWAIT,
                            )
                        };
                        if r > 0 {
                            in_sock.len += r as usize;
                        } else if r <= 0 {
                            let e = if r == 0 { 0 } else { last_errno() };
                            if r == 0
                                || (e != libc::EAGAIN && e != libc::EWOULDBLOCK && e != libc::EINTR)
                            {
                                in_sock.close();
                            }
                        }
                    }
                }
            }
        }

        // Handle in_fifo write
        if let Some(i) = idx_in_fifo {
            let re = pfds[i].revents;
            if (re & (libc::POLLERR | libc::POLLNVAL)) != 0 {
                close_fd(&mut in_fifo_fd);
            } else if (re & libc::POLLOUT) != 0 && in_sock.off < in_sock.len {
                let src = &in_sock.buf[in_sock.off..in_sock.len];
                let w = unsafe { libc::write(in_fifo_fd, src.as_ptr().cast(), src.len()) };
                if w > 0 {
                    in_sock.off += w as usize;
                    if in_sock.off == in_sock.len {
                        in_sock.off = 0;
                        in_sock.len = 0;
                    }
                } else if w < 0 {
                    let e = last_errno();
                    if e != libc::EAGAIN && e != libc::EWOULDBLOCK && e != libc::EINTR {
                        close_fd(&mut in_fifo_fd);
                    }
                }
            }
        }
    }

    close_fd(&mut out_fifo_fd);
    close_fd(&mut in_fifo_fd);
    out_sock.close();
    in_sock.close();
}
