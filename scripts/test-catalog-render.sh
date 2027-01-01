#!/usr/bin/env bash
set -euo pipefail

# Verifies that every architecture-compatible app in catalog/catalog.json can be
# installed, launched inside Caracal, mapped as a Wayland/XWayland window, and
# visually rendered with non-trivial pixel content (app-only SurfaceView capture).
#
# Usage:
#   scripts/test-catalog-render.sh [options]
#
# Options:
#   --avd <name>            AVD to boot if no device/emulator is online (or for --shards)
#   --serial <adb-serial>   ADB device serial (or ANDROID_SERIAL env var)
#   --serials <s1,s2,...>   Comma-separated online ADB serials to shard across
#   --shards <N>            Number of parallel emulator shards (default: 1)
#   --shard-memory <MB>     RAM per auto-booted shard emulator (default: 4096)
#   --shard-cores <N>       CPU cores per auto-booted shard emulator (default: 4)
#   --pkg <android-pkg>     Android package name (default: dev.caracal.app)
#   --only <id1,id2,...>    Test only the listed catalog app IDs
#   --from <id>             Start from the given catalog app ID
#   --resume                Skip apps already recorded as PASS in the report
#   --skip-install          Skip apt-get update/install and launch pre-installed apps
#   --no-install-apk        Skip installing debug + androidTest APKs
#   --prune-below-mb <MB>   Prune non-core apps after testing when free /data drops below MB (default: 3500)
#   --timeout <sec>         Per-app launch+render timeout in seconds (default: 45)
#   --report <path>         JSON report path (default: build/catalog-render-report.json)
#   --screenshots <dir>     App-only screenshot dir (default: build/catalog-render-screenshots)
#   --adb-proxy             Relay HTTP/HTTPS traffic via host proxy over adb reverse
#   --wipe-data             Boot shard emulators with ephemeral clean /data (-wipe-data)
#   -h, --help              Show this help

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
CATALOG_FILE="${ROOT}/catalog/catalog.json"
AVD_NAME=""
SERIAL="${ANDROID_SERIAL:-}"
SERIALS_RAW=""
SHARDS=1
SHARD_MEMORY_MB=4096
SHARD_CORES=4
APP_PKG="dev.caracal.app"
ONLY_IDS=""
FROM_ID=""
RESUME=0
SKIP_INSTALL=0
NO_INSTALL_APK=0
PRUNE_BELOW_MB=3500
TIMEOUT_S=45
ADB_PROXY=0
WIPE_DATA=0
REPORT_JSON="${ROOT}/build/catalog-render-report.json"
SCREENSHOT_DIR="${ROOT}/build/catalog-render-screenshots"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --avd) AVD_NAME="$2"; shift 2 ;;
    --serial) SERIAL="$2"; shift 2 ;;
    --serials) SERIALS_RAW="$2"; shift 2 ;;
    --shards) SHARDS="$2"; shift 2 ;;
    --shard-memory) SHARD_MEMORY_MB="$2"; shift 2 ;;
    --shard-cores) SHARD_CORES="$2"; shift 2 ;;
    --pkg) APP_PKG="$2"; shift 2 ;;
    --only) ONLY_IDS="$2"; shift 2 ;;
    --from) FROM_ID="$2"; shift 2 ;;
    --resume) RESUME=1; shift ;;
    --skip-install) SKIP_INSTALL=1; shift ;;
    --no-install-apk) NO_INSTALL_APK=1; shift ;;
    --prune-below-mb) PRUNE_BELOW_MB="$2"; shift 2 ;;
    --timeout) TIMEOUT_S="$2"; shift 2 ;;
    --report) REPORT_JSON="$2"; shift 2 ;;
    --screenshots) SCREENSHOT_DIR="$2"; shift 2 ;;
    --adb-proxy) ADB_PROXY=1; shift ;;
    --wipe-data) WIPE_DATA=1; shift ;;
    -h|--help) sed -n '3,31p' "$0"; exit 0 ;;
    *) echo "error: unknown option: $1" >&2; exit 2 ;;
  esac
done

detect_online_serial() {
  adb devices | awk 'NR>1 && $2=="device" {print $1}'
}

resolve_emulator_bin() {
  if [[ "$(uname -s)" == "Darwin" ]]; then
    local default_sdk="${HOME}/Library/Android/sdk"
  else
    local default_sdk="${HOME}/Android/Sdk"
  fi
  local sdk_root="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-${default_sdk}}}"
  echo "${sdk_root}/emulator/emulator"
}

if ! [[ "${SHARDS}" =~ ^[0-9]+$ ]] || [[ "${SHARDS}" -lt 1 ]]; then
  echo "error: --shards must be a positive integer (got '${SHARDS}')" >&2
  exit 2
fi

SHARD_SERIALS=()
if [[ -n "${SERIALS_RAW}" ]]; then
  IFS=',' read -r -a raw_serials <<< "${SERIALS_RAW}"
  for s in "${raw_serials[@]}"; do
    s="${s//[[:space:]]/}"
    [[ -n "${s}" ]] && SHARD_SERIALS+=("${s}")
  done
  if [[ "${#SHARD_SERIALS[@]}" -eq 0 ]]; then
    echo "error: --serials did not contain any valid serials" >&2
    exit 2
  fi
  if [[ "${SHARDS}" -eq 1 && "${#SHARD_SERIALS[@]}" -gt 1 ]]; then
    SHARDS="${#SHARD_SERIALS[@]}"
  fi
fi

