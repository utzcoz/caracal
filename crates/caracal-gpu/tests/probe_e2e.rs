use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use caracal_gpu::server::GpuServer;

#[test]
fn caracal_gpu_probe_end_to_end() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let temp_dir: PathBuf = std::env::temp_dir().join(format!(
        "caracal-gpu-probe-e2e-{}-{nonce}",
        std::process::id()
    ));

    let mut server = GpuServer::start(&temp_dir, false).expect("GpuServer::start");
    let probe_bin = env!("CARGO_BIN_EXE_caracal-gpu-probe");
    let output = Command::new(probe_bin)
        .env("CARACAL_CAPS_DIR", &temp_dir)
        .output()
        .expect("spawn caracal-gpu-probe");

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    server.stop();
    let _ = std::fs::remove_dir_all(&temp_dir);

    assert!(
        output.status.success(),
        "probe failed ({}): stdout={stdout} stderr={stderr}",
        output.status
    );
    assert!(
        stdout.contains("CARACAL_GPU_PROBE_PASS"),
        "missing pass marker: stdout={stdout}"
    );
}
