#!/usr/bin/env bash
set -euo pipefail

# Verifies installation of every arm64-compatible app in catalog/catalog.json
# inside Caracal's live Debian 13 rootfs on a connected Pixel / Android device.
#
# Usage:
#   scripts/test-catalog-pixel.sh [options]
#
# Options:
#   --serial <adb-serial>   ADB device serial (or ANDROID_SERIAL env var)
#   --pkg <android-pkg>     Android package name (default: dev.caracal.app.play)
#   --only <id1,id2,...>    Test only the listed catalog app IDs
#   --from <id>             Start from the given catalog app ID
#   --resume                Skip apps already recorded as PASS in the report
#   --report <path>         JSON report path (default: build/catalog-pixel-report.json)
#   --no-clean-cache        Skip apt-get clean between apps
#   --adb-proxy             Relay HTTP/HTTPS traffic via host proxy over adb reverse
#   --skip-update           Skip initial apt-get update
#   -h, --help              Show this help

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
CATALOG_FILE="${ROOT}/catalog/catalog.json"
SERIAL="${ANDROID_SERIAL:-}"
APP_PKG="dev.caracal.app.play"
ONLY_IDS=""
FROM_ID=""
RESUME=0
CLEAN_CACHE=1
ADB_PROXY=0
SKIP_UPDATE=0
REPORT_JSON="${ROOT}/build/catalog-pixel-report.json"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --serial) SERIAL="$2"; shift 2 ;;
    --pkg) APP_PKG="$2"; shift 2 ;;
    --only) ONLY_IDS="$2"; shift 2 ;;
    --from) FROM_ID="$2"; shift 2 ;;
    --resume) RESUME=1; shift ;;
    --report) REPORT_JSON="$2"; shift 2 ;;
    --no-clean-cache) CLEAN_CACHE=0; shift ;;
    --adb-proxy) ADB_PROXY=1; shift ;;
    --skip-update) SKIP_UPDATE=1; shift ;;
    -h|--help) sed -n '3,20p' "$0"; exit 0 ;;
    *) echo "error: unknown option: $1" >&2; exit 2 ;;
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

mkdir -p "$(dirname "${REPORT_JSON}")"
REPORT_MD="${REPORT_JSON%.json}.md"
LOG_DIR="${ROOT}/build/catalog-pixel-logs"
mkdir -p "${LOG_DIR}"

APK_PATH="$(adb -s "${SERIAL}" shell pm path "${APP_PKG}" | tr -d '\r' | sed 's/^package://' | head -n 1)"
if [[ -z "${APK_PATH}" ]]; then
  echo "error: package ${APP_PKG} not installed on ${SERIAL}" >&2
  exit 1
fi
NATIVE_LIB_DIR="$(dirname "${APK_PATH}")/lib/arm64"

echo "=== Caracal Pixel Catalog Install Suite ==="
echo "Serial: ${SERIAL}"
echo "App:    ${APP_PKG}"
echo "Native: ${NATIVE_LIB_DIR}"
echo "Report: ${REPORT_JSON}"

python3 - <<'PY' "${CATALOG_FILE}" "${SERIAL}" "${APP_PKG}" "${NATIVE_LIB_DIR}" "${REPORT_JSON}" "${REPORT_MD}" "${LOG_DIR}" "${ONLY_IDS}" "${FROM_ID}" "${RESUME}" "${CLEAN_CACHE}" "${ADB_PROXY}" "${SKIP_UPDATE}"
import http.client
import http.server
import json
import os
import select
import shlex
import socket
import subprocess
import sys
import threading
import time
import urllib.parse
import urllib.request
from datetime import datetime, timezone

(
    catalog_file,
    serial,
    app_pkg,
    native_lib_dir,
    report_json,
    report_md,
    log_dir,
    only_ids_raw,
    from_id,
    resume_raw,
    clean_cache_raw,
    adb_proxy_raw,
    skip_update_raw,
) = sys.argv[1:14]