if [[ "${SHARDS}" -gt 1 || "${#SHARD_SERIALS[@]}" -gt 1 ]]; then
  BOOTED_SHARDS=()
  cleanup_shards() {
    for s in "${BOOTED_SHARDS[@]:-}"; do
      [[ -n "${s}" ]] || continue
      echo "Stopping shard emulator ${s}..."
      adb -s "${s}" emu kill >/dev/null 2>&1 || true
    done
    for s in "${BOOTED_SHARDS[@]:-}"; do
      [[ -n "${s}" ]] || continue
      for _ in $(seq 1 30); do
        if ! adb devices | grep -q "^${s}[[:space:]]"; then
          break
        fi
        sleep 1
      done
    done
  }
  trap cleanup_shards EXIT

  if [[ "${NO_INSTALL_APK}" -eq 0 ]]; then
    APP_APK="${ROOT}/android/app/build/outputs/apk/debug/app-universal-debug.apk"
    TEST_APK="${ROOT}/android/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk"
    if [[ ! -f "${APP_APK}" || ! -f "${TEST_APK}" ]]; then
      (
        cd "${ROOT}/android"
        gradle :app:assembleDebug :app:assembleDebugAndroidTest --no-daemon
      )
    fi
  fi

  mkdir -p "${ROOT}/build" "$(dirname "${REPORT_JSON}")" "${SCREENSHOT_DIR}"

  if [[ "${#SHARD_SERIALS[@]}" -eq 0 ]]; then
    if [[ -z "${AVD_NAME}" ]]; then
      echo "error: --shards ${SHARDS} requires --avd <name> or --serials <s1,s2,...>" >&2
      exit 2
    fi
    if [[ "${WIPE_DATA}" -eq 1 && "${SHARDS}" -gt 1 ]]; then
      echo "error: --wipe-data cannot be used with --shards > 1 (concurrent -read-only shards cannot take an exclusive write lock on userdata-qemu.img)" >&2
      exit 2
    fi
    EMU_BIN="$(resolve_emulator_bin)"
    if [[ ! -x "${EMU_BIN}" ]]; then
      echo "error: emulator binary not found at ${EMU_BIN}" >&2
      exit 1
    fi
    ONLINE_SET="$(detect_online_serial)"
    FREE_PORTS=()
    for ((port=5554; port<=5598; port+=2)); do
      if ! echo "${ONLINE_SET}" | grep -qx "emulator-${port}"; then
        FREE_PORTS+=("${port}")
        if [[ "${#FREE_PORTS[@]}" -eq "${SHARDS}" ]]; then
          break
        fi
      fi
    done
    if [[ "${#FREE_PORTS[@]}" -lt "${SHARDS}" ]]; then
      echo "error: only found ${#FREE_PORTS[@]} free emulator ports for ${SHARDS} shards" >&2
      exit 1
    fi
    for ((i=0; i<SHARDS; i++)); do
      port="${FREE_PORTS[$i]}"
      s="emulator-${port}"
      emu_log="${ROOT}/build/emulator-${AVD_NAME}-shard-${i}.log"
      echo "Booting shard ${i} (${AVD_NAME}) on ${s} (log=${emu_log})..."
      EMU_EXTRA_ARGS=()
      [[ "${WIPE_DATA}" -eq 1 ]] && EMU_EXTRA_ARGS+=(-wipe-data)
      nohup "${EMU_BIN}" -avd "${AVD_NAME}" -port "${port}" -read-only \
        -memory "${SHARD_MEMORY_MB}" -cores "${SHARD_CORES}" -gpu host \
        -no-snapshot-save -no-audio -no-boot-anim -no-window \
        "${EMU_EXTRA_ARGS[@]}" >"${emu_log}" 2>&1 &
      SHARD_SERIALS+=("${s}")
      BOOTED_SHARDS+=("${s}")
    done
    BOOT_PIDS=()
    for s in "${BOOTED_SHARDS[@]}"; do
      (
        deadline=$((SECONDS + 180))
        while [[ "${SECONDS}" -lt "${deadline}" ]]; do
          if [[ "$(adb -s "${s}" get-state 2>/dev/null || true)" == "device" ]] && \
             [[ "$(adb -s "${s}" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r\n' || true)" == "1" ]]; then
            adb -s "${s}" shell "wm dismiss-keyguard; input keyevent 82" >/dev/null 2>&1 || true
            exit 0
          fi
          sleep 2
        done
        echo "error: shard ${s} failed to boot within 180s" >&2
        exit 1
      ) &
      BOOT_PIDS+=("$!")
    done
    BOOT_FAILED=0
    for pid in "${BOOT_PIDS[@]}"; do
      if ! wait "${pid}"; then
        BOOT_FAILED=1
      fi
    done
    if [[ "${BOOT_FAILED}" -ne 0 ]]; then
      exit 1
    fi
    echo "All ${#BOOTED_SHARDS[@]} shard emulators booted."
  else
    for s in "${SHARD_SERIALS[@]}"; do
      if [[ "$(adb -s "${s}" get-state 2>/dev/null || true)" != "device" ]]; then
        echo "error: shard device '${s}' is not online in 'device' state" >&2
        exit 1
      fi
    done
  fi

  SHARD_ABI="$(adb -s "${SHARD_SERIALS[0]}" shell getprop ro.product.cpu.abi | tr -d '\r\n')"
  case "${SHARD_ABI}" in
    x86_64) SHARD_CAT_ARCH="x86_64" ;;
    arm64-v8a) SHARD_CAT_ARCH="arm64" ;;
    *) echo "error: unsupported device ABI '${SHARD_ABI}'" >&2; exit 1 ;;
  esac

  SHARD_COUNT="${#SHARD_SERIALS[@]}"
  SHARD_LISTS_RAW="$(python3 - <<'PY' "${CATALOG_FILE}" "${SHARD_CAT_ARCH}" "${ONLY_IDS}" "${FROM_ID}" "${RESUME}" "${REPORT_JSON}" "${SHARD_COUNT}"
import json, os, sys
catalog_file, cat_arch, only_ids_raw, from_id, resume_raw, report_json, shard_count_raw = sys.argv[1:8]
resume = resume_raw == "1"
shard_count = int(shard_count_raw)
with open(catalog_file, "r", encoding="utf-8") as f:
    catalog = json.load(f)
apps = [a for a in catalog["apps"] if cat_arch in a.get("architectures", [])]
if only_ids_raw:
    order = {x.strip(): i for i, x in enumerate(only_ids_raw.split(",")) if x.strip()}
    only_set = set(order.keys())
    apps = sorted([a for a in apps if a["id"] in only_set], key=lambda a: order[a["id"]])
elif from_id:
    idx = next((i for i, a in enumerate(apps) if a["id"] == from_id), None)
    if idx is None:
        print(f"error: --from id '{from_id}' not found among {cat_arch} catalog apps", file=sys.stderr)
        sys.exit(2)
    apps = apps[idx:]
resumed = {}
if resume and os.path.exists(report_json):
    try:
        with open(report_json, "r", encoding="utf-8") as f:
            for item in json.load(f).get("results", []):
                resumed[item["id"]] = item
    except (OSError, json.JSONDecodeError):
        pass
pending = [a["id"] for a in apps if not (resume and resumed.get(a["id"], {}).get("status") == "PASS")]
buckets = [[] for _ in range(shard_count)]
for idx, app_id in enumerate(pending):
    buckets[idx % shard_count].append(app_id)
for b in buckets:
    print(",".join(b))
