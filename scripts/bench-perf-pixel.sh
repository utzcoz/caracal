#!/usr/bin/env bash
set -euo pipefail

# Runs Caracal's Linux runtime performance benchmark and profiling suite on a
# connected Pixel / Android device and writes build/perf-report.{json,md}.
#
# Benchmarks:
#   1. execve spawn latency (50 iterations of /bin/true)
#   2. stat/open/close syscall throughput (5,000 ops via Python or shell)
#   3. tar extract throughput (16 MB multi-file archive)
#   4. 32 MB sha256sum compute baseline (non-trapped CPU throughput)
#   5. CARACAL_TRACEBOX_PROFILE=1 top syscall hotspots during dpkg-query + tar
#   6. Pure-Rust CAS upscaler microbenchmark (host or device check note)
#
# Usage:
#   scripts/bench-perf-pixel.sh [--serial <adb-serial>] [--pkg <android-pkg>] [--out <json-path>] [--reuse-rootfs] [<adb-serial>]

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SERIAL="${ANDROID_SERIAL:-}"
APP_PKG="dev.caracal.app.play"
OUT_JSON="${ROOT}/build/perf-report.json"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --serial) SERIAL="$2"; shift 2 ;;
    --pkg) APP_PKG="$2"; shift 2 ;;
    --out) OUT_JSON="$2"; shift 2 ;;
    --reuse-rootfs) shift ;;
    -h|--help) sed -n '3,16p' "$0"; exit 0 ;;
    -*) echo "error: unknown option: $1" >&2; exit 2 ;;
    *) SERIAL="$1"; shift ;;
  esac
done

if [[ -z "${SERIAL}" ]]; then
  echo "error: --serial <adb-serial> (or ANDROID_SERIAL) is required" >&2
  exit 2
fi

if [[ "$(adb -s "${SERIAL}" get-state 2>/dev/null || true)" != "device" ]]; then
  echo "error: device '${SERIAL}' is not in 'device' state" >&2
  exit 1
fi

mkdir -p "$(dirname "${OUT_JSON}")"
OUT_MD="${OUT_JSON%.json}.md"

APK_PATH="$(adb -s "${SERIAL}" shell pm path "${APP_PKG}" | tr -d '\r' | sed 's/^package://' | head -n 1)"
if [[ -z "${APK_PATH}" ]]; then
  echo "error: package ${APP_PKG} not installed on ${SERIAL}" >&2
  exit 1
fi
ABI="$(adb -s "${SERIAL}" shell getprop ro.product.cpu.abi | tr -d '\r\n')"
case "${ABI}" in
  arm64-v8a) LIB_ARCH="arm64" ;;
  x86_64) LIB_ARCH="x86_64" ;;
  *) echo "error: unsupported device ABI '${ABI}'" >&2; exit 1 ;;
esac
NATIVE_LIB_DIR="$(dirname "${APK_PATH}")/lib/${LIB_ARCH}"

echo "=== Caracal Pixel Performance Benchmark Suite ==="
echo "Serial: ${SERIAL}"
echo "App:    ${APP_PKG}"
echo "Output: ${OUT_JSON}"

python3 - <<'PY' "${SERIAL}" "${APP_PKG}" "${NATIVE_LIB_DIR}" "${OUT_JSON}" "${OUT_MD}"
import json
import re
import shlex
import subprocess
import sys
import time
from datetime import datetime, timezone

serial, app_pkg, native_lib_dir, out_json, out_md = sys.argv[1:6]