resume = resume_raw == "1"
clean_cache = clean_cache_raw == "1"
adb_proxy = adb_proxy_raw == "1"
skip_update = skip_update_raw == "1"
PROXY_PORT = 18080
QQ_DL_HOST = "qqdl.gtimg.cn"
QQ_SIGN_ENDPOINT = "https://im.qq.com/http2rpc/gotrpc/noauth/trpc.qqntv2.urlsign.UrlSign/GetSign"
QQ_OIDB_HEADER = '{"uint32_command":"0x9b8e","uint32_service_type":1}'

def _walk_json_path(obj, path):
    cur = obj
    for seg in path.split("."):
        if not seg or not isinstance(cur, dict):
            return None
        cur = cur.get(seg)
    return cur if isinstance(cur, str) else None

def _sign_qq_url(raw_url):
    body = json.dumps({"url": raw_url}).encode("utf-8")
    req = urllib.request.Request(
        QQ_SIGN_ENDPOINT,
        data=body,
        headers={"Content-Type": "application/json", "x-oidb": QQ_OIDB_HEADER},
        method="POST",
    )
    with urllib.request.urlopen(req, timeout=20) as resp:
        data = json.loads(resp.read().decode("utf-8"))
    signed = _walk_json_path(data, "data.url")
    if not signed:
        raise RuntimeError(f"QQ UrlSign response missing data.url: {data}")
    return signed

def resolve_deb_url(deb_url):
    current = deb_url
    for _ in range(3):
        base, frag = urllib.parse.urldefrag(current)
        parsed = urllib.parse.urlsplit(base)
        if parsed.hostname and parsed.hostname.lower() == QQ_DL_HOST and "sign=" not in parsed.query:
            return _sign_qq_url(base)
        req = urllib.request.Request(base, method="GET")
        with urllib.request.urlopen(req, timeout=20) as resp:
            ctype = (resp.headers.get("Content-Type") or "").lower()
            head = resp.read(8)
            is_json = bool(frag) or "application/json" in ctype or "text/json" in ctype or head.lstrip().startswith(b"{")
            if not is_json:
                if not head.startswith(b"!<arch>\n"):
                    raise RuntimeError(f"debUrl did not return a Debian archive: {base}")
                return base
            raw = head + resp.read(2 * 1024 * 1024)
        obj = json.loads(raw.decode("utf-8"))
        if frag:
            nxt = _walk_json_path(obj, frag)
        else:
            nxt = (
                _walk_json_path(obj, "data.download_link")
                or _walk_json_path(obj, "data.url")
                or _walk_json_path(obj, "download_link")
                or _walk_json_path(obj, "url")
            )
        if not nxt or not nxt.startswith(("https://", "http://")):
            raise RuntimeError(f"No valid download URL in JSON metadata from {base}")
        current = nxt
    raise RuntimeError(f"Exceeded JSON resolution depth for {deb_url}")

only_ids = {x.strip() for x in only_ids_raw.split(",") if x.strip()} if only_ids_raw else None

with open(catalog_file, "r", encoding="utf-8") as f:
    catalog = json.load(f)

apps = [a for a in catalog["apps"] if "arm64" in a.get("architectures", [])]
if only_ids is not None:
    apps = [a for a in apps if a["id"] in only_ids]
elif from_id:
    idx = next((i for i, a in enumerate(apps) if a["id"] == from_id), None)
    if idx is None:
        print(f"error: --from id '{from_id}' not found among arm64 catalog apps", file=sys.stderr)
        sys.exit(2)
    apps = apps[idx:]

results = {}
if resume and os.path.exists(report_json):
    try:
        with open(report_json, "r", encoding="utf-8") as f:
            prev = json.load(f)
            for item in prev.get("results", []):
                results[item["id"]] = item
    except (OSError, json.JSONDecodeError):
        pass