PY
)"
  mapfile -t SHARD_BUCKETS <<< "${SHARD_LISTS_RAW}"

  SHARD_PIDS=()
  SHARD_REPORTS=()
  SHARD_INDICES=()
  for ((i=0; i<SHARD_COUNT; i++)); do
    bucket="${SHARD_BUCKETS[$i]:-}"
    [[ -n "${bucket}" ]] || continue
    s="${SHARD_SERIALS[$i]}"
    s_report="${ROOT}/build/catalog-render-shard-${i}.json"
    s_log="${ROOT}/build/catalog-render-shard-${i}.log"
    rm -f "${s_report}" "${s_report%.json}.md"
    args=(
      --serial "${s}"
      --pkg "${APP_PKG}"
      --only "${bucket}"
      --report "${s_report}"
      --screenshots "${SCREENSHOT_DIR}"
      --prune-below-mb "${PRUNE_BELOW_MB}"
      --timeout "${TIMEOUT_S}"
    )
    [[ "${SKIP_INSTALL}" -eq 1 ]] && args+=(--skip-install)
    [[ "${NO_INSTALL_APK}" -eq 1 ]] && args+=(--no-install-apk)
    [[ "${ADB_PROXY}" -eq 1 ]] && args+=(--adb-proxy)
    echo "Launching shard ${i} on ${s}: ${bucket} (log=${s_log})"
    CARACAL_ADB_PROXY_PORT="$((18080 + i))" "$0" "${args[@]}" >"${s_log}" 2>&1 &
    SHARD_PIDS+=("$!")
    SHARD_REPORTS+=("${s_report}")
    SHARD_INDICES+=("${i}")
  done

  if [[ "${#SHARD_PIDS[@]}" -eq 0 ]]; then
    echo "No pending apps to run across shards."
    exit 0
  fi

  SHARD_FAIL=0
  for ((k=0; k<${#SHARD_PIDS[@]}; k++)); do
    pid="${SHARD_PIDS[$k]}"
    idx="${SHARD_INDICES[$k]}"
    if wait "${pid}"; then
      echo "Shard ${idx} finished OK."
    else
      rc=$?
      echo "Shard ${idx} finished with rc=${rc} (see build/catalog-render-shard-${idx}.log)."
      SHARD_FAIL=1
    fi
  done

  SERIALS_JOINED="$(IFS=','; echo "${SHARD_SERIALS[*]}")"
  MERGE_RC=0
  python3 - <<'PY' "${CATALOG_FILE}" "${SHARD_CAT_ARCH}" "${APP_PKG}" "${SERIALS_JOINED}" "${SHARD_COUNT}" "${REPORT_JSON}" "${RESUME}" "${SHARD_REPORTS[@]}" || MERGE_RC=$?
import json, os, sys
from datetime import datetime, timezone

catalog_file, cat_arch, app_pkg, serials_joined, shard_count_raw, report_json, resume_raw = sys.argv[1:8]
shard_reports = sys.argv[8:]
shard_count = int(shard_count_raw)
resume = resume_raw == "1"

with open(catalog_file, "r", encoding="utf-8") as f:
    cat_order = {a["id"]: idx for idx, a in enumerate(json.load(f)["apps"])}

merged = {}
if resume and os.path.exists(report_json):
    try:
        with open(report_json, "r", encoding="utf-8") as f:
            for item in json.load(f).get("results", []):
                if item.get("status") == "PASS":
                    merged[item["id"]] = item
    except (OSError, json.JSONDecodeError):
        pass

for sp in shard_reports:
    if not os.path.exists(sp):
        continue
    with open(sp, "r", encoding="utf-8") as f:
        for item in json.load(f).get("results", []):
            merged[item["id"]] = item

items = sorted(merged.values(), key=lambda r: cat_order.get(r["id"], 999999))
passed = sum(1 for r in items if r["status"] == "PASS")
failed = sum(1 for r in items if r["status"] == "FAIL")
skipped = sum(1 for r in items if r["status"] == "SKIP")
report_md = report_json[:-5] + ".md" if report_json.endswith(".json") else report_json + ".md"
payload = {
    "updatedAt": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    "serial": serials_joined,
    "shards": shard_count,
    "arch": cat_arch,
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
    f"# Catalog Launch & Render Verification Report ({cat_arch})",
    "",
    f"- Updated: `{payload['updatedAt']}`",
    f"- Serial: `{serials_joined}` ({shard_count} shards)",
    f"- Summary: **{passed} PASS**, **{failed} FAIL**, **{skipped} SKIP** ({len(items)} tracked)",
    "",
    "| App ID | Quirk | Status | Install s | Launch s | Window | Content | Surface | Frames | Colors | Spread | Free MB | Note |",
    "| --- | --- | --- | ---: | ---: | --- | --- | --- | ---: | ---: | ---: | ---: | --- |",
]
for r in items:
    note = r.get("error", "").replace("\n", " ").replace("|", "/")[:120]
    lines.append(
        f"| `{r['id']}` | `{r.get('quirk', '')}` | **{r['status']}** | "
        f"{r.get('installSec', 0):.1f} | {r.get('launchSec', 0):.1f} | "
        f"{r.get('window', '-')} | {r.get('content', '-')} | {r.get('surface', '-')} | "
        f"{r.get('frames', 0)} | {r.get('colors', 0)} | {r.get('spread', 0)} | "
        f"{r.get('freeMb', -1)} | {note} |"
    )
with open(report_md, "w", encoding="utf-8") as f:
    f.write("\n".join(lines) + "\n")

for sp in shard_reports:
    for p in (sp, sp[:-5] + ".md" if sp.endswith(".json") else ""):
        if p and os.path.exists(p):
            os.remove(p)

print(f"\nMerged sharded report ({shard_count} shards): {passed} PASS, {failed} FAIL, {skipped} SKIP ({len(items)} tracked)")
print(f"Report written to {report_json} and {report_md}")
sys.exit(1 if failed > 0 else 0)
PY

  if [[ "${SHARD_FAIL}" -ne 0 || "${MERGE_RC}" -ne 0 ]]; then
    exit 1
  fi
  exit 0
fi

if [[ "${#SHARD_SERIALS[@]}" -eq 1 && -z "${SERIAL}" ]]; then
  SERIAL="${SHARD_SERIALS[0]}"
fi

if [[ -z "${SERIAL}" ]]; then
  ONLINE="$(detect_online_serial)"
  COUNT="$(echo "${ONLINE}" | sed '/^$/d' | wc -l | tr -d ' ')"
  if [[ "${COUNT}" -eq 1 ]]; then
    SERIAL="$(echo "${ONLINE}" | head -n 1)"
  elif [[ "${COUNT}" -eq 0 && -n "${AVD_NAME}" ]]; then
    if [[ "$(uname -s)" == "Darwin" ]]; then
      DEFAULT_SDK_ROOT="${HOME}/Library/Android/sdk"
    else
      DEFAULT_SDK_ROOT="${HOME}/Android/Sdk"
    fi
    SDK_ROOT="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-${DEFAULT_SDK_ROOT}}}"
    EMU_BIN="${SDK_ROOT}/emulator/emulator"
    if [[ ! -x "${EMU_BIN}" ]]; then
      echo "error: emulator binary not found at ${EMU_BIN}" >&2
      exit 1
    fi
    echo "Booting AVD '${AVD_NAME}'..."
    EMU_LOG="${ROOT}/build/emulator-${AVD_NAME}.log"
    mkdir -p "${ROOT}/build"
    nohup "${EMU_BIN}" -avd "${AVD_NAME}" -memory 6144 -cores 6 -gpu host \
      -no-snapshot -no-audio -no-boot-anim -no-window >"${EMU_LOG}" 2>&1 &
    EMU_PID=$!
    echo "Emulator PID=${EMU_PID} log=${EMU_LOG}"
    adb wait-for-device
    BOOT_DEADLINE=$((SECONDS + 180))
    while [[ "${SECONDS}" -lt "${BOOT_DEADLINE}" ]]; do
      BOOTED="$(adb shell getprop sys.boot_completed 2>/dev/null | tr -d '\r\n' || true)"
      if [[ "${BOOTED}" == "1" ]]; then
        break
      fi
      sleep 2
    done
    if [[ "$(adb shell getprop sys.boot_completed 2>/dev/null | tr -d '\r\n' || true)" != "1" ]]; then
      echo "error: AVD '${AVD_NAME}' failed to boot within 180s" >&2
      exit 1
    fi
    SERIAL="$(detect_online_serial | head -n 1)"
    adb -s "${SERIAL}" shell "wm dismiss-keyguard; input keyevent 82" >/dev/null 2>&1 || true
  else
    echo "error: pass --serial <adb-serial> (or --avd <name> when no device is online)" >&2
    exit 2
  fi
fi

if [[ "$(adb -s "${SERIAL}" get-state 2>/dev/null || true)" != "device" ]]; then
  echo "error: device '${SERIAL}' is not online in 'device' state" >&2
  exit 1
fi

ABI="$(adb -s "${SERIAL}" shell getprop ro.product.cpu.abi | tr -d '\r\n')"
case "${ABI}" in
  x86_64)
    CAT_ARCH="x86_64"
    DEB_ARCH="amd64"
    LIB_ARCH="x86_64"
    BUNDLE_TAR="${CARACAL_X86_64_BUNDLE_TAR:-/tmp/caracal-test-rootfs-bundle.tar.gz}"
    DEBIAN_URL="https://raw.githubusercontent.com/debuerreotype/docker-debian-artifacts/69faaf492e77aff83e4c7fc401017c9d25ecde24/trixie/slim/oci/blobs/rootfs.tar.gz"
    DEBIAN_SHA256="6fc242d221a673263eabd14a9ad9584d3177c96e5cb504c891497338e2f912f5"
    ;;
  arm64-v8a)
    CAT_ARCH="arm64"
    DEB_ARCH="arm64"
    LIB_ARCH="arm64"
    BUNDLE_TAR="${CARACAL_ARM64_BUNDLE_TAR:-/tmp/caracal-arm64-rootfs-bundle.tar.gz}"
    DEBIAN_URL="https://raw.githubusercontent.com/debuerreotype/docker-debian-artifacts/e36653f9967231373aeba7cff2102fd004ac4f4a/trixie/slim/oci/blobs/rootfs.tar.gz"
    DEBIAN_SHA256="2b70e040f7d132c8d366ee0223462552686510fb372ea5a83822973c30f19e36"
    ;;
  *)
    echo "error: unsupported device ABI '${ABI}'" >&2
    exit 1
    ;;
esac

if [[ "${NO_INSTALL_APK}" -eq 0 ]]; then
  APP_APK="${ROOT}/android/app/build/outputs/apk/debug/app-universal-debug.apk"
  TEST_APK="${ROOT}/android/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk"
  if [[ ! -f "${APP_APK}" || ! -f "${TEST_APK}" ]]; then
    (
      cd "${ROOT}/android"
      gradle :app:assembleDebug :app:assembleDebugAndroidTest --no-daemon
    )
  fi
  echo "Installing ${APP_APK} and ${TEST_APK}..."
  adb -s "${SERIAL}" install -r --no-streaming "${APP_APK}"
  adb -s "${SERIAL}" install -r --no-streaming "${TEST_APK}"
