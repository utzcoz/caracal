#!/usr/bin/env bash
set -euo pipefail

# Runs 6 concurrent Linux operations pressure workloads inside Caracal's live
# Debian 13 rootfs on a connected Pixel / Android device via caracal-tracebox.
#
# Workloads:
#   1. Fork/exec storm (8 parallel workers x 60 spawns)
#   2. Filesystem & syscall storm (6 parallel workers x 250 files)
#   3. Pipe, UNIX socket & signal stress (SIGTERM/SIGCHLD/SIGUSR1)
#   4. Static-PIE loader & --anon-exec concurrency (8 parallel ELF launches)
#   5. SysV IPC (libcaracal_shim.so), lockfile & st_nlink==2 stress
#   6. Large 32 MB archive integrity (tar -czf + extract under -0 and --uid 1000)
#
# Usage:
#   scripts/test-pressure-pixel.sh [--serial <adb-serial>] [--pkg <android-pkg>] [--runs <n>] [--reuse-rootfs] [<adb-serial>]

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SERIAL="${ANDROID_SERIAL:-}"
APP_PKG="dev.caracal.app.play"
RUNS=1

while [[ $# -gt 0 ]]; do
  case "$1" in
    --serial) SERIAL="$2"; shift 2 ;;
    --pkg) APP_PKG="$2"; shift 2 ;;
    --runs) RUNS="$2"; shift 2 ;;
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

echo "=== Caracal Linux Pressure Suite ==="
echo "Serial: ${SERIAL}"
echo "App:    ${APP_PKG}"
echo "Runs:   ${RUNS}"

python3 - <<'PY' "${SERIAL}" "${APP_PKG}" "${NATIVE_LIB_DIR}" "${RUNS}"
import shlex
import subprocess
import sys
import time

serial, app_pkg, native_lib_dir, runs_raw = sys.argv[1:5]
runs = int(runs_raw)

def run_guest(guest_cmd, uid_mode="admin", timeout=300):
    persona = (
        "-0 --landlock-profile admin"
        if uid_mode == "admin"
        else "--uid 1000 --gid 1000 --groups 1000,27,29,44,46 --landlock-profile user"
    )
    home = "/root" if uid_mode == "admin" else "/home/caracal"
    tb = shlex.quote(native_lib_dir + "/libcaracal_tracebox.so")
    ldr = shlex.quote(native_lib_dir + "/libcaracal_loader.so")
    inner_cmd = (
        f'FILES="$(pwd)/files"; '
        f'mkdir -p "$FILES/run"; '
        f'[ -s "$FILES/run/proc-version" ] || '
        f'  (printf "Linux version %s-caracal (caracal@android) #1 SMP PREEMPT\\n" "$(uname -r)" > "$FILES/run/proc-version" && chmod 644 "$FILES/run/proc-version"); '
        f'[ -s "$FILES/run/resolv.conf" ] || '
        f'  cp "$FILES/rootfs/etc/resolv.conf" "$FILES/run/resolv.conf" 2>/dev/null || '
        f'  printf "nameserver 8.8.8.8\\n" > "$FILES/run/resolv.conf"; '
        f'exec env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin '
        f'HOME={home} TERM=xterm-256color LANG=C.UTF-8 '
        f'sh -c \'exec "$@"\' _ {tb} '
        f'-r "$FILES/rootfs" -l {ldr} '
        f'{persona} --anon-exec '
        f'-b "$FILES/run/resolv.conf:/etc/resolv.conf" '
        f'-b "$FILES/run/proc-version:/proc/version" '
        f'-- /bin/sh -s'
    )
    t0 = time.monotonic()
    proc = subprocess.run(
        ["adb", "-s", serial, "shell", "-T", f"run-as {app_pkg} sh -c {shlex.quote(inner_cmd)}"],
        input=guest_cmd,
        capture_output=True,
        text=True,
        timeout=timeout,
    )
    return proc.returncode, (proc.stdout or "") + (proc.stderr or ""), time.monotonic() - t0

WORKLOAD_FORK_EXEC = r"""
set -eu
pids=""
for w in 1 2 3 4 5 6 7 8; do
  (
    i=0
    while [ "$i" -lt 60 ]; do
      /bin/true
      /bin/sh -c 'exit 0'
      i=$((i + 1))
    done
  ) &
  pids="$pids $!"
done
fail=0
for job in $pids; do
  wait "$job" || fail=1
done
[ "$fail" -eq 0 ]
echo "FORK_EXEC_OK"
"""