def save_report():
    items = list(results.values())
    passed = sum(1 for r in items if r["status"] == "PASS")
    failed = sum(1 for r in items if r["status"] == "FAIL")
    skipped = sum(1 for r in items if r["status"] == "SKIP")
    payload = {
        "updatedAt": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "serial": serial,
        "package": app_pkg,
        "totalTracked": len(items),
        "passed": passed,
        "failed": failed,
        "skipped": skipped,
        "results": items,
    }
    with open(report_json, "w", encoding="utf-8") as f:
        json.dump(payload, f, indent=2)
        f.write("\n")
    lines = [
        "# Pixel 8 Catalog Install Verification Report",
        "",
        f"- Updated: `{payload['updatedAt']}`",
        f"- Summary: **{passed} PASS**, **{failed} FAIL**, **{skipped} SKIP** ({len(items)} tracked)",
        "",
        "| App ID | Status | Seconds | Free MB | Note |",
        "| --- | --- | ---: | ---: | --- |",
    ]
    for r in items:
        note = r.get("error", "").replace("\n", " ").replace("|", "/")[:120]
        lines.append(
            f"| `{r['id']}` | **{r['status']}** | {r.get('seconds', 0):.1f} | {r.get('freeMb', -1)} | {note} |"
        )
    with open(report_md, "w", encoding="utf-8") as f:
        f.write("\n".join(lines) + "\n")

def adb_shell(cmd, timeout=1800):
    proc = subprocess.run(
        ["adb", "-s", serial, "shell", cmd],
        capture_output=True,
        text=True,
        timeout=timeout,
    )
    return proc.returncode, (proc.stdout or "") + (proc.stderr or "")

def free_data_mb():
    rc, out = adb_shell("df -k /data | tail -n 1", timeout=20)
    if rc == 0:
        parts = out.split()
        if len(parts) >= 4:
            try:
                return int(parts[3]) // 1024
            except ValueError:
                pass
    return -1

def refresh_app_network_window():
    adb_shell(f"cmd deviceidle tempwhitelist -d 300000 {app_pkg}", timeout=15)

stop_keepalive = threading.Event()
def keepalive_loop():
    while not stop_keepalive.wait(15):
        try:
            refresh_app_network_window()
        except Exception:
            pass

def run_guest(guest_cmd, timeout=1800):
    inner_cmd = (
        f'FILES="$(pwd)/files"; '
        f'mkdir -p "$FILES/run"; '
        f'[ -s "$FILES/run/proc-version" ] || '
        f'  (printf "Linux version %s-caracal (caracal@android) #1 SMP PREEMPT\\n" "$(uname -r)" > "$FILES/run/proc-version" && chmod 644 "$FILES/run/proc-version"); '
        f'[ -s "$FILES/run/resolv.conf" ] || '
        f'  cp "$FILES/rootfs/etc/resolv.conf" "$FILES/run/resolv.conf" 2>/dev/null || '
        f'  printf "nameserver 8.8.8.8\\n" > "$FILES/run/resolv.conf"; '
        f'exec env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:/usr/local/games:/usr/games '
        f'HOME=/root TERM=xterm-256color LANG=C.UTF-8 DEBIAN_FRONTEND=noninteractive '
        f'APT_LISTCHANGES_FRONTEND=none '
        f'sh -c \'exec "$@"\' _ '
        f'{shlex.quote(native_lib_dir + "/libcaracal_tracebox.so")} '
        f'-r "$FILES/rootfs" -l {shlex.quote(native_lib_dir + "/libcaracal_loader.so")} '
        f'-0 --landlock-profile admin --anon-exec '
        f'-b "$FILES/run/resolv.conf:/etc/resolv.conf" '
        f'-b "$FILES/run/proc-version:/proc/version" '
        f'-- /bin/sh -c {shlex.quote(guest_cmd)}'
    )
    return adb_shell(f"run-as {app_pkg} sh -c {shlex.quote(inner_cmd)}", timeout=timeout)

refresh_app_network_window()
keepalive_thread = threading.Thread(target=keepalive_loop, daemon=True)
keepalive_thread.start()

HOP_BY_HOP = {
    "connection", "keep-alive", "proxy-authenticate", "proxy-authorization",
    "te", "trailers", "transfer-encoding", "upgrade", "proxy-connection",
}

