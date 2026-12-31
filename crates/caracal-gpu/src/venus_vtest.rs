use core::ffi::{c_void, CStr};
use core::mem::zeroed;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const START_TIMEOUT: Duration = Duration::from_millis(500);
const POLL_INTERVAL: Duration = Duration::from_millis(10);
const WATCHDOG_POLL: Duration = Duration::from_millis(50);
const BACKOFF_BASE_MS: u64 = 100;
const BACKOFF_MAX_MS: u64 = 1_600;
const RESTART_WINDOW: Duration = Duration::from_secs(60);
const MAX_RESTARTS_PER_WINDOW: u32 = 5;
const ENV_SERVER_BIN: &str = "CARACAL_VENUS_SERVER_BIN";
const ENV_RENDER_SERVER_BIN: &str = "CARACAL_VENUS_RENDER_SERVER_BIN";

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    meta.is_file() && (meta.permissions().mode() & 0o111) != 0
}

fn current_library_dir() -> Option<PathBuf> {
    let sym = find_virgl_server_binary as *const () as *const c_void;
    let mut info: libc::Dl_info = unsafe { zeroed() };
    if unsafe { libc::dladdr(sym, &mut info) } != 0 && !info.dli_fname.is_null() {
        let cstr = unsafe { CStr::from_ptr(info.dli_fname) };
        if let Ok(path_str) = cstr.to_str() {
            if let Some(parent) = Path::new(path_str).parent() {
                if !parent.as_os_str().is_empty() {
                    return Some(parent.to_path_buf());
                }
            }
        }
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
}

pub fn find_virgl_server_binary() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var(ENV_SERVER_BIN) {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            let candidate = PathBuf::from(trimmed);
            return is_executable_file(&candidate).then_some(candidate);
        }
    }
    let dir = current_library_dir()?;
    for name in ["libcaracal_virgl_server.so", "virgl_test_server"] {
        let candidate = dir.join(name);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

pub fn find_virgl_render_server_binary(server_bin: &Path) -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var(ENV_RENDER_SERVER_BIN) {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            let candidate = PathBuf::from(trimmed);
            return is_executable_file(&candidate).then_some(candidate);
        }
    }
    let search_dirs = [
        server_bin.parent().map(Path::to_path_buf),
        current_library_dir(),
    ];
    for dir in search_dirs.into_iter().flatten() {
        for name in ["libcaracal_virgl_render_server.so", "virgl_render_server"] {
            let candidate = dir.join(name);
            if is_executable_file(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

fn spawn_and_wait(bin: &Path, render_bin: Option<&Path>, sock_path: &Path) -> Option<Child> {
    unlink_quiet(sock_path);
    let mut cmd = Command::new(bin);
    cmd.arg("--no-fork")
        .arg("--multi-clients")
        .arg("--no-virgl")
        .arg("--venus")
        .arg("--socket-path")
        .arg(sock_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(rb) = render_bin {
        cmd.env("RENDER_SERVER_EXEC_PATH", rb);
    }
    let mut child = cmd.spawn().ok()?;
    let deadline = Instant::now() + START_TIMEOUT;
    while Instant::now() < deadline {
        if sock_path.exists() {
            chmod_0600(sock_path);
            return Some(child);
        }
        if !matches!(child.try_wait(), Ok(None)) {
            let _ = child.wait();
            unlink_quiet(sock_path);
            return None;
        }
        thread::sleep(POLL_INTERVAL);
    }
    let _ = child.kill();
    let _ = child.wait();
    unlink_quiet(sock_path);
    None
}

fn sleep_interruptible(duration: Duration, stop_flag: &AtomicBool) -> bool {
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        if stop_flag.load(Ordering::Acquire) {
            return false;
        }
        let rem = deadline.saturating_duration_since(Instant::now());
        thread::sleep(rem.min(WATCHDOG_POLL));
    }
    !stop_flag.load(Ordering::Acquire)
}

fn watchdog_loop(
    bin: PathBuf,
    render_bin: Option<PathBuf>,
    sock_path: PathBuf,
    stop_flag: Arc<AtomicBool>,
    child_slot: Arc<Mutex<Option<Child>>>,
    restarts: Arc<AtomicU32>,
) {
    let mut window_start = Instant::now();
    let mut window_restarts = 0u32;
    let mut backoff_ms = BACKOFF_BASE_MS;

    while !stop_flag.load(Ordering::Acquire) {
        thread::sleep(WATCHDOG_POLL);
        if stop_flag.load(Ordering::Acquire) {
            break;
        }
        let exited = {
            let mut guard = child_slot.lock().unwrap_or_else(|e| e.into_inner());
            match guard.as_mut() {
                Some(child) => !matches!(child.try_wait(), Ok(None)),
                None => true,
            }
        };
        if !exited {
            continue;
        }
        if window_start.elapsed() >= RESTART_WINDOW {
            window_start = Instant::now();
            window_restarts = 0;
            backoff_ms = BACKOFF_BASE_MS;
        }
        if window_restarts >= MAX_RESTARTS_PER_WINDOW {
            break;
        }
        if !sleep_interruptible(Duration::from_millis(backoff_ms), &stop_flag) {
            break;
        }
        if let Some(new_child) = spawn_and_wait(&bin, render_bin.as_deref(), &sock_path) {
            let mut guard = child_slot.lock().unwrap_or_else(|e| e.into_inner());
            if stop_flag.load(Ordering::Acquire) {
                let mut c = new_child;
                let _ = c.kill();
                let _ = c.wait();
                unlink_quiet(&sock_path);
                break;
            }
            *guard = Some(new_child);
            window_restarts += 1;
            restarts.fetch_add(1, Ordering::Relaxed);
        } else {
            window_restarts += 1;
        }
        backoff_ms = (backoff_ms * 2).min(BACKOFF_MAX_MS);
    }
}

pub struct VenusVtestBridge {
    stop_flag: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
    restarts: Arc<AtomicU32>,
    watchdog: Option<JoinHandle<()>>,
    sock_path: PathBuf,
}

impl VenusVtestBridge {
    pub fn try_start(caps_dir: &Path) -> Option<Self> {
        let bin = find_virgl_server_binary()?;
        let render_bin = find_virgl_render_server_binary(&bin);
        let sock_path = caps_dir.join("venus.sock");
        let child = spawn_and_wait(&bin, render_bin.as_deref(), &sock_path)?;

        let stop_flag = Arc::new(AtomicBool::new(false));
        let child_slot = Arc::new(Mutex::new(Some(child)));
        let restarts = Arc::new(AtomicU32::new(0));

        let wd_stop = Arc::clone(&stop_flag);
        let wd_child = Arc::clone(&child_slot);
        let wd_restarts = Arc::clone(&restarts);
        let wd_sock = sock_path.clone();
        let watchdog = thread::Builder::new()
            .name(String::from("caracal-venus-wd"))
            .spawn(move || watchdog_loop(bin, render_bin, wd_sock, wd_stop, wd_child, wd_restarts))
            .ok();

        Some(Self {
            stop_flag,
            child: child_slot,
            restarts,
            watchdog,
            sock_path,
        })
    }

    pub fn socket_path(&self) -> &Path {
        &self.sock_path
    }

    pub fn restart_count(&self) -> u32 {
        self.restarts.load(Ordering::Relaxed)
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(handle) = self.watchdog.take() {
            let _ = handle.join();
        }
        let child_opt = {
            let mut guard = self.child.lock().unwrap_or_else(|e| e.into_inner());
            guard.take()
        };
        if let Some(mut child) = child_opt {
            let _ = child.kill();
            let _ = child.wait();
        }
        unlink_quiet(&self.sock_path);
    }
}

impl Drop for VenusVtestBridge {
    fn drop(&mut self) {
        self.stop();
    }
}

fn chmod_0600(path: &Path) {
    if let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) {
        unsafe {
            let _ = libc::chmod(c_path.as_ptr(), 0o600);
        }
    }
}

fn unlink_quiet(path: &Path) {
    if let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) {
        unsafe {
            libc::unlink(c_path.as_ptr());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    fn unique_dir(tag: &str) -> PathBuf {
        let ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        std::env::temp_dir().join(format!("caracal-venus-{tag}-{}-{ns}", std::process::id()))
    }

    #[test]
    fn nonexistent_override_returns_none() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = unique_dir("missing");
        std::fs::create_dir_all(&dir).unwrap();
        let prev = std::env::var_os(ENV_SERVER_BIN);
        unsafe {
            std::env::set_var(ENV_SERVER_BIN, dir.join("does-not-exist"));
        }
        assert!(find_virgl_server_binary().is_none());
        assert!(VenusVtestBridge::try_start(&dir).is_none());
        match prev {
            Some(v) => unsafe { std::env::set_var(ENV_SERVER_BIN, v) },
            None => unsafe { std::env::remove_var(ENV_SERVER_BIN) },
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn start_enforces_0600_watchdog_restarts_and_stop_cleans_up() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = unique_dir("mock");
        std::fs::create_dir_all(&dir).unwrap();
        let render_bin = dir.join("libcaracal_virgl_render_server.so");
        std::fs::write(&render_bin, "#!/usr/bin/env bash\nexit 0\n").unwrap();
        let mut rperms = std::fs::metadata(&render_bin).unwrap().permissions();
        rperms.set_mode(0o755);
        std::fs::set_permissions(&render_bin, rperms).unwrap();

        let args_log = dir.join("args.log");
        let script = dir.join("mock_virgl_server.sh");
        let body = format!(
            r#"#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" > "{log}"
printf 'RENDER_SERVER_EXEC_PATH=%s\n' "${{RENDER_SERVER_EXEC_PATH:-}}" >> "{log}"
sock=""
while [[ $# -gt 0 ]]; do
  if [[ "$1" == "--socket-path" ]]; then
    sock="$2"
    shift 2
  else
    shift
  fi
done
exec python3 - "$sock" <<'PY'
import os, signal, socket, sys, time
p = sys.argv[1]
s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.bind(p)
os.chmod(p, 0o666)
s.listen(1)
signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
while True:
    time.sleep(0.1)
PY
"#,
            log = args_log.display()
        );
        std::fs::write(&script, body).unwrap();
        let mut perms = std::fs::metadata(&script).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).unwrap();

        let prev = std::env::var_os(ENV_SERVER_BIN);
        let prev_render = std::env::var_os(ENV_RENDER_SERVER_BIN);
        unsafe {
            std::env::set_var(ENV_SERVER_BIN, &script);
            std::env::remove_var(ENV_RENDER_SERVER_BIN);
        }
        let mut bridge = VenusVtestBridge::try_start(&dir).expect("mock bridge should start");
        let sock = bridge.socket_path().to_path_buf();
        assert!(sock.exists());
        let mode = std::fs::metadata(&sock).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "venus.sock must be chmodded to 0600");
        let recorded = std::fs::read_to_string(&args_log).unwrap();
        assert!(
            recorded.contains("--no-fork --multi-clients --no-virgl --venus --socket-path"),
            "unexpected mock args: {recorded}"
        );
        assert!(
            recorded.contains(&format!("RENDER_SERVER_EXEC_PATH={}", render_bin.display())),
            "missing RENDER_SERVER_EXEC_PATH in: {recorded}"
        );

        // Simulate crash and verify watchdog auto-restarts and re-applies 0600.
        {
            let mut guard = bridge.child.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(ref mut c) = *guard {
                let _ = c.kill();
            }
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && bridge.restart_count() == 0 {
            thread::sleep(Duration::from_millis(25));
        }
        assert!(bridge.restart_count() >= 1, "watchdog should restart child");
        assert!(sock.exists(), "venus.sock must exist after restart");
        let mode_after = std::fs::metadata(&sock).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode_after, 0o600, "restarted venus.sock must be 0600");

        bridge.stop();
        assert!(!sock.exists(), "venus.sock must be unlinked on stop");

        match prev {
            Some(v) => unsafe { std::env::set_var(ENV_SERVER_BIN, v) },
            None => unsafe { std::env::remove_var(ENV_SERVER_BIN) },
        }
        match prev_render {
            Some(v) => unsafe { std::env::set_var(ENV_RENDER_SERVER_BIN, v) },
            None => unsafe { std::env::remove_var(ENV_RENDER_SERVER_BIN) },
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