fi

APK_PATH="$(adb -s "${SERIAL}" shell pm path "${APP_PKG}" | tr -d '\r' | sed 's/^package://' | head -n 1)"
if [[ -z "${APK_PATH}" ]]; then
  echo "error: package ${APP_PKG} not installed on ${SERIAL}" >&2
  exit 1
fi
NATIVE_LIB_DIR="$(dirname "${APK_PATH}")/lib/${LIB_ARCH}"

if ! adb -s "${SERIAL}" shell "run-as ${APP_PKG} test -f files/rootfs/etc/debian_version" >/dev/null 2>&1; then
  TMP_STAGE="/data/local/tmp/caracal-render-rootfs.tar.gz"
  trap 'adb -s "${SERIAL}" shell "rm -f ${TMP_STAGE}" >/dev/null 2>&1 || true' EXIT
  if [[ ! -f "${BUNDLE_TAR}" ]]; then
    CACHE_DEB="/tmp/caracal-debian13-${DEB_ARCH}.tar.gz"
    if [[ ! -f "${CACHE_DEB}" ]]; then
      echo "Downloading pinned Debian 13 (${DEB_ARCH}) rootfs..."
      curl -fsSL -o "${CACHE_DEB}" "${DEBIAN_URL}"
    fi
    if command -v sha256sum >/dev/null 2>&1; then
      echo "${DEBIAN_SHA256}  ${CACHE_DEB}" | sha256sum --check --strict
    elif command -v shasum >/dev/null 2>&1; then
      echo "${DEBIAN_SHA256}  ${CACHE_DEB}" | shasum -a 256 -c -
    else
      echo "error: neither sha256sum nor shasum found" >&2
      exit 1
    fi
    BUNDLE_TAR="${CACHE_DEB}"
  fi
  echo "Staging rootfs tarball ${BUNDLE_TAR} into ${APP_PKG}..."
  adb -s "${SERIAL}" push "${BUNDLE_TAR}" "${TMP_STAGE}"
  adb -s "${SERIAL}" shell "run-as ${APP_PKG} sh -c 'mkdir -p files && rm -rf files/rootfs files/rootfs.tar.gz && cat ${TMP_STAGE} > files/rootfs.tar.gz' && rm -f ${TMP_STAGE}"
  echo "Extracting rootfs and applying guest overlay via CaracalGuestE2eInstrumentationTest..."
  adb -s "${SERIAL}" shell am instrument -w \
    -e class dev.caracal.app.CaracalGuestE2eInstrumentationTest#guestDebian13ExecFakeRootPipeAndAptWrappers \
    "${APP_PKG}.test/androidx.test.runner.AndroidJUnitRunner"
  adb -s "${SERIAL}" shell "run-as ${APP_PKG} rm -f files/rootfs.tar.gz"
fi

# Refresh guest overlay / schema 5 by launching MainActivity briefly so migration runs if needed.
adb -s "${SERIAL}" shell "am force-stop ${APP_PKG}" >/dev/null 2>&1 || true
adb -s "${SERIAL}" shell "am start -W -n ${APP_PKG}/dev.caracal.app.MainActivity" >/dev/null 2>&1 || true
sleep 3

mkdir -p "$(dirname "${REPORT_JSON}")" "${SCREENSHOT_DIR}" "${ROOT}/build/catalog-render-logs"
REPORT_MD="${REPORT_JSON%.json}.md"
LOG_DIR="${ROOT}/build/catalog-render-logs"

echo "=== Caracal Catalog Launch & Render Verification Suite ==="
echo "Serial:      ${SERIAL} (${ABI} / ${CAT_ARCH})"
echo "App:         ${APP_PKG}"
echo "Native:      ${NATIVE_LIB_DIR}"
echo "Report:      ${REPORT_JSON}"
echo "Screenshots: ${SCREENSHOT_DIR}"

python3 - <<'PY' \
  "${CATALOG_FILE}" "${SERIAL}" "${APP_PKG}" "${NATIVE_LIB_DIR}" "${CAT_ARCH}" \
  "${REPORT_JSON}" "${REPORT_MD}" "${LOG_DIR}" "${SCREENSHOT_DIR}" \
  "${ONLY_IDS}" "${FROM_ID}" "${RESUME}" "${SKIP_INSTALL}" \
  "${PRUNE_BELOW_MB}" "${TIMEOUT_S}" "${ADB_PROXY}"
import http.client
import http.server
import json
import os
import re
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
    cat_arch,
    report_json,
    report_md,
    log_dir,
    screenshot_dir,
    only_ids_raw,
    from_id,
    resume_raw,
    skip_install_raw,
    prune_below_mb_raw,
    timeout_s_raw,
    adb_proxy_raw,
) = sys.argv[1:17]

resume = resume_raw == "1"
skip_install = skip_install_raw == "1"
prune_below_mb = int(prune_below_mb_raw)
timeout_s = int(timeout_s_raw)
timeout_ms = timeout_s * 1000
adb_proxy = adb_proxy_raw == "1"
PROXY_PORT = int(os.environ.get("CARACAL_ADB_PROXY_PORT", "18080"))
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

USER_AGENT = "Caracal/1.0"
APT_FRAGMENT_PREFIX = "apt:"
MAX_APT_INDEX_BYTES = 8 * 1024 * 1024

def _normalize_npm_pkg_name(pkg_spec):
    trimmed = pkg_spec.strip()
    if trimmed.startswith("@"):
        slash_idx = trimmed.find("/")
        ver_idx = trimmed.find("@", slash_idx + 1) if slash_idx >= 0 else -1
    else:
        ver_idx = trimmed.find("@")
    return trimmed[:ver_idx] if ver_idx > 0 else trimmed

def _split_deb_epoch(ver):
    if ":" in ver:
        ep, rest = ver.split(":", 1)
        try:
            return int(ep), rest
        except ValueError:
            return 0, rest
    return 0, ver

def _split_deb_revision(ver):
    if "-" in ver:
        idx = ver.rfind("-")
        return ver[:idx], ver[idx + 1:]
    return ver, "0"

def _deb_char_order(ch):
    if ch == "~":
        return -1
    if ch.isalpha():
        return ord(ch)
    return ord(ch) + 256

def _compare_deb_part(a, b):
    i = j = 0
    la, lb = len(a), len(b)
    while i < la or j < lb:
        while (i < la and not a[i].isdigit()) or (j < lb and not b[j].isdigit()):
            wa = _deb_char_order(a[i]) if (i < la and not a[i].isdigit()) else 0
            wb = _deb_char_order(b[j]) if (j < lb and not b[j].isdigit()) else 0
            if wa != wb:
                return -1 if wa < wb else 1
            if i < la and not a[i].isdigit():
                i += 1
            if j < lb and not b[j].isdigit():
                j += 1
        while i < la and a[i] == "0":
            i += 1
        while j < lb and b[j] == "0":
            j += 1
        sa, sb = i, j
        while i < la and a[i].isdigit():
            i += 1
        while j < lb and b[j].isdigit():
            j += 1
        lena, lenb = i - sa, j - sb
        if lena != lenb:
            return -1 if lena < lenb else 1
        pa, pb = a[sa:i], b[sb:j]
        if pa != pb:
            return -1 if pa < pb else 1
    return 0

def _compare_deb_versions(a, b):
    ea, ra = _split_deb_epoch(a.strip())
    eb, rb = _split_deb_epoch(b.strip())
    if ea != eb:
        return -1 if ea < eb else 1
    ua, va = _split_deb_revision(ra)
    ub, vb = _split_deb_revision(rb)
    uc = _compare_deb_part(ua, ub)
    return uc if uc != 0 else _compare_deb_part(va, vb)