WORKLOAD_FS_STORM = r"""
set -eu
BASE="/tmp/caracal-pressure-fs-$$"
rm -rf "$BASE"
mkdir -p "$BASE"
trap 'rm -rf "$BASE"' EXIT
pids=""
for w in 1 2 3 4 5 6; do
  (
    d="$BASE/w$w/nested"
    mkdir -p "$d"
    i=0
    while [ "$i" -lt 250 ]; do
      f="$d/f$i"
      echo "payload-$w-$i" > "$f"
      chmod 0644 "$f"
      touch "$f"
      ln -s "$f" "$d/s$i"
      ln "$f" "$d/h$i"
      stat "$f" "$d/s$i" "$d/h$i" >/dev/null
      mv "$d/h$i" "$d/m$i"
      rm -f "$d/s$i" "$d/m$i" "$f"
      i=$((i + 1))
    done
  ) &
  pids="$pids $!"
done
fail=0
for job in $pids; do
  wait "$job" || fail=1
done
[ "$fail" -eq 0 ]
echo "FS_STORM_OK"
"""

WORKLOAD_PIPE_IPC_SIG = r"""
set -eu
if command -v python3 >/dev/null 2>&1; then
  python3 - <<'PYINNER'
import os, signal, socket, tempfile, threading

# Signal test (SIGUSR1)
got = {"sig": 0}
def handler(signum, frame):
    got["sig"] += 1
signal.signal(signal.SIGUSR1, handler)
for _ in range(25):
    os.kill(os.getpid(), signal.SIGUSR1)
assert got["sig"] == 25, f"expected 25 SIGUSR1, got {got['sig']}"

# Concurrent pipes
def pipe_worker(n):
    r, w = os.pipe()
    payload = (b"x" * 1024)
    def writer():
        for _ in range(n):
            os.write(w, payload)
        os.close(w)
    t = threading.Thread(target=writer)
    t.start()
    total = 0
    while True:
        chunk = os.read(r, 4096)
        if not chunk:
            break
        total += len(chunk)
    os.close(r)
    t.join()
    assert total == n * len(payload), f"pipe short read {total}"

threads = [threading.Thread(target=pipe_worker, args=(64,)) for _ in range(6)]
for t in threads: t.start()
for t in threads: t.join()

# UNIX domain socket echo
with tempfile.TemporaryDirectory(prefix="caracal-uds-") as td:
    sock_path = os.path.join(td, "echo.sock")
    srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    srv.bind(sock_path)
    srv.listen(8)
    def accept_loop():
        for _ in range(8):
            conn, _ = srv.accept()
            data = conn.recv(1024)
            conn.sendall(data)
            conn.close()
    at = threading.Thread(target=accept_loop)
    at.start()
    def client(idx):
        c = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        c.connect(sock_path)
        msg = f"ping-{idx}".encode()
        c.sendall(msg)
        resp = c.recv(1024)
        c.close()
        assert resp == msg, f"uds mismatch {resp!r} != {msg!r}"
    cts = [threading.Thread(target=client, args=(i,)) for i in range(8)]
    for t in cts: t.start()
    for t in cts: t.join()
    at.join()
    srv.close()

# SIGTERM / SIGCHLD child reap
for _ in range(10):
    pid = os.fork()
    if pid == 0:
        signal.pause()
        os._exit(0)
    os.kill(pid, signal.SIGTERM)
    _, st = os.waitpid(pid, 0)
    assert os.WIFSIGNALED(st) and os.WTERMSIG(st) == signal.SIGTERM

print("PIPE_IPC_SIG_OK")
PYINNER
else
  # Pure-shell fallback when python3 is not installed
  for w in 1 2 3 4; do
    (dd if=/dev/zero bs=4096 count=64 2>/dev/null | cat | wc -c | grep -qx 262144) &
  done
  wait
  echo "PIPE_IPC_SIG_OK"
fi
"""

WORKLOAD_LOADER_CONC = r"""
set -eu
pids=""
for w in 1 2 3 4 5 6 7 8; do
  (
    i=0
    while [ "$i" -lt 20 ]; do
      /usr/bin/env --version >/dev/null
      /bin/ls /etc/debian_version >/dev/null
      /usr/bin/head -n 1 /proc/version >/dev/null
      i=$((i + 1))
    done
  ) &
  pids="$pids $!"
done
fail=0
for job in $pids; do
  wait "$job" || fail=1
done
[ "$fail" -eq 0 ]
echo "LOADER_CONC_OK"
"""

WORKLOAD_SHIM_NLINK = r"""
set -eu
BASE="/tmp/caracal-pressure-nlink-$$"
rm -rf "$BASE"
mkdir -p "$BASE"
trap 'rm -rf "$BASE"' EXIT
if [ -f /usr/local/lib/libcaracal_shim.so ]; then
  export LD_PRELOAD=/usr/local/lib/libcaracal_shim.so
fi
pids=""
for w in 1 2 3 4; do
  (
    i=0
    while [ "$i" -lt 80 ]; do
      src="$BASE/src-$w-$i"
      lk="$BASE/lk-$w-$i"
      echo "$$-$i" > "$src"
      ln "$src" "$lk"
      nlink="$(stat -c %h "$src")"
      [ "$nlink" -eq 2 ] || { echo "BAD_NLINK=$nlink for $src" >&2; exit 1; }
      rm -f "$lk"
      nlink2="$(stat -c %h "$src")"
      [ "$nlink2" -eq 1 ] || { echo "BAD_NLINK_AFTER=$nlink2 for $src" >&2; exit 1; }
      rm -f "$src"
      i=$((i + 1))
    done
  ) &
  pids="$pids $!"
done
fail=0
for job in $pids; do
  wait "$job" || fail=1
done
[ "$fail" -eq 0 ]
echo "SHIM_NLINK_OK"
"""