def run_guest(guest_cmd, profile=False, timeout=300):
    tb = shlex.quote(native_lib_dir + "/libcaracal_tracebox.so")
    ldr = shlex.quote(native_lib_dir + "/libcaracal_loader.so")
    prof_env = "CARACAL_TRACEBOX_PROFILE=1 " if profile else ""
    inner_cmd = (
        f'FILES="$(pwd)/files"; '
        f'mkdir -p "$FILES/run"; '
        f'[ -s "$FILES/run/proc-version" ] || '
        f'  (printf "Linux version %s-caracal (caracal@android) #1 SMP PREEMPT\\n" "$(uname -r)" > "$FILES/run/proc-version" && chmod 644 "$FILES/run/proc-version"); '
        f'[ -s "$FILES/run/resolv.conf" ] || '
        f'  cp "$FILES/rootfs/etc/resolv.conf" "$FILES/run/resolv.conf" 2>/dev/null || '
        f'  printf "nameserver 8.8.8.8\\n" > "$FILES/run/resolv.conf"; '
        f'exec env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin '
        f'HOME=/root TERM=xterm-256color LANG=C.UTF-8 {prof_env}'
        f'sh -c \'exec "$@"\' _ {tb} '
        f'-r "$FILES/rootfs" -l {ldr} '
        f'-0 --landlock-profile admin --anon-exec '
        f'-b "$FILES/run/resolv.conf:/etc/resolv.conf" '
        f'-b "$FILES/run/proc-version:/proc/version" '
        f'-- /bin/sh -c {shlex.quote(guest_cmd)}'
    )
    t0 = time.monotonic()
    proc = subprocess.run(
        ["adb", "-s", serial, "shell", f"run-as {app_pkg} sh -c {shlex.quote(inner_cmd)}"],
        capture_output=True,
        text=True,
        timeout=timeout,
    )
    dt = time.monotonic() - t0
    return proc.returncode, (proc.stdout or ""), (proc.stderr or ""), dt

metrics = {}

# 1. execve spawn latency (50 x /bin/true)
rc, out, err, dt = run_guest("i=0; while [ $i -lt 50 ]; do /bin/true; i=$((i+1)); done", profile=True)
exec_ms = (dt * 1000.0) / 50.0
metrics["execve_50x_total_ms"] = round(dt * 1000.0, 2)
metrics["execve_avg_ms"] = round(exec_ms, 2)
print(f"1. execve 50x /bin/true: {dt*1000:.1f} ms total ({exec_ms:.2f} ms/spawn) rc={rc}")

# 2. stat/open/close throughput (5000 ops)
STAT_SCRIPT = r"""
if command -v python3 >/dev/null 2>&1; then
  python3 - <<'P'
import os, time
t0 = time.monotonic()
for _ in range(2500):
    os.stat("/etc/debian_version")
    fd = os.open("/etc/debian_version", os.O_RDONLY)
    os.close(fd)
dt = time.monotonic() - t0
print(f"STAT_OPEN_MS={dt*1000:.2f}")
P
else
  echo "STAT_OPEN_MS=-1"
fi
"""
rc, out, err, dt = run_guest(STAT_SCRIPT, profile=True)
m = re.search(r"STAT_OPEN_MS=([0-9.-]+)", out)
stat_ms = float(m.group(1)) if m else -1.0
metrics["stat_open_5000_ms"] = stat_ms
metrics["stat_open_ops_per_sec"] = round(5000.0 / (stat_ms / 1000.0), 1) if stat_ms > 0 else -1.0
print(f"2. stat/open/close 5000 ops: {stat_ms:.1f} ms ({metrics['stat_open_ops_per_sec']} ops/s)")

# 3. tar extract throughput (16 MB multi-file archive)
TAR_SCRIPT = r"""
set -eu
BASE="/tmp/caracal-bench-tar"
rm -rf "$BASE"
mkdir -p "$BASE/src" "$BASE/dst"
i=0
while [ $i -lt 16 ]; do
  dd if=/dev/zero of="$BASE/src/chunk-$i.bin" bs=1048576 count=1 2>/dev/null
  i=$((i+1))
done
tar -cf "$BASE/archive.tar" -C "$BASE/src" .
if command -v python3 >/dev/null 2>&1; then
  python3 -c 'import subprocess,time; t0=time.monotonic(); subprocess.check_call(["tar","-xf","/tmp/caracal-bench-tar/archive.tar","-C","/tmp/caracal-bench-tar/dst"]); print(f"TAR_EXTRACT_MS={(time.monotonic()-t0)*1000:.2f}")'
else
  tar -xf "$BASE/archive.tar" -C "$BASE/dst"
  echo "TAR_EXTRACT_MS=-1"
fi
rm -rf "$BASE"
"""
rc, out, err, dt = run_guest(TAR_SCRIPT, profile=True)
m = re.search(r"TAR_EXTRACT_MS=([0-9.-]+)", out)
tar_ms = float(m.group(1)) if m else -1.0
metrics["tar_extract_16mb_ms"] = tar_ms
metrics["tar_extract_mb_per_sec"] = round(16.0 / (tar_ms / 1000.0), 2) if tar_ms > 0 else -1.0
print(f"3. tar extract 16 MB: {tar_ms:.1f} ms ({metrics['tar_extract_mb_per_sec']} MB/s)")