class RelayHandler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        return

    def do_CONNECT(self):
        host, _, port_s = self.path.partition(":")
        port = int(port_s or 443)
        try:
            upstream = socket.create_connection((host, port), timeout=30)
        except OSError as exc:
            self.send_error(502, str(exc))
            return
        self.send_response(200, "Connection Established")
        self.end_headers()
        conns = [self.connection, upstream]
        try:
            while True:
                rlist, _, _ = select.select(conns, [], [], 60)
                if not rlist:
                    break
                for sock in rlist:
                    data = sock.recv(65536)
                    if not data:
                        return
                    target = upstream if sock is self.connection else self.connection
                    target.sendall(data)
        except OSError:
            pass
        finally:
            upstream.close()

    def _forward(self):
        parsed = urllib.parse.urlsplit(self.path)
        host = parsed.hostname
        if not host:
            self.send_error(400, "Missing target host")
            return
        port = parsed.port or (443 if parsed.scheme == "https" else 80)
        target_path = urllib.parse.urlunsplit(("", "", parsed.path or "/", parsed.query, ""))
        headers = {k: v for k, v in self.headers.items() if k.lower() not in HOP_BY_HOP}
        conn_cls = http.client.HTTPSConnection if parsed.scheme == "https" else http.client.HTTPConnection
        conn = None
        try:
            conn = conn_cls(host, port, timeout=60)
            conn.request(self.command, target_path, headers=headers)
            resp = conn.getresponse()
            self.send_response(resp.status, resp.reason)
            sent_cl = False
            for k, v in resp.getheaders():
                kl = k.lower()
                if kl in HOP_BY_HOP:
                    continue
                if kl == "content-length":
                    sent_cl = True
                self.send_header(k, v)
            if not sent_cl and self.command != "HEAD":
                self.send_header("Connection", "close")
                self.close_connection = True
            self.end_headers()
            if self.command != "HEAD":
                while True:
                    chunk = resp.read(65536)
                    if not chunk:
                        break
                    self.wfile.write(chunk)
                self.wfile.flush()
        except Exception as exc:
            try:
                self.send_error(502, str(exc))
            except Exception:
                pass
        finally:
            if conn is not None:
                conn.close()

    def do_GET(self):
        self._forward()

    def do_HEAD(self):
        self._forward()

def adb_wait_device(max_wait=30):
    deadline = time.monotonic() + max_wait
    while time.monotonic() < deadline:
        try:
            proc = subprocess.run(
                ["adb", "-s", serial, "get-state"],
                capture_output=True,
                text=True,
                timeout=5,
            )
            if proc.returncode == 0 and proc.stdout.strip() == "device":
                return True
        except subprocess.TimeoutExpired:
            pass
        time.sleep(2)
    return False

def ensure_adb_proxy():
    if not adb_proxy:
        return True
    try:
        rev = subprocess.run(
            ["adb", "-s", serial, "reverse", f"tcp:{PROXY_PORT}", f"tcp:{PROXY_PORT}"],
            capture_output=True,
            text=True,
            timeout=15,
        )
        return rev.returncode == 0
    except subprocess.TimeoutExpired:
        return False

proxy_server = None
proxy_thread = None
apt_proxy_args = ""
curl_proxy_args = ""
if adb_proxy:
    proxy_server = http.server.ThreadingHTTPServer(("127.0.0.1", PROXY_PORT), RelayHandler)
    proxy_thread = threading.Thread(target=proxy_server.serve_forever, daemon=True)
    proxy_thread.start()
    rrc, rout = adb_shell(f"true", timeout=10)
    if not ensure_adb_proxy():
        print(f"error: adb reverse failed for tcp:{PROXY_PORT}", file=sys.stderr)
        proxy_server.shutdown()
        proxy_server.server_close()
        stop_keepalive.set()
        sys.exit(1)
    proxy_url = f"http://127.0.0.1:{PROXY_PORT}"
    apt_proxy_args = f"-o Acquire::http::Proxy={proxy_url} -o Acquire::https::Proxy={proxy_url} "
    curl_proxy_args = f"-x {proxy_url} "
    print(f"ADB reverse proxy active on 127.0.0.1:{PROXY_PORT}")