def _extract_deb_from_apt_index(index_text, index_url, pkg_name):
    dists_idx = index_url.find("/dists/")
    if dists_idx >= 0:
        repo_root = index_url[:dists_idx + 1]
    else:
        slash_idx = index_url.rfind("/")
        repo_root = index_url[:slash_idx + 1] if slash_idx >= 0 else index_url
    best_ver = ""
    best_fn = ""
    stanzas = []
    cur = {}
    for line in index_text.splitlines():
        if not line.strip():
            if cur:
                stanzas.append(cur)
                cur = {}
        elif not line[0].isspace() and ":" in line:
            k, v = line.split(":", 1)
            cur[k.strip()] = v.strip()
    if cur:
        stanzas.append(cur)
    for st in stanzas:
        if st.get("Package") != pkg_name:
            continue
        ver = st.get("Version", "")
        fn = st.get("Filename", "")
        if not ver or not fn:
            continue
        if not best_fn or _compare_deb_versions(ver, best_ver) > 0:
            best_ver = ver
            best_fn = fn
    if not best_fn:
        return None
    return urllib.parse.urljoin(repo_root, best_fn)

JB_FRAGMENT_PREFIX = "jb:"

def resolve_archive_url(archive_url):
    base, frag = urllib.parse.urldefrag(archive_url)
    if not (frag and frag.startswith(JB_FRAGMENT_PREFIX)):
        return base
    spec = frag[len(JB_FRAGMENT_PREFIX):].strip()
    parts = spec.split(".")
    if len(parts) != 2:
        raise RuntimeError(f"Invalid JetBrains fragment '{frag}' in {archive_url}")
    code, platform = parts[0].strip(), parts[1].strip()
    last_err = None
    for attempt in range(3):
        try:
            req = urllib.request.Request(base, headers={"User-Agent": USER_AGENT}, method="GET")
            with urllib.request.urlopen(req, timeout=20) as resp:
                data = json.loads(resp.read(2 * 1024 * 1024).decode("utf-8"))
            rels = data.get(code) or []
            entry = ((rels[0].get("downloads") or {}).get(platform) or {}) if rels else {}
            link = entry.get("link")
            if not link or not link.startswith("https://"):
                raise RuntimeError(f"No JetBrains HTTPS link for {spec} in {base}")
            return link
        except Exception as exc:
            last_err = exc
            if attempt < 2:
                time.sleep(2)
    raise last_err

def _resolve_deb_url_once(deb_url):
    current = deb_url
    for _ in range(3):
        base, frag = urllib.parse.urldefrag(current)
        parsed = urllib.parse.urlsplit(base)
        if parsed.hostname and parsed.hostname.lower() == QQ_DL_HOST and "sign=" not in parsed.query:
            return _sign_qq_url(base)
        req = urllib.request.Request(base, headers={"User-Agent": USER_AGENT}, method="GET")
        with urllib.request.urlopen(req, timeout=20) as resp:
            if frag and frag.startswith(APT_FRAGMENT_PREFIX):
                pkg_name = frag[len(APT_FRAGMENT_PREFIX):].strip()
                raw_index = resp.read(MAX_APT_INDEX_BYTES + 1)
                if len(raw_index) > MAX_APT_INDEX_BYTES:
                    raise RuntimeError(f"APT index exceeded {MAX_APT_INDEX_BYTES} bytes: {base}")
                nxt = _extract_deb_from_apt_index(raw_index.decode("utf-8", "replace"), base, pkg_name)
                if not nxt or not nxt.startswith(("https://", "http://")):
                    raise RuntimeError(f"Package '{pkg_name}' not found in APT index {base}")
                return nxt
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

def resolve_deb_url(deb_url):
    last_err = None
    for attempt in range(3):
        try:
            return _resolve_deb_url_once(deb_url)
        except Exception as exc:
            last_err = exc
            if attempt < 2:
                time.sleep(2)
    raise last_err

only_ids = {x.strip() for x in only_ids_raw.split(",") if x.strip()} if only_ids_raw else None

with open(catalog_file, "r", encoding="utf-8") as f:
    catalog = json.load(f)

apps = [a for a in catalog["apps"] if cat_arch in a.get("architectures", [])]
if only_ids is not None:
    order = {x.strip(): i for i, x in enumerate(only_ids_raw.split(",")) if x.strip()}
    apps = sorted([a for a in apps if a["id"] in only_ids], key=lambda a: order[a["id"]])