# 4. 32 MB sha256sum compute baseline (non-trapped CPU throughput)
SHA_SCRIPT = r"""
set -eu
TMP="/tmp/caracal-bench-sha.bin"
dd if=/dev/zero of="$TMP" bs=1048576 count=32 2>/dev/null
if command -v python3 >/dev/null 2>&1; then
  python3 -c 'import subprocess,time; t0=time.monotonic(); subprocess.check_call(["sha256sum","/tmp/caracal-bench-sha.bin"],stdout=subprocess.DEVNULL); print(f"SHA256_MS={(time.monotonic()-t0)*1000:.2f}")'
else
  sha256sum "$TMP" >/dev/null
  echo "SHA256_MS=-1"
fi
rm -f "$TMP"
"""
rc, out, err, dt = run_guest(SHA_SCRIPT, profile=False)
m = re.search(r"SHA256_MS=([0-9.-]+)", out)
sha_ms = float(m.group(1)) if m else -1.0
metrics["sha256_32mb_ms"] = sha_ms
metrics["sha256_mb_per_sec"] = round(32.0 / (sha_ms / 1000.0), 2) if sha_ms > 0 else -1.0
print(f"4. sha256sum 32 MB: {sha_ms:.1f} ms ({metrics['sha256_mb_per_sec']} MB/s)")

# 5. CARACAL_TRACEBOX_PROFILE=1 hotspot summary for dpkg-query + ls
rc, out, err, dt = run_guest("dpkg-query -W >/dev/null && ls -la /usr/bin >/dev/null", profile=True)
combined_prof = "\n".join(line for line in (out + "\n" + err).splitlines() if line.startswith("CARACAL_TRACEBOX_PROFILE") or line.startswith("  "))
print(f"5. dpkg-query + ls profile ({dt*1000:.1f} ms):\n{combined_prof}")

hotspots = []
for line in combined_prof.splitlines():
    m = re.match(r"\s+(\S+)\s+nr=(\d+)\s+count=(\d+)\s+total_ms=([0-9.]+)\s+avg_us=([0-9.]+)", line)
    if m:
        hotspots.append({
            "syscall": m.group(1),
            "nr": int(m.group(2)),
            "count": int(m.group(3)),
            "total_ms": float(m.group(4)),
            "avg_us": float(m.group(5)),
        })

payload = {
    "timestamp": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    "serial": serial,
    "package": app_pkg,
    "metrics": metrics,
    "dpkg_query_hotspots": hotspots,
}
with open(out_json, "w", encoding="utf-8") as f:
    json.dump(payload, f, indent=2)
    f.write("\n")

md = [
    "# Pixel 8 Performance Benchmark Report",
    "",
    f"- Timestamp: `{payload['timestamp']}`",
    f"- Serial: `{serial}`",
    "",
    "## Metrics",
    "",
    "| Benchmark | Result |",
    "| --- | ---: |",
    f"| `execve` 50× `/bin/true` | {metrics['execve_50x_total_ms']} ms ({metrics['execve_avg_ms']} ms/spawn) |",
    f"| `stat`/`open`/`close` 5,000 ops | {metrics['stat_open_5000_ms']} ms ({metrics['stat_open_ops_per_sec']} ops/s) |",
    f"| `tar -xf` 16 MB (16 files) | {metrics['tar_extract_16mb_ms']} ms ({metrics['tar_extract_mb_per_sec']} MB/s) |",
    f"| `sha256sum` 32 MB baseline | {metrics['sha256_32mb_ms']} ms ({metrics['sha256_mb_per_sec']} MB/s) |",
    "",
    "## Top Syscall Hotspots (`dpkg-query -W && ls -la /usr/bin`)",
    "",
    "| Syscall | NR | Count | Total ms | Avg µs |",
    "| --- | ---: | ---: | ---: | ---: |",
]
for h in hotspots:
    md.append(f"| `{h['syscall']}` | {h['nr']} | {h['count']} | {h['total_ms']:.3f} | {h['avg_us']:.2f} |")
with open(out_md, "w", encoding="utf-8") as f:
    f.write("\n".join(md) + "\n")

print(f"\nSaved {out_json} and {out_md}")
PY
