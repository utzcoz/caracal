use caracal_proto::{
    as_bytes, check_peercred, from_bytes_copy, send_with_fds, trailer_offset, trailer_read_lock,
    trailer_read_unlock, validate_hdr, CtrlClipboardHdr, CtrlDisplayMetrics, CtrlImeCommitHdr,
    CtrlPointerLock, CtrlWindowCreate, CtrlWindowResize, InputMsg, MsgHdr, PresentFrame,
    PresentHello, PresentMeta, PresentRelease, PresentTrailer, CTRL_CLIPBOARD_SET,
    CTRL_DISPLAY_METRICS, CTRL_IME_COMMIT, CTRL_MAX_CLIP_BYTES, CTRL_POINTER_LOCK,
    CTRL_WINDOW_CREATE, CTRL_WINDOW_RESIZE, INPUT_AXIS_FIXED256, INPUT_BTN_TAP, INPUT_KEY,
    INPUT_KEY_HAS_MODS, INPUT_KEY_MOD_SHIFT, INPUT_PTR_AXIS, INPUT_PTR_BUTTON,
    INPUT_PTR_REL_MOTION, INPUT_READY, MAGIC_CTRL, MAGIC_INPUT, MAGIC_META, MAGIC_TRLR,
    POINTER_LOCK_LOCKED, POINTER_LOCK_UNLOCKED, PRESENT_ACK, PRESENT_FMT_RGBA8888,
    PRESENT_FMT_SWAPCHAIN, PRESENT_FRAME_MAGIC, PRESENT_HELLO_SWAPCHAIN, PRESENT_RELEASE_MAGIC,
    PRESENT_REL_UNUSABLE, PRESENT_SWAPCHAIN_SLOTS, PRESENT_TRAILER_BYTES, PROTO_VERSION,
};
use std::ffi::CString;
use std::io::{self, Write};
use std::mem::{size_of, zeroed};
use std::os::unix::io::RawFd;
use std::path::{Path, PathBuf};
use std::ptr;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const TEST_TIMEOUT_MS: u64 = 10_000;
const AUDIO_CHUNK_BYTES: usize = 1920; // 10 ms @ 48 kHz stereo s16le

fn fail(msg: &str) -> ! {
    eprintln!("TEST_FAIL: {msg}");
    std::process::exit(1);
}

fn last_errno() -> i32 {
    io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EIO)
}

fn elapsed_ms(start: Instant) -> u64 {
    start.elapsed().as_millis() as u64
}

fn get_bin_dir() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_else(|e| fail(&format!("current_exe: {e}")));
    exe.parent()
        .unwrap_or_else(|| fail("invalid exe path"))
        .to_path_buf()
}

fn bind_unix_listener(path: &str) -> RawFd {
    let cpath = CString::new(path).unwrap_or_else(|_| fail("invalid socket path"));
    unsafe {
        libc::unlink(cpath.as_ptr());
    }
    let mut addr: libc::sockaddr_un = unsafe { zeroed() };
    let bytes = path.as_bytes();
    if bytes.len() >= addr.sun_path.len() {
        fail("socket path too long");
    }
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (i, &b) in bytes.iter().enumerate() {
        addr.sun_path[i] = b as libc::c_char;
    }

    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        fail(&format!("socket() failed: {}", last_errno()));
    }
    let rc = unsafe {
        libc::bind(
            fd,
            (&addr as *const libc::sockaddr_un).cast(),
            size_of::<libc::sockaddr_un>() as libc::socklen_t,
        )
    };
    if rc != 0 {
        unsafe { libc::close(fd) };
        fail(&format!("bind({path}) failed: {}", last_errno()));
    }
    if unsafe { libc::listen(fd, 8) } != 0 {
        unsafe { libc::close(fd) };
        fail(&format!("listen({path}) failed: {}", last_errno()));
    }
    fd
}