try:
    # Recover from any interrupted dpkg state left by an earlier aborted run.
    rc_rec, _ = run_guest("dpkg --audit >/dev/null 2>&1 || dpkg --configure -a", timeout=180)
    if rc_rec != 0:
        print("warn: dpkg pre-flight recovery exited non-zero; continuing", file=sys.stderr)

    if not skip_update:
        print("Updating APT package lists inside rootfs...")
        rc, out = run_guest(f"apt-get update {apt_proxy_args}-o Acquire::Retries=3", timeout=300)
        if rc != 0:
            print(f"error: apt-get update failed (rc={rc}):\n{out[-1500:]}", file=sys.stderr)
            sys.exit(1)

    KEEP_IDS = {"kde-plasma-desktop", "konsole", "dolphin", "kate", "foot", "libreoffice", "box64"}
    TRANSIENT_MARKERS = (
        "Failed to fetch",
        "Temporary failure resolving",
        "Connection timed out",
        "Software caused connection abort",
        "Could not connect",
        "Unable to connect to 127.0.0.1:18080",
        "adb: device offline",
    )

    total = len(apps)
    any_fail = False
    for i, app in enumerate(apps, 1):
        app_id = app["id"]
        if resume and results.get(app_id, {}).get("status") == "PASS":
            print(f"[{i}/{total}] SKIP {app_id} (already PASS)")
            continue

        ovr = app.get("archOverrides", {}).get("arm64", {})
        pkgs = ovr.get("packages") or app["packages"]
        exec_cmd = ovr.get("exec") or app["exec"]
        deb_url = ovr.get("debUrl")

        tokens = shlex.split(exec_cmd)
        if len(tokens) >= 3 and tokens[0] == "foot" and tokens[1] == "-e":
            bin_name = tokens[2]
        else:
            bin_name = tokens[0]

        pkgs_quoted = " ".join(shlex.quote(p) for p in pkgs)
        dpkg_checks = " && ".join(
            f"dpkg-query -W -f='${{Status}}' {shlex.quote(p)} 2>/dev/null | grep -qx 'install ok installed'"
            for p in pkgs
        )

        if deb_url:
            try:
                resolved_deb_url = resolve_deb_url(deb_url)
            except Exception as exc:
                print(f"  -> failed to resolve debUrl for {app_id}: {exc}", flush=True)
                resolved_deb_url = deb_url
            deb_tmp = f"/tmp/caracal-{app_id}.deb"
            install_step = (
                f"set -e; "
                f"if ! ({dpkg_checks}); then "
                f"  apt-get install -y --no-install-recommends {apt_proxy_args}curl ca-certificates >/dev/null 2>&1 || true; "
                f"  if ! curl -fsSL -L --retry 3 {curl_proxy_args}-o {shlex.quote(deb_tmp)} {shlex.quote(resolved_deb_url)}; then "
                f"    rm -f {shlex.quote(deb_tmp)}; exit 1; "
                f"  fi; "
                f"  dpkg -i {shlex.quote(deb_tmp)} || apt-get install -f -y --no-install-recommends {apt_proxy_args} || (rm -f {shlex.quote(deb_tmp)}; exit 1); "
                f"  rm -f {shlex.quote(deb_tmp)}; "
                f"fi"
            )
            APP_EXTRA_OPT = {
                "bytedance-lark-stable": [
                    "libgtk-3-0t64", "libatk-bridge2.0-0t64", "libcups2t64", "libgbm1",
                    "libasound2t64", "libxkbcommon0", "libxcomposite1", "libxdamage1",
                    "libxrandr2", "libdbus-1-3", "libudev1", "libgnutls30t64",
                    "libpixman-1-0", "fonts-noto-cjk",
                ],
                "wechat": [
                    "libwayland-client0", "libwayland-cursor0", "libwayland-egl1",
                    "libegl1", "libgl1", "libdbus-1-3", "libfontconfig1",
                    "libglib2.0-0t64", "libatomic1", "libudev1", "libxkbcommon0",
                ],
                "linuxqq": [
                    "libasound2t64", "libgbm1", "libcups2t64", "libxkbcommon0",
                    "libxcomposite1", "libxdamage1", "libxrandr2", "fonts-noto-cjk",
                ],
            }
            extras = [op for ep, elist in APP_EXTRA_OPT.items() if ep in pkgs for op in elist if op not in pkgs]
            if extras:
                opt_q = " ".join(shlex.quote(p) for p in extras)
                install_step += (
                    f"; for op in {opt_q}; do "
                    f"  if ! dpkg-query -W -f='${{Status}}' \"$op\" 2>/dev/null | grep -qx 'install ok installed'; then "
                    f"    if apt-cache show \"$op\" >/dev/null 2>&1; then "
                    f"      apt-get install -y --no-install-recommends {apt_proxy_args}\"$op\" || true; "
                    f"    fi; "
                    f"  fi; "
                    f"done"
                )
        else:
            install_step = (
                f"set -e; "
                f"if ! ({dpkg_checks}); then "
                f"  apt-get install -y --no-install-recommends {apt_proxy_args}-o Acquire::Retries=3 -o Acquire::http::Timeout=30 {pkgs_quoted}; "
                f"fi"
            )

        bin_check = (
            f"command -v {shlex.quote(bin_name)} >/dev/null 2>&1 || "
            f"[ -x /usr/local/bin/{shlex.quote(bin_name)} ] || "
            f"[ -x /usr/bin/{shlex.quote(bin_name)} ] || "
            f"[ -x /usr/games/{shlex.quote(bin_name)} ]"
        )
        if app_id == "kde-plasma-desktop":
            bin_check = "command -v startplasma-wayland >/dev/null 2>&1 || command -v plasmashell >/dev/null 2>&1 || command -v kwin_wayland >/dev/null 2>&1"

        cleanup_step = "apt-get clean" if clean_cache else "true"
        full_cmd = (
            f"{install_step}; "
            f"echo '=== VERIFY_DPKG ==='; ({dpkg_checks}); "
            f"echo '=== VERIFY_BIN ==='; ({bin_check}); "
            f"{cleanup_step}; "
            f"echo '=== CARACAL_APP_PASS ==='"
        )

        t0 = time.monotonic()
        print(f"[{i}/{total}] INSTALL {app_id} ({', '.join(pkgs)}) ...", flush=True)
        for attempt in range(2):
            if adb_proxy:
                adb_wait_device(30)
                ensure_adb_proxy()
            try:
                rc, out = run_guest(full_cmd, timeout=1800)
            except subprocess.TimeoutExpired:
                rc, out = 124, "TIMEOUT after 1800s"
            passed = rc == 0 and "=== CARACAL_APP_PASS ===" in out
            is_transient = rc == 255 or any(m in out for m in TRANSIENT_MARKERS)
            if passed or attempt == 1 or not is_transient:
                break
            print(f"  -> transient network/ADB error (rc={rc}); waiting & retrying {app_id} once...", flush=True)
            adb_wait_device(30)
            ensure_adb_proxy()
            refresh_app_network_window()
        dt = time.monotonic() - t0
        free_mb = free_data_mb()

        log_path = os.path.join(log_dir, f"{app_id}.log")
        with open(log_path, "w", encoding="utf-8") as lf:
            lf.write(out)

        if passed:
            status = "PASS"
            err_line = ""
            print(f"  -> PASS in {dt:.1f}s (free {free_mb} MB)", flush=True)
        else:
            status = "FAIL"
            any_fail = True
            tail = [l.strip() for l in out.splitlines() if l.strip()][-6:]
            err_line = f"rc={rc}: " + " | ".join(tail)
            print(f"  -> FAIL in {dt:.1f}s: {err_line[:180]}", flush=True)

        results[app_id] = {
            "id": app_id,
            "packages": pkgs,
            "status": status,
            "exitCode": rc,
            "seconds": round(dt, 2),
            "freeMb": free_mb,
            "error": err_line,
            "log": log_path,
        }
        save_report()

        if passed and app_id not in KEEP_IDS and 0 <= free_mb < 3072:
            print(f"  -> free space {free_mb} MB < 3072 MB; pruning {app_id} after PASS", flush=True)
            run_guest(f"apt-get purge -y {pkgs_quoted} && apt-get autoremove --purge -y && apt-get clean", timeout=300)

    save_report()
    print(f"\nReport written to {report_json} and {report_md}")
    sys.exit(1 if any_fail else 0)
finally:
    stop_keepalive.set()
    if adb_proxy:
        subprocess.run(
            ["adb", "-s", serial, "reverse", "--remove", f"tcp:{PROXY_PORT}"],
            capture_output=True,
            timeout=10,
        )
    if proxy_server is not None:
        proxy_server.shutdown()
        proxy_server.server_close()
PY
