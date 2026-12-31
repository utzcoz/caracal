use core::ffi::{c_void, CStr};
use core::mem::zeroed;
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const START_TIMEOUT: Duration = Duration::from_millis(500);
const POLL_INTERVAL: Duration = Duration::from_millis(10);
const ENV_SERVER_BIN: &str = "CARACAL_VENUS_SERVER_BIN";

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

pub struct VenusVtestBridge {
    child: Option<Child>,
    sock_path: PathBuf,
}

impl VenusVtestBridge {
    pub fn try_start(caps_dir: &Path) -> Option<Self> {
        let bin = find_virgl_server_binary()?;
        let sock_path = caps_dir.join("venus.sock");
        unlink_quiet(&sock_path);

        let child = Command::new(&bin)
            .arg("--venus")
            .arg("--socket-path")
            .arg(&sock_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;

        let mut bridge = Self {
            child: Some(child),
            sock_path,
        };

        let deadline = Instant::now() + START_TIMEOUT;
        while Instant::now() < deadline {
            if bridge.sock_path.exists() {
                chmod_0600(&bridge.sock_path);
                return Some(bridge);
            }
            if let Some(ref mut proc) = bridge.child {
                if !matches!(proc.try_wait(), Ok(None)) {
                    bridge.stop();
                    return None;
                }
            }
            thread::sleep(POLL_INTERVAL);
        }

        bridge.stop();
        None
    }

    pub fn socket_path(&self) -> &Path {
        &self.sock_path
    }

    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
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
    use std::sync::Mutex;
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
    fn start_enforces_0600_and_stop_cleans_up() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = unique_dir("mock");
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("mock_virgl_server.sh");
        let body = r#"#!/usr/bin/env bash
set -euo pipefail
sock=""
while [[ $# -gt 0 ]]; do
  if [[ "$1" == "--socket-path" ]]; then
    sock="$2"
    shift 2
  else
    shift
  fi
done
python3 - "$sock" <<'PY'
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
"#;
        std::fs::write(&script, body).unwrap();
        let mut perms = std::fs::metadata(&script).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).unwrap();

        let prev = std::env::var_os(ENV_SERVER_BIN);
        unsafe {
            std::env::set_var(ENV_SERVER_BIN, &script);
        }
        let mut bridge = VenusVtestBridge::try_start(&dir).expect("mock bridge should start");
        let sock = bridge.socket_path().to_path_buf();
        assert!(sock.exists());
        let mode = std::fs::metadata(&sock).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "venus.sock must be chmodded to 0600");
        bridge.stop();
        assert!(!sock.exists(), "venus.sock must be unlinked on stop");

        match prev {
            Some(v) => unsafe { std::env::set_var(ENV_SERVER_BIN, v) },
            None => unsafe { std::env::remove_var(ENV_SERVER_BIN) },
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