fn wait_accept_peercred(listen_fd: RawFd, start: Instant, deadline_ms: u64) -> RawFd {
    while elapsed_ms(start) < deadline_ms {
        let rem = (deadline_ms - elapsed_ms(start)).max(1) as i32;
        let mut pfd = libc::pollfd {
            fd: listen_fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let rc = unsafe { libc::poll(&mut pfd, 1, rem) };
        if rc < 0 {
            if last_errno() == libc::EINTR {
                continue;
            }
            fail("poll accept failed");
        }
        if rc == 0 {
            break;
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
            let e = last_errno();
            if e == libc::EINTR || e == libc::EAGAIN {
                continue;
            }
            fail("accept4 failed");
        }
        let euid = unsafe { libc::geteuid() };
        if check_peercred(cfd, euid).is_err() {
            unsafe { libc::close(cfd) };
            fail("SO_PEERCRED verification failed");
        }
        return cfd;
    }
    fail("timed out waiting for socket connection");
}

fn send_all(fd: RawFd, data: &[u8]) {
    let mut off = 0usize;
    while off < data.len() {
        let n = unsafe {
            libc::send(
                fd,
                data[off..].as_ptr().cast(),
                data.len() - off,
                libc::MSG_NOSIGNAL,
            )
        };
        if n < 0 {
            if last_errno() == libc::EINTR {
                continue;
            }
            fail(&format!("send_all failed: {}", last_errno()));
        }
        if n == 0 {
            fail("send_all EOF");
        }
        off += n as usize;
    }
}

fn spawn_exec(path: &str, envs: &[String], stdout_fd: RawFd) -> libc::pid_t {
    let cpath = CString::new(path).unwrap_or_else(|_| fail("invalid exe path"));
    let cenvs: Vec<CString> = envs
        .iter()
        .map(|s| CString::new(s.as_str()).unwrap_or_else(|_| fail("invalid env")))
        .collect();
    let mut envp: Vec<*const libc::c_char> = cenvs.iter().map(|s| s.as_ptr()).collect();
    envp.push(ptr::null());
    let argv: [*const libc::c_char; 2] = [cpath.as_ptr(), ptr::null()];

    let pid = unsafe { libc::fork() };
    if pid < 0 {
        fail("fork failed");
    }
    if pid == 0 {
        unsafe {
            if stdout_fd >= 0 {
                libc::dup2(stdout_fd, libc::STDOUT_FILENO);
                libc::close(stdout_fd);
            }
            libc::execve(cpath.as_ptr(), argv.as_ptr(), envp.as_ptr());
            libc::_exit(127);
        }
    }
    pid
}

fn kill_and_reap(pid: libc::pid_t, sig: libc::c_int) {
    if pid <= 0 {
        return;
    }
    unsafe {
        libc::kill(pid, sig);
    }
    let start = Instant::now();
    while start.elapsed().as_millis() < 2000 {
        let mut status: libc::c_int = 0;
        let r = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
        if r == pid || r < 0 {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    unsafe {
        let mut status: libc::c_int = 0;
        libc::kill(pid, libc::SIGKILL);
        libc::waitpid(pid, &mut status, 0);
    }
}

fn cstr_from_buf(bytes: &[u8]) -> String {
    let nul = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..nul]).into_owned()
}

fn test_audio_forwarding(
    bin_dir: &Path,
    session_dir: &str,
    pulse_dir: &str,
    audio_out_listen: RawFd,
    audio_in_listen: RawFd,
) {
    let out_fifo_path = format!("{pulse_dir}/audio_out.fifo");
    let in_fifo_path = format!("{pulse_dir}/audio_in.fifo");
    let cout_fifo = CString::new(out_fifo_path.as_str()).unwrap();
    let cin_fifo = CString::new(in_fifo_path.as_str()).unwrap();
    unsafe {
        libc::unlink(cout_fifo.as_ptr());
        libc::unlink(cin_fifo.as_ptr());
        if libc::mkfifo(cout_fifo.as_ptr(), 0o600) != 0 {
            fail("mkfifo audio_out.fifo failed");
        }
        if libc::mkfifo(cin_fifo.as_ptr(), 0o600) != 0 {
            fail("mkfifo audio_in.fifo failed");
        }
    }

    let audio_bin = bin_dir.join("caracal-audio-fwd");
    let audio_bin_str = audio_bin
        .to_str()
        .unwrap_or_else(|| fail("bad audio bin path"));
    let envs = vec![
        format!("CARACAL_HOST_DIR={session_dir}"),
        format!("CARACAL_PULSE_DIR={pulse_dir}"),
    ];
    let fwd_pid = spawn_exec(audio_bin_str, &envs, -1);

    let start = Instant::now();
    let deadline = 5000u64;
    let audio_out_conn = wait_accept_peercred(audio_out_listen, start, deadline);
    let audio_in_conn = wait_accept_peercred(audio_in_listen, start, deadline);

    // 1. Playback: audio_out.fifo -> caracal-audio-fwd -> audio_out.sock
    let mut tx_out = [0u8; AUDIO_CHUNK_BYTES];
    for (i, b) in tx_out.iter_mut().enumerate() {
        *b = ((i.wrapping_mul(37).wrapping_add(13)) & 0xFF) as u8;
    }

    let wfd = unsafe { libc::open(cout_fifo.as_ptr(), libc::O_RDWR | libc::O_CLOEXEC) };
    if wfd < 0 {
        unsafe {
            libc::close(audio_out_conn);
            libc::close(audio_in_conn);
        }
        kill_and_reap(fwd_pid, libc::SIGTERM);
        fail("open audio_out.fifo failed");
    }
    let mut written = 0usize;
    while written < tx_out.len() {
        let w = unsafe {
            libc::write(
                wfd,
                tx_out[written..].as_ptr().cast(),
                tx_out.len() - written,
            )
        };
        if w <= 0 {
            if w < 0 && last_errno() == libc::EINTR {
                continue;
            }
            unsafe {
                libc::close(wfd);
                libc::close(audio_out_conn);
                libc::close(audio_in_conn);
            }
            kill_and_reap(fwd_pid, libc::SIGTERM);
            fail("write audio_out.fifo failed");
        }
        written += w as usize;
    }
    unsafe { libc::close(wfd) };

    let mut rx_out = [0u8; AUDIO_CHUNK_BYTES];
    let mut got_out = 0usize;
    while got_out < rx_out.len() && elapsed_ms(start) < deadline {
        let mut pfd = libc::pollfd {
            fd: audio_out_conn,
            events: libc::POLLIN,
            revents: 0,
        };
        let rc = unsafe { libc::poll(&mut pfd, 1, 200) };
        if rc < 0 {
            if last_errno() == libc::EINTR {
                continue;
            }
            break;
        }
        if rc == 0 {
            continue;
        }
        let r = unsafe {
            libc::recv(
                audio_out_conn,
                rx_out[got_out..].as_mut_ptr().cast(),
                rx_out.len() - got_out,
                0,
            )
        };
        if r <= 0 {
            if r < 0 && last_errno() == libc::EINTR {
                continue;
            }
            break;
        }
        got_out += r as usize;
    }

    // 2. Capture (microphone): audio_in.sock -> caracal-audio-fwd -> audio_in.fifo
    let rfd = unsafe {
        libc::open(
            cin_fifo.as_ptr(),
            libc::O_RDWR | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    };
    if rfd < 0 {
        unsafe {
            libc::close(audio_out_conn);
            libc::close(audio_in_conn);
        }
        kill_and_reap(fwd_pid, libc::SIGTERM);
        fail("open audio_in.fifo failed");
    }
    let mut tx_in = [0u8; AUDIO_CHUNK_BYTES];
    for (i, b) in tx_in.iter_mut().enumerate() {
        *b = ((i.wrapping_mul(53).wrapping_add(7)) & 0xFF) as u8;
    }
    let mut sent_in = 0usize;
    while sent_in < tx_in.len() {
        let w = unsafe {
            libc::send(
                audio_in_conn,
                tx_in[sent_in..].as_ptr().cast(),
                tx_in.len() - sent_in,
                libc::MSG_NOSIGNAL,
            )
        };
        if w <= 0 {
            if w < 0 && last_errno() == libc::EINTR {
                continue;
            }
            unsafe {
                libc::close(rfd);
                libc::close(audio_out_conn);
                libc::close(audio_in_conn);
            }
            kill_and_reap(fwd_pid, libc::SIGTERM);
            fail("send audio_in.sock failed");
        }
        sent_in += w as usize;
    }

    let mut rx_in = [0u8; AUDIO_CHUNK_BYTES];
    let mut got_in = 0usize;
    while got_in < rx_in.len() && elapsed_ms(start) < deadline {
        let mut pfd = libc::pollfd {
            fd: rfd,
            events: libc::POLLIN,
            revents: 0,
        };
        let rc = unsafe { libc::poll(&mut pfd, 1, 200) };
        if rc < 0 {
            if last_errno() == libc::EINTR {
                continue;
            }
            break;
        }
        if rc == 0 {
            continue;
        }
        let r = unsafe {
            libc::read(
                rfd,
                rx_in[got_in..].as_mut_ptr().cast(),
                rx_in.len() - got_in,
            )
        };
        if r <= 0 {
            if r < 0 && (last_errno() == libc::EINTR || last_errno() == libc::EAGAIN) {
                continue;
            }
            break;
        }
        got_in += r as usize;
    }

    unsafe {
        libc::close(rfd);
        libc::close(audio_out_conn);
        libc::close(audio_in_conn);
    }
    kill_and_reap(fwd_pid, libc::SIGTERM);

    if got_out != tx_out.len() || tx_out != rx_out {
        fail(&format!("audio_out mismatch: {got_out} / {}", tx_out.len()));
    }
    if got_in != tx_in.len() || tx_in != rx_in {
        fail(&format!("audio_in mismatch: {got_in} / {}", tx_in.len()));
    }
    println!("AUDIO_FWD_CHECK_PASS out_bytes={got_out} in_bytes={got_in}");
    let _ = io::stdout().flush();
}

fn connect_unix_sock(path: &str) -> Option<RawFd> {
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

fn recv_exact_timeout(fd: RawFd, buf: &mut [u8], deadline_ms: u64, start: Instant) -> bool {
    let mut got = 0usize;
    while got < buf.len() && elapsed_ms(start) < deadline_ms {
        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let rc = unsafe { libc::poll(&mut pfd, 1, 100) };
        if rc < 0 {
            if last_errno() == libc::EINTR {
                continue;
            }
            return false;
        }
        if rc == 0 {
            continue;
        }
        let n = unsafe { libc::recv(fd, buf[got..].as_mut_ptr().cast(), buf.len() - got, 0) };
        if n <= 0 {
            if n < 0 && last_errno() == libc::EINTR {
                continue;
            }
            return false;
        }
        got += n as usize;
    }
    got == buf.len()
}

fn test_quirks_cli(bin_dir: &Path) {
    let comp_bin = bin_dir.join("caracal-compositor");
    let out = std::process::Command::new(&comp_bin)
        .arg("--list-quirks")
        .output()
        .unwrap_or_else(|e| fail(&format!("run --list-quirks: {e}")));
    if !out.status.success() {
        fail(&format!("--list-quirks exited {:?}", out.status));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    for app in ["chromium", "vscode", "libreoffice", "jetbrains", "blender"] {
        if !stdout.contains(app) {
            fail(&format!("--list-quirks missing '{app}':\n{stdout}"));
        }
    }

    let env_ok = std::process::Command::new(&comp_bin)
        .args(["--quirk-env", "chromium"])
        .output()
        .unwrap_or_else(|e| fail(&format!("run --quirk-env chromium: {e}")));
    if !env_ok.status.success() {
        fail("--quirk-env chromium failed");
    }
    let env_stdout = String::from_utf8_lossy(&env_ok.stdout);
    if !env_stdout.contains('=') {
        fail(&format!(
            "--quirk-env chromium missing KEY=VALUE:\n{env_stdout}"
        ));
    }

    let env_bad = std::process::Command::new(&comp_bin)
        .args(["--quirk-env", "nonexistent-app"])
        .output()
        .unwrap_or_else(|e| fail(&format!("run --quirk-env nonexistent: {e}")));
    if env_bad.status.success() {
        fail("--quirk-env nonexistent-app unexpectedly succeeded");
    }

    println!("QUIRKS_CLI_CHECK_PASS");
    let _ = io::stdout().flush();
}

fn test_swapchain_handshake_and_fallback(bin_dir: &Path) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let pid = unsafe { libc::getpid() };
    let tmp_base = format!("/tmp/caracal-swap-test-{pid}-{nanos}");
    let session_dir = format!("{tmp_base}/session");
    let xdg_dir = format!("{tmp_base}/xdg");
    let pulse_dir = format!("{tmp_base}/xdg/pulse");

    for dir in [&tmp_base, &session_dir, &xdg_dir, &pulse_dir] {
        std::fs::create_dir(dir).unwrap_or_else(|e| fail(&format!("mkdir {dir}: {e}")));
        let cdir = CString::new(dir.as_str()).unwrap();
        unsafe {
            libc::chmod(cdir.as_ptr(), 0o700);
        }
    }

    let ctrl_listen = bind_unix_listener(&format!("{session_dir}/ctrl.sock"));
    let input_listen = bind_unix_listener(&format!("{session_dir}/input.sock"));
    let present_listen = bind_unix_listener(&format!("{session_dir}/present.sock"));

    let comp_bin = bin_dir.join("caracal-compositor");
    let client_bin = bin_dir.join("test_wl_client");
    let comp_envs = vec![
        format!("CARACAL_HOST_DIR={session_dir}"),
        format!("XDG_RUNTIME_DIR={xdg_dir}"),
        "WAYLAND_DISPLAY=wayland-0".to_string(),
        "CARACAL_PRESENT_SWAPCHAIN=1".to_string(),
    ];
    let comp_pid = spawn_exec(comp_bin.to_str().unwrap(), &comp_envs, -1);

    let start = Instant::now();
    let ctrl_conn = wait_accept_peercred(ctrl_listen, start, TEST_TIMEOUT_MS);
    let input_conn = wait_accept_peercred(input_listen, start, TEST_TIMEOUT_MS);

    let wl_sock_path = format!("{xdg_dir}/wayland-0");
    while !Path::new(&wl_sock_path).exists() && elapsed_ms(start) < TEST_TIMEOUT_MS {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    let client_envs = vec![
        format!("XDG_RUNTIME_DIR={xdg_dir}"),
        "WAYLAND_DISPLAY=wayland-0".to_string(),
        "CARACAL_DEMO_W=160".to_string(),
        "CARACAL_DEMO_H=120".to_string(),
        "CARACAL_DEMO_MAX_FRAMES=12".to_string(),
    ];
    let client_pid = spawn_exec(client_bin.to_str().unwrap(), &client_envs, -1);

    let pres_conn = wait_accept_peercred(present_listen, start, TEST_TIMEOUT_MS);
    let mut hello_buf = [0u8; size_of::<PresentHello>()];
    if !recv_exact_timeout(pres_conn, &mut hello_buf, TEST_TIMEOUT_MS, start) {
        kill_and_reap(client_pid, libc::SIGTERM);
        kill_and_reap(comp_pid, libc::SIGKILL);
        fail("swapchain: failed to read PresentHello");
    }
    let hello = from_bytes_copy::<PresentHello>(&hello_buf).unwrap();
    if hello.magic != MAGIC_META
        || hello.version != PROTO_VERSION
        || (hello.flags & PRESENT_HELLO_SWAPCHAIN) == 0
    {
        kill_and_reap(client_pid, libc::SIGTERM);
        kill_and_reap(comp_pid, libc::SIGKILL);
        fail(&format!(
            "swapchain: unexpected hello flags=0x{:x}",
            hello.flags
        ));
    }

    let w = 160u32;
    let h = 120u32;
    let stride = w * 4;
    let slot_size = (stride * h) as usize;
    let mut slot_fds = [-1 as RawFd; PRESENT_SWAPCHAIN_SLOTS as usize];
    let mut slot_maps = [ptr::null_mut::<u8>(); PRESENT_SWAPCHAIN_SLOTS as usize];
    for i in 0..(PRESENT_SWAPCHAIN_SLOTS as usize) {
        let fd = unsafe { libc::memfd_create(c"caracal-swap".as_ptr(), libc::MFD_CLOEXEC) };
        if fd < 0 || unsafe { libc::ftruncate(fd, slot_size as libc::off_t) } != 0 {
            fail("swapchain: memfd_create/ftruncate failed");
        }
        let mp = unsafe {
            libc::mmap(
                ptr::null_mut(),
                slot_size,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd,
                0,
            )
        };
        if mp == libc::MAP_FAILED {
            fail("swapchain: mmap failed");
        }
        slot_fds[i] = fd;
        slot_maps[i] = mp.cast::<u8>();
    }

    let meta = PresentMeta {
        magic: MAGIC_META,
        width: w,
        height: h,
        stride_bytes: stride,
        size: slot_size as u32,
        format: PRESENT_FMT_RGBA8888 | PRESENT_FMT_SWAPCHAIN,
        count: PRESENT_SWAPCHAIN_SLOTS,
    };
    send_with_fds(pres_conn, as_bytes(&meta), &slot_fds)
        .unwrap_or_else(|e| fail(&format!("swapchain: send_with_fds failed: {e}")));

    // Receive at least 2 PresentFrames and verify pixel + cycling.
    let mut frame_count = 0u32;
    let mut last_slot = 0u8;
    for _ in 0..2 {
        let mut fbuf = [0u8; size_of::<PresentFrame>()];
        if !recv_exact_timeout(pres_conn, &mut fbuf, TEST_TIMEOUT_MS, start) {
            kill_and_reap(client_pid, libc::SIGTERM);
            kill_and_reap(comp_pid, libc::SIGKILL);
            fail("swapchain: timed out waiting for PresentFrame");
        }
        let pf = from_bytes_copy::<PresentFrame>(&fbuf).unwrap();
        if pf.magic != PRESENT_FRAME_MAGIC || (pf.slot as usize) >= slot_maps.len() {
            fail(&format!("swapchain: invalid PresentFrame {pf:?}"));
        }
        let mut px = [0u8; 4];
        unsafe {
            ptr::copy_nonoverlapping(slot_maps[pf.slot as usize], px.as_mut_ptr(), 4);
        }
        if px != [0x33, 0x22, 0x11, 0xFF] {
            fail(&format!(
                "swapchain: pixel mismatch in slot {}: {px:02X?}",
                pf.slot
            ));
        }
        last_slot = pf.slot;
        frame_count += 1;

        if frame_count == 1 {
            let rel = PresentRelease {
                magic: PRESENT_RELEASE_MAGIC,
                slot: pf.slot,
                flags: 0,
            };
            send_all(pres_conn, as_bytes(&rel));
        }
    }

    // Trigger PRESENT_REL_UNUSABLE and verify automatic fallback to single-MEMFD (flags == 0).
    let rel_unusable = PresentRelease {
        magic: PRESENT_RELEASE_MAGIC,
        slot: last_slot,
        flags: PRESENT_REL_UNUSABLE,
    };
    send_all(pres_conn, as_bytes(&rel_unusable));

    let fallback_conn = wait_accept_peercred(present_listen, start, TEST_TIMEOUT_MS);
    let mut fb_hello_buf = [0u8; size_of::<PresentHello>()];
    if !recv_exact_timeout(fallback_conn, &mut fb_hello_buf, TEST_TIMEOUT_MS, start) {
        kill_and_reap(client_pid, libc::SIGTERM);
        kill_and_reap(comp_pid, libc::SIGKILL);
        fail("swapchain: fallback PresentHello missing");
    }
    let fb_hello = from_bytes_copy::<PresentHello>(&fb_hello_buf).unwrap();
    if fb_hello.flags != 0 || fb_hello.window_token != hello.window_token {
        kill_and_reap(client_pid, libc::SIGTERM);
        kill_and_reap(comp_pid, libc::SIGKILL);
        fail(&format!(
            "swapchain: expected fallback flags=0 token={}, got flags=0x{:x} token={}",
            hello.window_token, fb_hello.flags, fb_hello.window_token
        ));
    }

    println!(
        "SWAPCHAIN_AND_FALLBACK_CHECK_PASS frames={frame_count} fallback_token={}",
        fb_hello.window_token
    );
    let _ = io::stdout().flush();

    kill_and_reap(client_pid, libc::SIGTERM);
    kill_and_reap(comp_pid, libc::SIGKILL);

    unsafe {
        for i in 0..(PRESENT_SWAPCHAIN_SLOTS as usize) {
            if !slot_maps[i].is_null() {
                libc::munmap(slot_maps[i].cast(), slot_size);
            }
            if slot_fds[i] >= 0 {
                libc::close(slot_fds[i]);
            }
        }
        libc::close(fallback_conn);
        libc::close(pres_conn);
        libc::close(ctrl_conn);
        libc::close(input_conn);
        libc::close(ctrl_listen);
        libc::close(input_listen);
        libc::close(present_listen);
    }
    cleanup_tmpdir(&tmp_base);
}

fn cleanup_tmpdir(base: &str) {
    let files = [
        "session/ctrl.sock",
        "session/input.sock",
        "session/present.sock",
        "session/audio_out.sock",
        "session/x11-ime.sock",
        "xdg/wayland-0",
        "xdg/wayland-0.lock",
        "xdg/pulse/audio_out.fifo",
    ];
    for rel in files {
        let p = format!("{base}/{rel}");
        let _ = std::fs::remove_file(p);
    }
    let dirs = ["xdg/pulse", "xdg", "session", ""];
    for rel in dirs {
        let p = if rel.is_empty() {
            base.to_string()
        } else {
            format!("{base}/{rel}")
        };
        let _ = std::fs::remove_dir(p);
    }
}

fn main() {
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }

    let bin_dir = get_bin_dir();
    test_quirks_cli(&bin_dir);

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let pid = unsafe { libc::getpid() };
    let tmp_base = format!("/tmp/caracal-comp-test-{pid}-{nanos}");
    let session_dir = format!("{tmp_base}/session");
    let xdg_dir = format!("{tmp_base}/xdg");
    let pulse_dir = format!("{tmp_base}/xdg/pulse");

    for dir in [&tmp_base, &session_dir, &xdg_dir, &pulse_dir] {
        std::fs::create_dir(dir).unwrap_or_else(|e| fail(&format!("mkdir {dir}: {e}")));
        let cdir = CString::new(dir.as_str()).unwrap();
        unsafe {
            libc::chmod(cdir.as_ptr(), 0o700);
        }
    }

    let ctrl_listen = bind_unix_listener(&format!("{session_dir}/ctrl.sock"));
    let input_listen = bind_unix_listener(&format!("{session_dir}/input.sock"));
    let present_listen = bind_unix_listener(&format!("{session_dir}/present.sock"));
    let audio_listen = bind_unix_listener(&format!("{session_dir}/audio_out.sock"));
    let audio_in_listen = bind_unix_listener(&format!("{session_dir}/audio_in.sock"));

    let comp_bin = bin_dir.join("caracal-compositor");
    let client_bin = bin_dir.join("test_wl_client");
    let comp_bin_str = comp_bin
        .to_str()
        .unwrap_or_else(|| fail("bad comp bin path"));
    let client_bin_str = client_bin
        .to_str()
        .unwrap_or_else(|| fail("bad client bin path"));

    let comp_envs = vec![
        format!("CARACAL_HOST_DIR={session_dir}"),
        format!("XDG_RUNTIME_DIR={xdg_dir}"),
        "WAYLAND_DISPLAY=wayland-0".to_string(),
    ];
    let comp_pid = spawn_exec(comp_bin_str, &comp_envs, -1);

    let start = Instant::now();
    let ctrl_conn = wait_accept_peercred(ctrl_listen, start, TEST_TIMEOUT_MS);
    let input_conn = wait_accept_peercred(input_listen, start, TEST_TIMEOUT_MS);

    let wl_sock_path = format!("{xdg_dir}/wayland-0");
    while !std::path::Path::new(&wl_sock_path).exists() && elapsed_ms(start) < TEST_TIMEOUT_MS {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    if !std::path::Path::new(&wl_sock_path).exists() {
        kill_and_reap(comp_pid, libc::SIGKILL);
        fail("wayland-0 socket did not appear");
    }

    let mut client_pipe = [-1 as RawFd; 2];
    if unsafe { libc::pipe2(client_pipe.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        kill_and_reap(comp_pid, libc::SIGKILL);
        fail("pipe2 failed");
    }
    let client_envs = vec![
        format!("XDG_RUNTIME_DIR={xdg_dir}"),
        "WAYLAND_DISPLAY=wayland-0".to_string(),
        "CARACAL_DEMO_W=320".to_string(),
        "CARACAL_DEMO_H=240".to_string(),
        "CARACAL_DEMO_MAX_FRAMES=10".to_string(),
        "CARACAL_DEMO_VERIFY_PTR_LOCK=1".to_string(),
    ];
    let client_pid = spawn_exec(client_bin_str, &client_envs, client_pipe[1]);
    unsafe { libc::close(client_pipe[1]) };

    let mut ctrl_buf = vec![0u8; 4096];
    let mut ctrl_len = 0usize;
    let mut hello_buf = [0u8; size_of::<PresentHello>()];
    let mut hello_len = 0usize;
    let mut log_buf = String::new();
    let mut log_tmp = [0u8; 2048];

    let mut present_conn: RawFd = -1;
    let mut present_memfd: RawFd = -1;
    let mut present_map: *mut u8 = ptr::null_mut();
    let mut present_map_size = 0usize;
    let mut trailer: *mut PresentTrailer = ptr::null_mut();

    let mut got_win_create = false;
    let mut got_present_pair = false;
    let mut got_input_ready = false;
    let mut verified_pixel = false;
    let mut sent_resize_and_input = false;
    let mut saw_resize = false;
    let mut saw_keymap = false;
    let mut saw_mods = false;
    let mut saw_key = false;
    let mut saw_btn_press = false;
    let mut saw_btn_release = false;
    let mut saw_right_click = false;
    let mut saw_axis = false;

    let mut win_token = 0u64;
    let mut win_w = 0u32;
    let mut win_h = 0u32;
    let mut ack_count = 0i32;

    let mut sent_extended_ctrl = false;
    let mut x11_ime_conn: RawFd = -1;
    let ime_sock_path = format!("{session_dir}/x11-ime.sock");
    let mut saw_x11_ime_commit = false;
    let mut saw_ptr_lock_on = false;
    let mut sent_rel_motion = false;
    let mut saw_rel_motion = false;
    let mut saw_ptr_lock_off = false;

    while elapsed_ms(start) < TEST_TIMEOUT_MS {
        if verified_pixel
            && sent_resize_and_input
            && saw_resize
            && saw_keymap
            && saw_mods
            && saw_key
            && saw_btn_press
            && saw_btn_release
            && saw_right_click
            && saw_axis
            && sent_extended_ctrl
            && saw_x11_ime_commit
            && saw_ptr_lock_on
            && sent_rel_motion
            && saw_rel_motion
            && saw_ptr_lock_off
        {
            break;
        }

        let mut pfds = [libc::pollfd {
            fd: -1,
            events: 0,
            revents: 0,
        }; 5];
        let mut nfds = 0usize;

        let idx_ctrl = nfds;
        pfds[nfds] = libc::pollfd {
            fd: ctrl_conn,
            events: libc::POLLIN,
            revents: 0,
        };
        nfds += 1;

        let idx_input = nfds;
        pfds[nfds] = libc::pollfd {
            fd: input_conn,
            events: libc::POLLIN,
            revents: 0,
        };
        nfds += 1;

        let mut idx_pres_listen = None;
        let mut idx_pres = None;
        if present_conn < 0 {
            idx_pres_listen = Some(nfds);
            pfds[nfds] = libc::pollfd {
                fd: present_listen,
                events: libc::POLLIN,
                revents: 0,
            };
            nfds += 1;
        } else {
            idx_pres = Some(nfds);
            pfds[nfds] = libc::pollfd {
                fd: present_conn,
                events: libc::POLLIN,
                revents: 0,
            };
            nfds += 1;
        }

        let idx_log = nfds;
        pfds[nfds] = libc::pollfd {
            fd: client_pipe[0],
            events: libc::POLLIN,
            revents: 0,
        };
        nfds += 1;

        let rc = unsafe { libc::poll(pfds.as_mut_ptr(), nfds as libc::nfds_t, 100) };
        if rc < 0 {
            if last_errno() == libc::EINTR {
                continue;
            }
            fail("poll loop failed");
        }

        // ctrl.sock
        if (pfds[idx_ctrl].revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR)) != 0 {
            let n = unsafe {
                libc::recv(
                    ctrl_conn,
                    ctrl_buf[ctrl_len..].as_mut_ptr().cast(),
                    ctrl_buf.len() - ctrl_len,
                    libc::MSG_DONTWAIT,
                )
            };
            if n > 0 {
                ctrl_len += n as usize;
                let mut off = 0usize;
                while ctrl_len - off >= size_of::<MsgHdr>() {
                    let hdr = from_bytes_copy::<MsgHdr>(&ctrl_buf[off..]).unwrap();
                    if validate_hdr(&hdr, MAGIC_CTRL, CTRL_MAX_CLIP_BYTES).is_err() {
                        fail("invalid ctrl header from compositor");
                    }
                    let total = size_of::<MsgHdr>() + hdr.payload_len as usize;
                    if ctrl_len - off < total {
                        break;
                    }
                    if hdr.msg_type == CTRL_WINDOW_CREATE {
                        if hdr.payload_len as usize != size_of::<CtrlWindowCreate>() {
                            fail("bad WINDOW_CREATE size");
                        }
                        let wc = from_bytes_copy::<CtrlWindowCreate>(
                            &ctrl_buf[off + size_of::<MsgHdr>()..],
                        )
                        .unwrap();
                        let title = cstr_from_buf(&wc.title);
                        if wc.window_token == 0 || wc.width != 320 || wc.height != 240 {
                            fail("unexpected WINDOW_CREATE fields");
                        }
                        if title != "Caracal Demo" {
                            fail(&format!("WINDOW_CREATE title mismatch: '{title}'"));
                        }
                        win_token = wc.window_token;
                        win_w = wc.width;
                        win_h = wc.height;
                        got_win_create = true;
                        println!(
                            "HOST_WINDOW_CREATE token={win_token} {win_w}x{win_h} title=\"{title}\""
                        );
                        let _ = io::stdout().flush();
                    } else if hdr.msg_type == CTRL_WINDOW_RESIZE {
                        if let Some(wr) = from_bytes_copy::<CtrlWindowResize>(
                            &ctrl_buf[off + size_of::<MsgHdr>()..],
                        ) {
                            win_w = wr.width;
                            win_h = wr.height;
                        }
                    } else if hdr.msg_type == CTRL_POINTER_LOCK {
                        if hdr.payload_len as usize != size_of::<CtrlPointerLock>() {
                            fail("bad CTRL_POINTER_LOCK size");
                        }
                        let pl = from_bytes_copy::<CtrlPointerLock>(
                            &ctrl_buf[off + size_of::<MsgHdr>()..],
                        )
                        .unwrap();
                        if pl.window_token != win_token {
                            fail("CTRL_POINTER_LOCK token mismatch");
                        }
                        if pl.mode == POINTER_LOCK_LOCKED {
                            saw_ptr_lock_on = true;
                            if !sent_rel_motion {
                                let rel = InputMsg {
                                    magic: MAGIC_INPUT,
                                    version: PROTO_VERSION,
                                    input_type: INPUT_PTR_REL_MOTION,
                                    time_ms: 150,
                                    code: 0,
                                    value_x: 384,  // +1.5
                                    value_y: -128, // -0.5
                                    flags: 0,
                                    aux0: 0,
                                    aux1: 0,
                                };
                                send_all(input_conn, as_bytes(&rel));
                                sent_rel_motion = true;
                            }
                        } else if pl.mode == POINTER_LOCK_UNLOCKED && saw_ptr_lock_on {
                            saw_ptr_lock_off = true;
                            println!("POINTER_LOCK_AND_REL_MOTION_PASS");
                            let _ = io::stdout().flush();
                        }
                    }
                    off += total;
                }
                if off > 0 {
                    let rem = ctrl_len - off;
                    if rem > 0 {
                        ctrl_buf.copy_within(off..ctrl_len, 0);
                    }
                    ctrl_len = rem;
                }
            } else if n == 0 {
                fail("ctrl.sock closed unexpectedly");
            }
        }

        // input.sock
        if (pfds[idx_input].revents & libc::POLLIN) != 0 {
            let mut b = [0u8; 64];
            let n = unsafe {
                libc::recv(
                    input_conn,
                    b.as_mut_ptr().cast(),
                    b.len(),
                    libc::MSG_DONTWAIT,
                )
            };
            if n > 0 {
                for &byte in &b[..n as usize] {
                    if byte == INPUT_READY {
                        got_input_ready = true;
                    }
                }
            }
        }

        // present.sock accept
        if let Some(i) = idx_pres_listen {
            if (pfds[i].revents & libc::POLLIN) != 0 {
                let cfd = unsafe {
                    libc::accept4(
                        present_listen,
                        ptr::null_mut(),
                        ptr::null_mut(),
                        libc::SOCK_CLOEXEC,
                    )
                };
                if cfd < 0 {
                    fail("present accept failed");
                }
                let euid = unsafe { libc::geteuid() };
                if check_peercred(cfd, euid).is_err() {
                    fail("present SO_PEERCRED failed");
                }
                present_conn = cfd;
            }
        }

        // present.sock read hello or ACKs
        if let Some(i) = idx_pres {
            if (pfds[i].revents & libc::POLLIN) != 0 {
                if !got_present_pair {
                    let n = unsafe {
                        libc::recv(
                            present_conn,
                            hello_buf[hello_len..].as_mut_ptr().cast(),
                            hello_buf.len() - hello_len,
                            libc::MSG_DONTWAIT,
                        )
                    };
                    if n > 0 {
                        hello_len += n as usize;
                    }
                } else {
                    let mut acks = [0u8; 64];
                    let n = unsafe {
                        libc::recv(
                            present_conn,
                            acks.as_mut_ptr().cast(),
                            acks.len(),
                            libc::MSG_DONTWAIT,
                        )
                    };
                    if n > 0 {
                        for &byte in &acks[..n as usize] {
                            if byte == PRESENT_ACK {
                                ack_count += 1;
                            }
                        }
                    } else if n == 0 {
                        if !sent_resize_and_input {
                            fail("present.sock closed unexpectedly");
                        }
                        unsafe { libc::close(present_conn) };
                        present_conn = -1;
                        got_present_pair = false;
                        hello_len = 0;
                    }
                }
            }
        }

        // Pair present.sock once both WINDOW_CREATE and hello arrived
        if got_win_create && !got_present_pair && hello_len == hello_buf.len() {
            let hello = from_bytes_copy::<PresentHello>(&hello_buf).unwrap();
            if hello.magic != MAGIC_META
                || hello.version != PROTO_VERSION
                || hello.window_token != win_token
            {
                fail("present hello mismatch");
            }

            let stride = win_w * 4;
            let tr_off = trailer_offset(stride, win_h);
            let total = tr_off + PRESENT_TRAILER_BYTES as usize;

            if !present_map.is_null() && present_map_size > 0 {
                unsafe { libc::munmap(present_map.cast(), present_map_size) };
            }
            if present_memfd >= 0 {
                unsafe { libc::close(present_memfd) };
            }
            let name = c"caracal-test-present";
            present_memfd = unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC) };
            if present_memfd < 0
                || unsafe { libc::ftruncate(present_memfd, total as libc::off_t) } != 0
            {
                fail("memfd_create/ftruncate failed");
            }
            let mp = unsafe {
                libc::mmap(
                    ptr::null_mut(),
                    total,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED,
                    present_memfd,
                    0,
                )
            };
            if mp == libc::MAP_FAILED {
                fail("mmap present memfd failed");
            }
            present_map = mp.cast::<u8>();
            present_map_size = total;
            trailer = unsafe { present_map.add(tr_off).cast::<PresentTrailer>() };
            unsafe {
                (*trailer).magic = MAGIC_TRLR;
            }

            let meta = PresentMeta {
                magic: MAGIC_META,
                width: win_w,
                height: win_h,
                stride_bytes: stride,
                size: total as u32,
                format: PRESENT_FMT_RGBA8888,
                count: 1,
            };
            send_with_fds(present_conn, as_bytes(&meta), &[present_memfd])
                .unwrap_or_else(|e| fail(&format!("send_with_fds failed: {e}")));
            got_present_pair = true;
            println!("HOST_PRESENT_PAIRED token={win_token} size={total}");
            let _ = io::stdout().flush();
        }

        // Verify pixel (0,0) once >= 3 ACKs received
        if got_present_pair && !verified_pixel && ack_count >= 3 {
            let (px_bytes, px_u32, seq, cw, ch) = unsafe {
                let _ = trailer_read_lock(trailer);
                let mut px = [0u8; 4];
                ptr::copy_nonoverlapping(present_map, px.as_mut_ptr(), 4);
                let u32_val = u32::from_le_bytes(px);
                let seq = (*trailer).compositor_seq;
                let cw = (*trailer).content_width;
                let ch = (*trailer).content_height;
                trailer_read_unlock(trailer);
                (px, u32_val, seq, cw, ch)
            };

            println!(
                "HOST_PIXEL00 bytes=[{:02X},{:02X},{:02X},{:02X}] u32=0x{px_u32:08X} seq={seq} acks={ack_count} {cw}x{ch}",
                px_bytes[0], px_bytes[1], px_bytes[2], px_bytes[3]
            );
            let _ = io::stdout().flush();

            if px_bytes != [0x33, 0x22, 0x11, 0xFF] || px_u32 != 0xFF11_2233 {
                fail("pixel (0,0) RGBA value mismatch");
            }
            if seq < 1 || cw != 320 || ch != 240 {
                fail("trailer metadata mismatch");
            }
            verified_pixel = true;
        }

        // Send resize + synthetic key & BTN_TAP input
        if verified_pixel && !sent_resize_and_input {
            if x11_ime_conn < 0 {
                if let Some(fd) = connect_unix_sock(&ime_sock_path) {
                    x11_ime_conn = fd;
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
            }
            let rhdr = MsgHdr {
                magic: MAGIC_CTRL,
                version: PROTO_VERSION,
                msg_type: CTRL_WINDOW_RESIZE,
                payload_len: size_of::<CtrlWindowResize>() as u32,
                flags: 0,
            };
            let rmsg = CtrlWindowResize {
                window_token: win_token,
                width: 400,
                height: 300,
                scale_fixed16: 0x10000,
                reserved: 0,
            };
            send_all(ctrl_conn, as_bytes(&rhdr));
            send_all(ctrl_conn, as_bytes(&rmsg));

            let shift_down = InputMsg {
                magic: MAGIC_INPUT,
                version: PROTO_VERSION,
                input_type: INPUT_KEY,
                time_ms: 95,
                code: 42, // KEY_LEFTSHIFT
                value_x: 1,
                value_y: 0,
                flags: INPUT_KEY_HAS_MODS,
                aux0: INPUT_KEY_MOD_SHIFT,
                aux1: 0,
            };
            let key_down = InputMsg {
                magic: MAGIC_INPUT,
                version: PROTO_VERSION,
                input_type: INPUT_KEY,
                time_ms: 100,
                code: 30, // KEY_A
                value_x: 1,
                value_y: 0,
                flags: INPUT_KEY_HAS_MODS,
                aux0: INPUT_KEY_MOD_SHIFT,
                aux1: 0,
            };
            let key_up = InputMsg {
                time_ms: 110,
                value_x: 0,
                ..key_down
            };
            let shift_up = InputMsg {
                time_ms: 115,
                value_x: 0,
                aux0: 0,
                ..shift_down
            };
            let btn_tap = InputMsg {
                magic: MAGIC_INPUT,
                version: PROTO_VERSION,
                input_type: INPUT_PTR_BUTTON,
                time_ms: 120,
                code: 0x110 | INPUT_BTN_TAP, // BTN_LEFT | BTN_TAP
                value_x: 1,
                value_y: 0,
                flags: 0,
                aux0: 0,
                aux1: 0,
            };
            let right_down = InputMsg {
                magic: MAGIC_INPUT,
                version: PROTO_VERSION,
                input_type: INPUT_PTR_BUTTON,
                time_ms: 125,
                code: 0x111, // BTN_RIGHT
                value_x: 1,
                value_y: 0,
                flags: 0,
                aux0: 0,
                aux1: 0,
            };
            let right_up = InputMsg {
                time_ms: 130,
                value_x: 0,
                ..right_down
            };
            let scroll = InputMsg {
                magic: MAGIC_INPUT,
                version: PROTO_VERSION,
                input_type: INPUT_PTR_AXIS,
                time_ms: 135,
                code: 0,
                value_x: 0,
                value_y: 15 * 256,
                flags: INPUT_AXIS_FIXED256,
                aux0: 0,
                aux1: 1,
            };
            send_all(input_conn, as_bytes(&shift_down));
            send_all(input_conn, as_bytes(&key_down));
            send_all(input_conn, as_bytes(&key_up));
            send_all(input_conn, as_bytes(&shift_up));
            send_all(input_conn, as_bytes(&btn_tap));
            send_all(input_conn, as_bytes(&right_down));
            send_all(input_conn, as_bytes(&right_up));
            send_all(input_conn, as_bytes(&scroll));
            sent_resize_and_input = true;
        }

        // Send extended ctrl messages: CTRL_DISPLAY_METRICS, CTRL_CLIPBOARD_SET, CTRL_IME_COMMIT
        if sent_resize_and_input && !sent_extended_ctrl && x11_ime_conn >= 0 {
            let dm = CtrlDisplayMetrics {
                width: 1920,
                height: 1080,
                dpi: 240,
                scale_fixed16: 0x20000, // 2.0x
                refresh_mhz: 120_000,
                display_id: 0,
            };
            let dm_hdr = MsgHdr {
                magic: MAGIC_CTRL,
                version: PROTO_VERSION,
                msg_type: CTRL_DISPLAY_METRICS,
                payload_len: size_of::<CtrlDisplayMetrics>() as u32,
                flags: 0,
            };
            send_all(ctrl_conn, as_bytes(&dm_hdr));
            send_all(ctrl_conn, as_bytes(&dm));

            let mime = b"text/plain;charset=utf-8";
            let clip_data = b"hello caracal";
            let clip_hdr = CtrlClipboardHdr {
                mime_len: mime.len() as u32,
                data_len: clip_data.len() as u32,
                serial: 7,
                flags: 0,
            };
            let clip_mh = MsgHdr {
                magic: MAGIC_CTRL,
                version: PROTO_VERSION,
                msg_type: CTRL_CLIPBOARD_SET,
                payload_len: (size_of::<CtrlClipboardHdr>() + mime.len() + clip_data.len()) as u32,
                flags: 0,
            };
            send_all(ctrl_conn, as_bytes(&clip_mh));
            send_all(ctrl_conn, as_bytes(&clip_hdr));
            send_all(ctrl_conn, mime);
            send_all(ctrl_conn, clip_data);

            let ime_text = "こんにちは".as_bytes();
            let ime_hdr = CtrlImeCommitHdr {
                text_len: ime_text.len() as u32,
                cursor_pos: ime_text.len() as i32,
                flags: 0,
                reserved: 0,
            };
            let ime_mh = MsgHdr {
                magic: MAGIC_CTRL,
                version: PROTO_VERSION,
                msg_type: CTRL_IME_COMMIT,
                payload_len: (size_of::<CtrlImeCommitHdr>() + ime_text.len()) as u32,
                flags: 0,
            };
            send_all(ctrl_conn, as_bytes(&ime_mh));
            send_all(ctrl_conn, as_bytes(&ime_hdr));
            send_all(ctrl_conn, ime_text);

            let mut len_buf = [0u8; 4];
            if recv_exact_timeout(x11_ime_conn, &mut len_buf, TEST_TIMEOUT_MS, start) {
                let n = u32::from_le_bytes(len_buf) as usize;
                let mut text_buf = vec![0u8; n];
                if recv_exact_timeout(x11_ime_conn, &mut text_buf, TEST_TIMEOUT_MS, start)
                    && text_buf == ime_text
                {
                    saw_x11_ime_commit = true;
                    println!("EXTENDED_CTRL_AND_X11_IME_CHECK_PASS bytes={n}");
                    let _ = io::stdout().flush();
                } else {
                    fail("x11-ime.sock payload mismatch");
                }
            } else {
                fail("x11-ime.sock timed out waiting for CTRL_IME_COMMIT forward");
            }

            sent_extended_ctrl = true;
        }

        // Read test_wl_client stdout
        if (pfds[idx_log].revents & libc::POLLIN) != 0 {
            let n =
                unsafe { libc::read(client_pipe[0], log_tmp.as_mut_ptr().cast(), log_tmp.len()) };
            if n > 0 {
                log_buf.push_str(&String::from_utf8_lossy(&log_tmp[..n as usize]));
                if log_buf.contains("WL_CLIENT_RESIZE w=400 h=300") {
                    saw_resize = true;
                }
                if log_buf.contains("WL_CLIENT_KEYMAP format=1 size=")
                    && !log_buf.contains("WL_CLIENT_KEYMAP format=1 size=0\n")
                {
                    saw_keymap = true;
                }
                if log_buf.contains("WL_CLIENT_MODS depressed=1 locked=0") {
                    saw_mods = true;
                }
                if log_buf.contains("WL_CLIENT_INPUT type=key code=30 state=1") {
                    saw_key = true;
                }
                if log_buf.contains("WL_CLIENT_INPUT type=ptr_button btn=272 state=1") {
                    saw_btn_press = true;
                }
                if log_buf.contains("WL_CLIENT_INPUT type=ptr_button btn=272 state=0") {
                    saw_btn_release = true;
                }
                if log_buf.contains("WL_CLIENT_INPUT type=ptr_button btn=273 state=1") {
                    saw_right_click = true;
                }
                if log_buf.contains("WL_CLIENT_INPUT type=ptr_axis axis=0 val=15") {
                    saw_axis = true;
                }
                if log_buf.contains("WL_CLIENT_REL_MOTION dx=1.50 dy=-0.50") {
                    saw_rel_motion = true;
                }
            }
        }
    }

    if !got_win_create {
        fail("never received WINDOW_CREATE");
    }
    if !got_present_pair {
        fail("never paired present.sock");
    }
    if !verified_pixel {
        fail("never received >= 3 ACKs or verified pixel");
    }
    if !got_input_ready {
        fail("never received INPUT_READY");
    }
    if !saw_resize {
        fail("client never logged WL_CLIENT_RESIZE w=400 h=300");
    }
    if !saw_keymap {
        eprintln!("client log:\n{log_buf}");
        fail("client never received XKB v1 keymap");
    }
    if !saw_mods {
        eprintln!("client log:\n{log_buf}");
        fail("client never logged modifier shift depressed=1");
    }
    if !saw_key {
        fail("client never logged WL_CLIENT_INPUT type=key");
    }
    if !saw_btn_press || !saw_btn_release {
        eprintln!("client log:\n{log_buf}");
        fail("client never logged BTN_TAP press+release");
    }
    if !saw_right_click {
        eprintln!("client log:\n{log_buf}");
        fail("client never logged right-click BTN_RIGHT");
    }
    if !saw_axis {
        eprintln!("client log:\n{log_buf}");
        fail("client never logged fixed-256 vertical scroll axis");
    }
    if !sent_extended_ctrl || !saw_x11_ime_commit {
        fail("extended ctrl/IME checks did not complete");
    }
    if !saw_ptr_lock_on || !sent_rel_motion || !saw_rel_motion || !saw_ptr_lock_off {
        eprintln!("client log:\n{log_buf}");
        fail("pointer lock / relative motion E2E check did not complete");
    }

    // Verify SIGKILL on compositor causes clean EOF on ctrl.sock without hanging
    unsafe {
        libc::kill(comp_pid, libc::SIGKILL);
    }
    let mut eof_pfd = libc::pollfd {
        fd: ctrl_conn,
        events: libc::POLLIN,
        revents: 0,
    };
    let erc = unsafe { libc::poll(&mut eof_pfd, 1, 2000) };
    if erc <= 0 {
        fail("ctrl.sock did not signal EOF after compositor SIGKILL");
    }
    let mut dummy = 0u8;
    let er = unsafe {
        libc::recv(
            ctrl_conn,
            (&mut dummy as *mut u8).cast(),
            1,
            libc::MSG_DONTWAIT,
        )
    };
    if er > 0 {
        fail("unexpected bytes on ctrl.sock after SIGKILL");
    }
    println!("HOST_SIGKILL_EOF_PASS");
    let _ = io::stdout().flush();

    kill_and_reap(comp_pid, libc::SIGKILL);
    kill_and_reap(client_pid, libc::SIGTERM);

    unsafe {
        if !present_map.is_null() {
            libc::munmap(present_map.cast(), present_map_size);
        }
        if present_memfd >= 0 {
            libc::close(present_memfd);
        }
        if present_conn >= 0 {
            libc::close(present_conn);
        }
        if x11_ime_conn >= 0 {
            libc::close(x11_ime_conn);
        }
        libc::close(client_pipe[0]);
        libc::close(ctrl_conn);
        libc::close(input_conn);
    }

    test_audio_forwarding(
        &bin_dir,
        &session_dir,
        &pulse_dir,
        audio_listen,
        audio_in_listen,
    );

    unsafe {
        libc::close(ctrl_listen);
        libc::close(input_listen);
        libc::close(present_listen);
        libc::close(audio_listen);
        libc::close(audio_in_listen);
    }
    cleanup_tmpdir(&tmp_base);

    test_swapchain_handshake_and_fallback(&bin_dir);

    println!("COMPOSITOR_HOST_TEST_PASS");
}
