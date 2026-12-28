use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::codec::{ExecResponse, SpawnRequest};

pub const DEFAULT_EXEC_TIMEOUT_SECS: u64 = 30;
pub const DEFAULT_MAX_OUTPUT_BYTES: usize = 4 * 1024 * 1024;
const POLL_INTERVAL: Duration = Duration::from_millis(10);
const TIMEOUT_EXIT_CODE: i32 = 124;

#[derive(Clone, Copy, Debug)]
pub struct ExecConfig {
    pub timeout: Duration,
    pub max_output_bytes: usize,
}

impl Default for ExecConfig {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(DEFAULT_EXEC_TIMEOUT_SECS),
            max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES,
        }
    }
}

fn spawn_bounded_reader<R: Read + Send + 'static>(
    mut reader: R,
    shared: Arc<Mutex<Vec<u8>>>,
    limit: usize,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut chunk = [0u8; 4096];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    let mut buf = shared.lock().unwrap_or_else(|e| e.into_inner());
                    if buf.len() < limit {
                        let keep = (limit - buf.len()).min(n);
                        buf.extend_from_slice(&chunk[..keep]);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    })
}

pub fn execute_request(req: &SpawnRequest, cfg: &ExecConfig) -> ExecResponse {
    if req.command.is_empty() || req.command[0].is_empty() {
        return ExecResponse {
            exit_code: -1,
            output: String::from("empty command"),
        };
    }

    let mut cmd = Command::new(&req.command[0]);
    if req.command.len() > 1 {
        cmd.args(&req.command[1..]);
    }
    if !req.working_dir.is_empty() && Path::new(&req.working_dir).is_dir() {
        cmd.current_dir(&req.working_dir);
    }
    for (k, v) in &req.env {
        cmd.env(k, v);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return ExecResponse {
                exit_code: -1,
                output: format!("failed to spawn '{}': {e}", req.command[0]),
            };
        }
    };

    let shared = Arc::new(Mutex::new(Vec::new()));
    let stdout_thread = child
        .stdout
        .take()
        .map(|out| spawn_bounded_reader(out, Arc::clone(&shared), cfg.max_output_bytes));
    let stderr_thread = child
        .stderr
        .take()
        .map(|err| spawn_bounded_reader(err, Arc::clone(&shared), cfg.max_output_bytes));

    let start = Instant::now();
    let mut timed_out = false;
    let exit_code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code().unwrap_or(-1),
            Ok(None) => {
                if start.elapsed() >= cfg.timeout {
                    timed_out = true;
                    let _ = child.kill();
                    let _ = child.wait();
                    break TIMEOUT_EXIT_CODE;
                }
                thread::sleep(POLL_INTERVAL);
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break -1;
            }
        }
    };

    if let Some(h) = stdout_thread {
        let _ = h.join();
    }
    if let Some(h) = stderr_thread {
        let _ = h.join();
    }

    let raw = shared.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let mut output = String::from_utf8_lossy(&raw).into_owned();
    if timed_out {
        output.push_str("\n[caracal-avf-agent: command timed out]\n");
    }
    ExecResponse { exit_code, output }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_req(command: Vec<&str>) -> SpawnRequest {
        SpawnRequest {
            rootfs_path: String::new(),
            working_dir: String::new(),
            fake_root: false,
            anon_exec: false,
            command: command.into_iter().map(String::from).collect(),
            env: Vec::new(),
            bind_mounts: Vec::new(),
        }
    }

    #[test]
    fn executes_echo_with_env_and_cwd() {
        let mut req = base_req(vec![
            "/bin/sh",
            "-c",
            "printf '%s:%s' \"$CARACAL_TEST\" \"$PWD\"",
        ]);
        req.working_dir = String::from("/tmp");
        req.env
            .push((String::from("CARACAL_TEST"), String::from("ok")));
        let resp = execute_request(&req, &ExecConfig::default());
        assert_eq!(resp.exit_code, 0);
        assert_eq!(resp.output, "ok:/tmp");
    }

    #[test]
    fn reports_nonzero_exit_and_empty_command() {
        let empty = execute_request(&base_req(vec![]), &ExecConfig::default());
        assert_eq!(empty.exit_code, -1);

        let nonzero = execute_request(
            &base_req(vec!["/bin/sh", "-c", "exit 7"]),
            &ExecConfig::default(),
        );
        assert_eq!(nonzero.exit_code, 7);
    }

    #[test]
    fn enforces_timeout_and_output_truncation() {
        let slow_cfg = ExecConfig {
            timeout: Duration::from_millis(120),
            max_output_bytes: 1024,
        };
        let timed = execute_request(&base_req(vec!["/bin/sh", "-c", "sleep 5"]), &slow_cfg);
        assert_eq!(timed.exit_code, TIMEOUT_EXIT_CODE);
        assert!(timed.output.contains("timed out"));

        let small_cfg = ExecConfig {
            timeout: Duration::from_secs(5),
            max_output_bytes: 16,
        };
        let trunc = execute_request(
            &base_req(vec![
                "/bin/sh",
                "-c",
                "printf '0123456789abcdefghijklmnopqrstuvwxyz'",
            ]),
            &small_cfg,
        );
        assert_eq!(trunc.exit_code, 0);
        assert_eq!(trunc.output.len(), 16);
        assert_eq!(trunc.output, "0123456789abcdef");
    }
}