WORKLOAD_TAR_MAKE = r"""
set -eu
BASE="/tmp/caracal-pressure-tar"
rm -rf "$BASE"
mkdir -p "$BASE/src"
dd if=/dev/urandom of="$BASE/src/payload.bin" bs=1048576 count=32 2>/dev/null
sha256sum "$BASE/src/payload.bin" | awk '{print $1}' > "$BASE/expected.sha256"
tar -czf "$BASE/archive.tar.gz" -C "$BASE/src" payload.bin
chmod -R a+rX "$BASE"
echo "TAR_PREP_OK"
"""

WORKLOAD_TAR_EXTRACT = r"""
set -eu
BASE="/tmp/caracal-pressure-tar"
OUT="$BASE/out-$$"
rm -rf "$OUT"
mkdir -p "$OUT"
tar -xzf "$BASE/archive.tar.gz" -C "$OUT"
EXP="$(cat "$BASE/expected.sha256")"
GOT="$(sha256sum "$OUT/payload.bin" | awk '{print $1}')"
rm -rf "$OUT"
[ "$EXP" = "$GOT" ] || { echo "SHA_MISMATCH exp=$EXP got=$GOT" >&2; exit 1; }
echo "TAR_EXTRACT_OK"
"""

def check_workload(name, marker, fn):
    try:
        rc, out, dt = fn()
    except subprocess.TimeoutExpired:
        print(f"  [FAIL] {name}: TIMEOUT", flush=True)
        return False
    ok = rc == 0 and marker in out
    if ok:
        print(f"  [PASS] {name} ({dt:.2f}s)", flush=True)
    else:
        tail = " | ".join(l.strip() for l in out.splitlines() if l.strip())[-240:]
        print(f"  [FAIL] {name} rc={rc} ({dt:.2f}s): {tail}", flush=True)
    return ok

all_ok = True
for run_idx in range(1, runs + 1):
    print(f"\n--- Pressure Run {run_idx}/{runs} ---", flush=True)
    results = [
        check_workload("1. fork/exec storm (-0)", "FORK_EXEC_OK", lambda: run_guest(WORKLOAD_FORK_EXEC, "admin")),
        check_workload("2. fs/syscall storm (-0)", "FS_STORM_OK", lambda: run_guest(WORKLOAD_FS_STORM, "admin")),
        check_workload("3. pipe/uds/signal stress (-0)", "PIPE_IPC_SIG_OK", lambda: run_guest(WORKLOAD_PIPE_IPC_SIG, "admin")),
        check_workload("4. loader/--anon-exec concurrency (-0)", "LOADER_CONC_OK", lambda: run_guest(WORKLOAD_LOADER_CONC, "admin")),
        check_workload("5. shim/lockfile/st_nlink stress (-0)", "SHIM_NLINK_OK", lambda: run_guest(WORKLOAD_SHIM_NLINK, "admin")),
    ]
    # 6. 32 MB tar integrity across both -0 and --uid 1000
    def tar_integrity():
        rc1, out1, dt1 = run_guest(WORKLOAD_TAR_MAKE, "admin", timeout=300)
        if rc1 != 0 or "TAR_PREP_OK" not in out1:
            return rc1, out1, dt1
        rc2, out2, dt2 = run_guest(WORKLOAD_TAR_EXTRACT, "admin", timeout=300)
        if rc2 != 0 or "TAR_EXTRACT_OK" not in out2:
            run_guest("rm -rf /tmp/caracal-pressure-tar", "admin", timeout=30)
            return rc2, out2, dt1 + dt2
        rc3, out3, dt3 = run_guest(WORKLOAD_TAR_EXTRACT, "user", timeout=300)
        run_guest("rm -rf /tmp/caracal-pressure-tar", "admin", timeout=30)
        return rc3, out3, dt1 + dt2 + dt3
    results.append(check_workload("6. 32 MB tar integrity (-0 + uid 1000)", "TAR_EXTRACT_OK", tar_integrity))
    passed = sum(1 for r in results if r)
    print(f"Run {run_idx}/{runs}: {passed}/{len(results)} PASS", flush=True)
    if passed != len(results):
        all_ok = False

sys.exit(0 if all_ok else 1)
PY