elif from_id:
    idx = next((i for i, a in enumerate(apps) if a["id"] == from_id), None)
    if idx is None:
        print(f"error: --from id '{from_id}' not found among {cat_arch} catalog apps", file=sys.stderr)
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
        "arch": cat_arch,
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
        f"# Catalog Launch & Render Verification Report ({cat_arch})",
        "",
        f"- Updated: `{payload['updatedAt']}`",
        f"- Serial: `{serial}`",
        f"- Summary: **{passed} PASS**, **{failed} FAIL**, **{skipped} SKIP** ({len(items)} tracked)",
        "",
        "| App ID | Quirk | Status | Install s | Launch s | Window | Content | Surface | Frames | Colors | Spread | Free MB | Note |",
        "| --- | --- | --- | ---: | ---: | --- | --- | --- | ---: | ---: | ---: | ---: | --- |",
    ]
    for r in items:
        note = r.get("error", "").replace("\n", " ").replace("|", "/")[:120]
        lines.append(
            f"| `{r['id']}` | `{r.get('quirk', '')}` | **{r['status']}** | "
            f"{r.get('installSec', 0):.1f} | {r.get('launchSec', 0):.1f} | "
            f"{r.get('window', '-')} | {r.get('content', '-')} | {r.get('surface', '-')} | "
            f"{r.get('frames', 0)} | {r.get('colors', 0)} | {r.get('spread', 0)} | "
            f"{r.get('freeMb', -1)} | {note} |"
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

def run_guest(guest_cmd, timeout=1800):
    inner_cmd = (
        f'FILES="$(pwd)/files"; '
        f'mkdir -p "$FILES/run"; '
        f'[ -s "$FILES/run/proc-version" ] || '
        f'  (printf "Linux version %s-caracal (caracal@android) #1 SMP PREEMPT\\n" "$(uname -r)" > "$FILES/run/proc-version" && chmod 644 "$FILES/run/proc-version"); '
        f'[ -s "$FILES/run/resolv.conf" ] || '
        f'  cp "$FILES/rootfs/etc/resolv.conf" "$FILES/run/resolv.conf" 2>/dev/null || '
        f'  printf "nameserver 8.8.8.8\\n" > "$FILES/run/resolv.conf"; '
        f'HOME_BIND=""; '
        f'if [ -d "$FILES/home/caracal" ]; then HOME_BIND="-b $FILES/home/caracal:/home/caracal"; fi; '
        f'exec env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:/usr/local/games:/usr/games '
        f'HOME=/root TERM=xterm-256color LANG=C.UTF-8 DEBIAN_FRONTEND=noninteractive '
        f'APT_LISTCHANGES_FRONTEND=none '
        f'sh -c \'exec "$@"\' _ '
        f'{shlex.quote(native_lib_dir + "/libcaracal_tracebox.so")} '
        f'-r "$FILES/rootfs" -l {shlex.quote(native_lib_dir + "/libcaracal_loader.so")} '
        f'-0 --landlock-profile admin --anon-exec '
        f'-b "$FILES/run/resolv.conf:/etc/resolv.conf" '
        f'-b "$FILES/run/proc-version:/proc/version" '
        f'$HOME_BIND '
        f'-- /bin/sh -s'
    )
    proc = subprocess.run(
        ["adb", "-s", serial, "shell", "-T", f"run-as {app_pkg} sh -c {shlex.quote(inner_cmd)}"],
        input=guest_cmd + "\n",
        capture_output=True,
        text=True,
        timeout=timeout,
    )
    return proc.returncode, (proc.stdout or "") + (proc.stderr or "")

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

def refresh_app_network_window():
    adb_shell(f"cmd deviceidle tempwhitelist -d 300000 {app_pkg}", timeout=15)

stop_keepalive = threading.Event()
def keepalive_loop():
    while not stop_keepalive.wait(15):
        try:
            refresh_app_network_window()
        except Exception:
            pass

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

refresh_app_network_window()
threading.Thread(target=keepalive_loop, daemon=True).start()

TRANSIENT_MARKERS = (
    "Failed to fetch",
    "Temporary failure resolving",
    "Connection timed out",
    "Software caused connection abort",
    "Could not connect",
    f"Unable to connect to 127.0.0.1:{PROXY_PORT}",
    "adb: device offline",
)

proxy_server = None
apt_proxy_args = ""
curl_proxy_args = ""
if adb_proxy:
    proxy_server = http.server.ThreadingHTTPServer(("127.0.0.1", PROXY_PORT), RelayHandler)
    threading.Thread(target=proxy_server.serve_forever, daemon=True).start()
    if not ensure_adb_proxy():
        print(f"error: adb reverse failed for tcp:{PROXY_PORT}", file=sys.stderr)
        stop_keepalive.set()
        proxy_server.shutdown()
        proxy_server.server_close()
        sys.exit(1)
    proxy_url = f"http://127.0.0.1:{PROXY_PORT}"
    apt_proxy_args = f"-o Acquire::http::Proxy={proxy_url} -o Acquire::https::Proxy={proxy_url} "
    curl_proxy_args = f"-x {proxy_url} "
    print(f"ADB reverse proxy active on 127.0.0.1:{PROXY_PORT}", flush=True)

RESULT_RE = re.compile(
    r"CARACAL_APP_RENDER_RESULT id=(\S+) ok=(\S+) title='(.*?)' "
    r"window=(\S+) content=(\S+) surface=(\S+) frames=(\d+) "
    r"colors=(\d+) spread=(\d+) nonBg=(\d+)"
)
KEEP_IDS = {"foot", "libreoffice", "kcalc", "kwrite"}

try:
    if not skip_install:
        run_guest("dpkg --audit >/dev/null 2>&1 || dpkg --configure -a", timeout=180)
        print("Updating APT package index inside rootfs...", flush=True)
        for u_attempt in range(3):
            refresh_app_network_window()
            rc_u, out_u = run_guest(
                f"apt-get update {apt_proxy_args}-o Acquire::Retries=5 -o Acquire::http::Timeout=30",
                timeout=300,
            )
            rc_chk, _ = run_guest("apt-cache show curl >/dev/null 2>&1", timeout=30)
            if rc_u == 0 and rc_chk == 0:
                break
            if u_attempt < 2:
                print(
                    f"  apt-get update incomplete (rc={rc_u}, curl_indexed={rc_chk == 0}); retrying...",
                    flush=True,
                )
                time.sleep(3)
        if rc_u != 0 or rc_chk != 0:
            print(
                f"error: apt-get update failed or missing Debian index (rc={rc_u}, curl_indexed={rc_chk == 0}):\n{out_u[-1500:]}",
                file=sys.stderr,
            )
            sys.exit(1)
        run_guest(
            f"dpkg --configure -a >/dev/null 2>&1 || true; "
            f"apt-get install -f -y --no-install-recommends {apt_proxy_args}>/dev/null 2>&1 || true",
            timeout=300,
        )

    total = len(apps)
    any_fail = False
    for i, app in enumerate(apps, 1):
        app_id = app["id"]
        quirk = app.get("quirkProfile", "")
        if resume and results.get(app_id, {}).get("status") == "PASS":
            print(f"[{i}/{total}] SKIP {app_id} (already PASS)", flush=True)
            continue

        ovr = app.get("archOverrides", {}).get(cat_arch, {})
        pkgs = list(ovr.get("packages") or app["packages"])
        exec_cmd = ovr.get("exec") or app["exec"]
        deb_url = ovr.get("debUrl")
        archive_url = ovr.get("archiveUrl") or app.get("archiveUrl")
        npm_pkg = ovr.get("npmPackage") or app.get("npmPackage")
        npm_pkg_name = _normalize_npm_pkg_name(npm_pkg) if npm_pkg else None

        install_pkgs = list(pkgs)
        if archive_url:
            for extra in ("tar", "gzip", "ca-certificates"):
                if extra not in install_pkgs:
                    install_pkgs.append(extra)
        if npm_pkg:
            for extra in ("nodejs", "npm", "ca-certificates"):
                if extra not in install_pkgs:
                    install_pkgs.append(extra)
        if exec_cmd == "foot" or exec_cmd.startswith("foot "):
            for extra in ("foot", "foot-terminfo"):
                if extra not in install_pkgs:
                    install_pkgs.append(extra)
        if "labplot" in install_pkgs and "cantor-backend-python3" not in install_pkgs:
            install_pkgs.append("cantor-backend-python3")
        if "plasma-systemmonitor" in install_pkgs and "qml6-module-org-kde-coreaddons" not in install_pkgs:
            install_pkgs.append("qml6-module-org-kde-coreaddons")
        if "elisa" in install_pkgs and "vlc-plugin-base" not in install_pkgs:
            install_pkgs.append("vlc-plugin-base")

        APP_EXTRA_OPT = {
            "alacritty": [
                "libegl1", "libgl1", "libgles2", "libgl1-mesa-dri", "libwayland-cursor0",
            ],
            "kitty": [
                "libwayland-cursor0", "libwayland-egl1", "libegl1",
                "libgl1", "libgles2", "libgl1-mesa-dri",
            ],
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
                "xwayland",
            ],
            "claude-desktop": [
                "libasound2t64", "libgbm1", "libcups2t64", "libxkbcommon0",
                "libxcomposite1", "libxdamage1", "libxrandr2", "fonts-noto-cjk",
                "xwayland",
            ],
            "cursor": [
                "libasound2t64", "libgbm1", "libcups2t64", "libxkbcommon0",
                "libxcomposite1", "libxdamage1", "libxrandr2", "fonts-noto-cjk",
                "xwayland",
            ],
        }
        JETBRAINS_EXTRA_OPT = [
            "libx11-6", "libxext6", "libxcursor1", "libxrandr2", "libasound2t64",
            "libnss3", "libgbm1", "libgtk-3-0t64", "libatk-bridge2.0-0t64", "libcups2t64",
            "libxcomposite1", "libxdamage1", "libxkbcommon0", "libfuse2t64", "fonts-noto-cjk",
        ]
        optional_pkgs = []
        if archive_url:
            for op in JETBRAINS_EXTRA_OPT:
                if op not in optional_pkgs and op not in install_pkgs:
                    optional_pkgs.append(op)
        for ep, elist in APP_EXTRA_OPT.items():
            if ep in install_pkgs:
                for op in elist:
                    if op not in optional_pkgs and op not in install_pkgs:
                        optional_pkgs.append(op)
        if quirk == "qt-wayland":
            optional_pkgs.extend(["qt6-wayland", "qtwayland5"])
        if quirk.endswith("xwayland") or quirk == "gl-wayland":
            optional_pkgs.append("xwayland")
        if quirk == "gl-wayland":
            optional_pkgs.append("libgl1-mesa-dri")

        tokens = shlex.split(exec_cmd)
        if len(tokens) >= 3 and tokens[0] == "foot" and tokens[1] == "-e":
            bin_name = tokens[2]
        else:
            bin_name = tokens[0]

        install_sec = 0.0
        install_out = ""
        install_ok = True
        install_err = ""
        if not skip_install:
            t_inst = time.monotonic()
            pkgs_q = " ".join(shlex.quote(p) for p in install_pkgs)
            dpkg_checks = " && ".join(
                f"dpkg-query -W -f='${{Status}}' {shlex.quote(p)} 2>/dev/null | grep -qx 'install ok installed'"
                for p in install_pkgs
            )
            resolve_failed_err = ""
            if archive_url:
                try:
                    resolved_archive_url = resolve_archive_url(archive_url)
                except Exception as exc:
                    resolve_failed_err = f"failed to resolve archiveUrl for {app_id}: {exc}"
                    resolved_archive_url = ""
                dest = f"/opt/caracal/{app_id}"
                inst_step = (
                    f"if [ ! -f {shlex.quote(dest + '/.caracal-installed')} ]; then "
                    f"  apt-get install -y --no-install-recommends {apt_proxy_args}-o Acquire::Retries=3 -o Acquire::http::Timeout=30 curl ca-certificates tar gzip {pkgs_q}; "
                    f"  rm -rf {shlex.quote(dest + '.tmp')}; mkdir -p {shlex.quote(dest + '.tmp')} /usr/local/bin; "
                    f"  (curl -fsSL -L --retry 3 --connect-timeout 30 --speed-limit 1024 --speed-time 45 -A {shlex.quote(USER_AGENT)} {curl_proxy_args}{shlex.quote(resolved_archive_url)} | "
                    f"   tar -xz --strip-components=1 -C {shlex.quote(dest + '.tmp')}) || (rm -rf {shlex.quote(dest + '.tmp')}; exit 1); "
                    f"  rm -rf {shlex.quote(dest)}; mv {shlex.quote(dest + '.tmp')} {shlex.quote(dest)}; "
                    f"  ln -sfn {shlex.quote(dest + '/bin/' + bin_name)} {shlex.quote('/usr/local/bin/' + bin_name)}; "
                    f"  touch {shlex.quote(dest + '/.caracal-installed')}; "
                    f"fi"
                )
            elif deb_url:
                try:
                    resolved_deb_url = resolve_deb_url(deb_url)
                except Exception as exc:
                    resolve_failed_err = f"failed to resolve debUrl for {app_id}: {exc}"
                    resolved_deb_url = ""
                deb_tmp = f"/tmp/caracal-{app_id}.deb"
                inst_step = (
                    f"if ! ({dpkg_checks}); then "
                    f"  apt-get install -y --no-install-recommends {apt_proxy_args}-o Acquire::Retries=3 -o Acquire::http::Timeout=30 curl ca-certificates; "
                    f"  if ! curl -fsSL -L --retry 3 --connect-timeout 30 --speed-limit 1024 --speed-time 45 -A {shlex.quote(USER_AGENT)} {curl_proxy_args}-o {shlex.quote(deb_tmp)} {shlex.quote(resolved_deb_url)}; then "
                    f"    rm -f {shlex.quote(deb_tmp)}; exit 1; "
                    f"  fi; "
                    f"  apt-get install -y --no-install-recommends {apt_proxy_args}-o Acquire::Retries=3 -o Acquire::http::Timeout=30 {shlex.quote(deb_tmp)} || (rm -f {shlex.quote(deb_tmp)}; exit 1); "
                    f"  rm -f {shlex.quote(deb_tmp)}; "
                    f"fi"
                )
            elif npm_pkg:
                npm_proxy_env = ""
                if adb_proxy:
                    npm_proxy_env = f"HTTP_PROXY={proxy_url} HTTPS_PROXY={proxy_url} "
                npm_pkg_json = f"/usr/local/lib/node_modules/{npm_pkg_name}/package.json"
                inst_step = (
                    f"if ! ({dpkg_checks}); then "
                    f"  apt-get install -y --no-install-recommends {apt_proxy_args}-o Acquire::Retries=3 -o Acquire::http::Timeout=30 {pkgs_q}; "
                    f"fi; "
                    f"if [ ! -f {shlex.quote(npm_pkg_json)} ]; then "
                    f"  mkdir -p /usr/local/lib/node_modules /usr/local/bin; "
                    f"  {npm_proxy_env}npm_config_cache=/tmp/caracal-npm-cache "
                    f"    /usr/bin/npm install -g --prefix /usr/local --no-audit --no-fund --foreground-scripts -- {shlex.quote(npm_pkg)}; "
                    f"  rm -rf /tmp/caracal-npm-cache; "
                    f"fi"
                )
            else:
                inst_step = (
                    f"if ! ({dpkg_checks}); then "
                    f"  apt-get install -y --no-install-recommends {apt_proxy_args}-o Acquire::Retries=3 -o Acquire::http::Timeout=30 {pkgs_q}; "
                    f"fi"
                )
            opt_step = ""
            if optional_pkgs:
                opt_q = " ".join(shlex.quote(p) for p in optional_pkgs)
                opt_step = (
                    f"; for op in {opt_q}; do "
                    f"  if ! dpkg-query -W -f='${{Status}}' \"$op\" 2>/dev/null | grep -qx 'install ok installed'; then "
                    f"    if apt-cache show \"$op\" >/dev/null 2>&1; then "
                    f"      apt-get install -y --no-install-recommends {apt_proxy_args}\"$op\" || true; "
                    f"    fi; "
                    f"  fi; "
                    f"done"
                )
            bin_check = (
                f"command -v {shlex.quote(bin_name)} >/dev/null 2>&1 || "
                f"[ -x /usr/local/bin/{shlex.quote(bin_name)} ] || "
                f"[ -x /usr/bin/{shlex.quote(bin_name)} ] || "
                f"[ -x /usr/games/{shlex.quote(bin_name)} ]"
            )
            if app_id == "kde-plasma-desktop":
                bin_check = (
                    "command -v startplasma-wayland >/dev/null 2>&1 || "
                    "command -v plasmashell >/dev/null 2>&1 || "
                    "command -v kwin_wayland >/dev/null 2>&1"
                )
            final_pkg_checks = dpkg_checks
            if archive_url:
                final_pkg_checks = f"({dpkg_checks}) && [ -f {shlex.quote('/opt/caracal/' + app_id + '/.caracal-installed')} ]"
            elif npm_pkg:
                npm_pkg_json = f"/usr/local/lib/node_modules/{npm_pkg_name}/package.json"
                final_pkg_checks = f"({dpkg_checks}) && [ -f {shlex.quote(npm_pkg_json)} ]"
            full_inst = (
                f"set -e; {inst_step}{opt_step}; "
                f"({final_pkg_checks}); ({bin_check}); apt-get clean; echo '=== INSTALL_OK ==='"
            )
            print(f"[{i}/{total}] {app_id} ({quirk}) install...", flush=True)
            adb_shell(f"am force-stop {app_pkg}", timeout=15)
            rc_i = 1
            if resolve_failed_err:
                install_ok = False
                install_out = resolve_failed_err
                install_err = resolve_failed_err
                install_sec = time.monotonic() - t_inst
            else:
                inst_timeout = 3600 if (archive_url or deb_url or npm_pkg) else 1800
                for attempt in range(2):
                    ensure_adb_proxy()
                    refresh_app_network_window()
                    try:
                        rc_i, install_out = run_guest(full_inst, timeout=inst_timeout)
                    except subprocess.TimeoutExpired:
                        rc_i, install_out = 124, f"INSTALL TIMEOUT after {inst_timeout}s"
                    install_ok = rc_i == 0 and "=== INSTALL_OK ===" in install_out
                    is_transient = rc_i == 255 or any(m in install_out for m in TRANSIENT_MARKERS)
                    if install_ok or attempt == 1 or not is_transient:
                        break
                    print(f"  -> transient network error on {app_id} (rc={rc_i}); retrying once...", flush=True)
                    time.sleep(2)
                install_sec = time.monotonic() - t_inst
            if not install_ok and not resolve_failed_err:
                tail = [l.strip() for l in install_out.splitlines() if l.strip()][-4:]
                install_err = f"install rc={rc_i}: " + " | ".join(tail)
                run_guest(
                    f"apt-get purge -y {pkgs_q} >/dev/null 2>&1 || true; "
                    f"dpkg --configure -a >/dev/null 2>&1 || true; "
                    f"apt-get install -f -y --no-install-recommends {apt_proxy_args}>/dev/null 2>&1 || true; "
                    f"apt-get autoremove -y >/dev/null 2>&1 || true; apt-get clean",
                    timeout=300,
                )

        launch_sec = 0.0
        instr_out = ""
        logcat_out = ""
        denials = ""
        parsed = None
        render_ok = False
        launch_err = ""
        shot_host_path = ""

        if install_ok:
            print(f"[{i}/{total}] {app_id} ({quirk}) launch+render...", flush=True)
            shot_host = os.path.join(screenshot_dir, f"{app_id}.png")
            if os.path.exists(shot_host):
                os.remove(shot_host)
            adb_shell(f"run-as {app_pkg} rm -f cache/catalog-renders/{app_id}.png", timeout=15)
            adb_shell(f"am force-stop {app_pkg}", timeout=15)
            adb_shell("logcat -c", timeout=15)
            t_l = time.monotonic()
            inst_cmd = (
                f"am instrument -w "
                f"-e class dev.caracal.app.CatalogAppRenderDeviceTest#verifyCatalogAppLaunchesAndRenders "
                f"-e app_id {shlex.quote(app_id)} "
                f"-e timeout_ms {timeout_ms} "
                f"{app_pkg}.test/androidx.test.runner.AndroidJUnitRunner"
            )
            try:
                rc_l, instr_out = adb_shell(inst_cmd, timeout=timeout_s + 90)
            except subprocess.TimeoutExpired:
                rc_l, instr_out = 124, f"INSTRUMENT TIMEOUT after {timeout_s + 90}s"
            launch_sec = time.monotonic() - t_l

            _, logcat_out = adb_shell(
                "logcat -d -s Caracal:I CaracalStore:I AndroidRuntime:E",
                timeout=30,
            )
            _, all_log = adb_shell("logcat -d", timeout=30)
            denials = "\n".join(
                line for line in all_log.splitlines()
                if re.search(r"FATAL EXCEPTION|SIGSEGV|SIGABRT|avc:\s+denied.*dev\.caracal", line)
                and "tcontext=u:object_r:shell_test_data_file:s0" not in line
                and "tcontext=u:r:runas_app:" not in line
                and not (
                    "avc:  denied  { ioctl }" in line
                    and "tcontext=u:object_r:untrusted_app_all_devpts:" in line
                )
                and not (
                    "avc:  denied  { ioctl }" in line
                    and "ioctlcmd=0x5401" in line
                    and "tclass=file" in line
                )
                and not (
                    "avc:  denied  { ioctl }" in line
                    and "ioctlcmd=0x9409" in line
                    and "tclass=file" in line
                )
                and not (
                    "avc:  denied  { ioctl }" in line
                    and 'dev="pipefs"' in line
                    and "tclass=fifo_file" in line
                    and "ioctlcmd=0x54" in line
                )
                and not (
                    "avc:  denied  { ioctl }" in line
                    and "ioctlcmd=0x8927" in line
                    and "tclass=udp_socket" in line
                )
            )

            shot_host = os.path.join(screenshot_dir, f"{app_id}.png")
            pull_proc = subprocess.run(
                ["adb", "-s", serial, "shell", f"run-as {app_pkg} cat cache/catalog-renders/{app_id}.png"],
                capture_output=True,
                timeout=30,
            )
            if pull_proc.returncode == 0 and pull_proc.stdout.startswith(b"\x89PNG"):
                with open(shot_host, "wb") as sf:
                    sf.write(pull_proc.stdout)
                shot_host_path = shot_host

            adb_shell(f"am force-stop {app_pkg}", timeout=15)

            m = RESULT_RE.search(logcat_out)
            if m:
                parsed = {
                    "ok": m.group(2) == "true",
                    "title": m.group(3),
                    "window": m.group(4),
                    "content": m.group(5),
                    "surface": m.group(6),
                    "frames": int(m.group(7)),
                    "colors": int(m.group(8)),
                    "spread": int(m.group(9)),
                    "nonBg": int(m.group(10)),
                }

            instr_passed = (
                rc_l == 0
                and "OK (1 test)" in instr_out
                and "FAILURES!!!" not in instr_out
                and "Process crashed" not in instr_out
                and "INSTRUMENTATION_ABORTED" not in instr_out
            )
            is_crash_handler = parsed is not None and parsed["title"].endswith("Crash Handler")
            render_ok = (
                instr_passed
                and parsed is not None
                and parsed["ok"]
                and not denials
                and not is_crash_handler
            )
            if not render_ok:
                if denials:
                    first_denial = denials.splitlines()[0].strip()
                    launch_err = f"crash/selinux: {first_denial}"
                elif is_crash_handler:
                    launch_err = f"crash handler window: {parsed['title']}"
                else:
                    err_lines = [l.strip() for l in instr_out.splitlines() if l.strip() and not l.startswith("at ")]
                    launch_err = " | ".join(err_lines[:4]) or f"rc={rc_l} no CARACAL_APP_RENDER_RESULT"

        free_mb = free_data_mb()
        log_path = os.path.join(log_dir, f"{app_id}.log")
        with open(log_path, "w", encoding="utf-8") as lf:
            lf.write("=== INSTALL ===\n" + install_out + "\n")
            lf.write("=== INSTRUMENT ===\n" + instr_out + "\n")
            lf.write("=== LOGCAT ===\n" + logcat_out + "\n")
            if denials:
                lf.write("=== FATAL/SELINUX ===\n" + denials + "\n")

        passed = install_ok and render_ok
        if passed:
            status = "PASS"
            err_msg = ""
            print(
                f"  -> PASS install={install_sec:.1f}s launch={launch_sec:.1f}s "
                f"win={parsed['window']} colors={parsed['colors']} spread={parsed['spread']} free={free_mb}MB",
                flush=True,
            )
        else:
            status = "FAIL"
            any_fail = True
            err_msg = install_err or launch_err
            print(f"  -> FAIL install={install_sec:.1f}s launch={launch_sec:.1f}s: {err_msg[:180]}", flush=True)

        results[app_id] = {
            "id": app_id,
            "quirk": quirk,
            "status": status,
            "installSec": round(install_sec, 2),
            "launchSec": round(launch_sec, 2),
            "window": parsed["window"] if parsed else "-",
            "content": parsed["content"] if parsed else "-",
            "surface": parsed["surface"] if parsed else "-",
            "frames": parsed["frames"] if parsed else 0,
            "colors": parsed["colors"] if parsed else 0,
            "spread": parsed["spread"] if parsed else 0,
            "nonBg": parsed["nonBg"] if parsed else 0,
            "freeMb": free_mb,
            "screenshot": shot_host_path,
            "error": err_msg,
            "log": log_path,
        }
        save_report()

        if not skip_install and archive_url:
            print(f"  -> pruning archive app {app_id} to free /data", flush=True)
            run_guest(
                f"rm -rf -- {shlex.quote('/opt/caracal/' + app_id)} {shlex.quote('/opt/caracal/' + app_id + '.tmp')} "
                f"{shlex.quote('/usr/local/bin/' + bin_name)}",
                timeout=120,
            )
        elif not skip_install and app_id not in KEEP_IDS and 0 <= free_mb < prune_below_mb:
            if npm_pkg:
                print(f"  -> free {free_mb}MB < {prune_below_mb}MB; pruning npm {app_id}", flush=True)
                run_guest(f"/usr/bin/npm uninstall -g --prefix /usr/local -- {shlex.quote(npm_pkg_name)}", timeout=180)
            else:
                prune_pkgs = " ".join(shlex.quote(p) for p in pkgs)
                print(f"  -> free {free_mb}MB < {prune_below_mb}MB; pruning {app_id}", flush=True)
                run_guest(f"apt-get purge -y {prune_pkgs} && apt-get autoremove --purge -y && apt-get clean", timeout=300)

    save_report()
    print(f"\nReport written to {report_json} and {report_md}", flush=True)
    sys.exit(1 if any_fail else 0)
finally:
    stop_keepalive.set()
    if adb_proxy and proxy_server is not None:
        subprocess.run(
            ["adb", "-s", serial, "reverse", "--remove", f"tcp:{PROXY_PORT}"],
            capture_output=True,
            timeout=10,
        )
        proxy_server.shutdown()
        proxy_server.server_close()
PY