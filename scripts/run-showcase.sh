#!/usr/bin/env bash
set -euo pipefail

# Runs Caracal's all-in-one Full Core Showcase using the normal final APK (no
# androidTest APK required). Exercises:
#   [1/6] Guest runtime, Debian 13 rootfs, fake-root, SysV IPC, and PTY
#   [2/6] Isolated :gpu Vulkan/AHardwareBuffer service and :slot_0..15 processes
#   [3/6] Host bridges (DocumentsProvider, late-bind, V4L2, KeyStore, catalog)
#   [4/6] Pluggable backends and 0700/0600 socket security
#   [5/6] Simulated private external VirtualDisplay render capture
#         (app-only PNG — never mirrors display 0 or captures the launcher)
#   [6/6] Live Wayland compositor and window presentation
#
# Usage:
#   scripts/run-showcase.sh [--reuse-rootfs] [--out-dir <dir>] <adb-serial>
#
# Tip: To record a demo video during the run, start your screen recorder
# before invoking this script (or tap "Run Full Core Showcase" inside the app).

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
REUSE_ROOTFS=0
OUT_DIR="/tmp/caracal-showcase-output"
SERIAL="${ANDROID_SERIAL:-}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --reuse-rootfs)
      REUSE_ROOTFS=1
      shift
      ;;
    --out-dir)
      OUT_DIR="${2:-}"
      shift 2
      ;;
    -h|--help)
      sed -n '3,19p' "$0"
      exit 0
      ;;
    *)
      SERIAL="$1"
      shift
      ;;
  esac
done

PKG="dev.caracal.app"
ASSEMBLE_TASK="assembleDebug"

if [[ -z "${SERIAL}" ]]; then
  echo "usage: $0 [--reuse-rootfs] [--out-dir <dir>] <adb-serial>" >&2
  exit 2
fi

if [[ "$(adb -s "${SERIAL}" get-state 2>/dev/null || true)" != "device" ]]; then
  echo "error: device '${SERIAL}' is not online in 'device' state" >&2
  exit 1
fi

TMP_STAGE="/data/local/tmp/caracal-showcase-rootfs.tar.gz"
TMP_APK="/data/local/tmp/caracal-install.apk"
cleanup() {
  adb -s "${SERIAL}" shell "rm -f ${TMP_STAGE} ${TMP_APK}" >/dev/null 2>&1 || true
}
trap cleanup EXIT

adb_install() {
  local apk="$1"
  if ! adb -s "${SERIAL}" install -r --no-streaming "${apk}"; then
    echo "warn: retrying install via push + pm install for ${apk}..." >&2
    adb -s "${SERIAL}" wait-for-device
    adb -s "${SERIAL}" push "${apk}" "${TMP_APK}"
    local pm_out
    pm_out="$(adb -s "${SERIAL}" shell "pm install -r ${TMP_APK}" | tr -d '\r')"
    adb -s "${SERIAL}" shell "rm -f ${TMP_APK}" >/dev/null 2>&1 || true
    echo "${pm_out}"
    if ! grep -q "Success" <<<"${pm_out}"; then
      echo "error: pm install failed for ${apk}" >&2
      exit 1
    fi
  fi
}

ABI="$(adb -s "${SERIAL}" shell getprop ro.product.cpu.abi | tr -d '\r\n')"
APK_ABI="${ROOT}/android/app/build/outputs/apk/debug/app-${ABI}-debug.apk"
if [[ -f "${APK_ABI}" ]]; then
  APK="${APK_ABI}"
else
  APK="${ROOT}/android/app/build/outputs/apk/debug/app-universal-debug.apk"
fi
if [[ ! -f "${APK}" ]]; then
  echo "error: missing APK ${APK}; build with gradle :app:${ASSEMBLE_TASK}" >&2
  exit 1
fi
case "${ABI}" in
  arm64-v8a)
    BUNDLE_TAR="${CARACAL_ARM64_BUNDLE_TAR:-/tmp/caracal-arm64-rootfs-bundle.tar.gz}"
    ;;
  x86_64)
    BUNDLE_TAR="${CARACAL_X86_64_BUNDLE_TAR:-/tmp/caracal-test-rootfs-bundle.tar.gz}"
    ;;
  *)
    echo "error: unsupported device ABI '${ABI}'" >&2
    exit 1
    ;;
esac

echo "=== Showcase target: ${SERIAL} (abi=${ABI}) ==="
adb_install "${APK}"

if [[ "${REUSE_ROOTFS}" -eq 1 ]] && adb -s "${SERIAL}" shell "run-as ${PKG} test -f files/rootfs/etc/debian_version" >/dev/null 2>&1; then
  echo "Reusing existing extracted Debian 13 rootfs in ${PKG}/files/rootfs"
else
  if [[ ! -f "${BUNDLE_TAR}" ]]; then
    echo "error: missing rootfs bundle ${BUNDLE_TAR} (run build-guest-arm64.sh or test-local.sh)" >&2
    exit 1
  fi
  adb -s "${SERIAL}" push "${BUNDLE_TAR}" "${TMP_STAGE}"
  adb -s "${SERIAL}" shell "run-as ${PKG} sh -c 'mkdir -p files && rm -rf files/rootfs files/rootfs.tar.gz && cat ${TMP_STAGE} > files/rootfs.tar.gz' && rm -f ${TMP_STAGE}"
fi

adb -s "${SERIAL}" shell "am force-stop ${PKG}"
sleep 1
adb -s "${SERIAL}" logcat -c
adb -s "${SERIAL}" shell "am start -S -W -f 0x10008000 -n ${PKG}/dev.caracal.app.MainActivity --ez autostart_showcase_test true" >/dev/null

TIMEOUT_S=180
ELAPSED=0
LOGS=""
while [[ "${ELAPSED}" -lt "${TIMEOUT_S}" ]]; do
  LOGS="$(adb -s "${SERIAL}" logcat -d -s Caracal:I AndroidRuntime:E)"
  if grep -q "CARACAL_SHOWCASE_PASS" <<<"${LOGS}"; then
    echo "${LOGS}" | grep -E "Caracal" || true
    break
  fi
  if grep -q "CARACAL_SHOWCASE_FAIL" <<<"${LOGS}"; then
    echo "${LOGS}"
    echo "error: showcase reported CARACAL_SHOWCASE_FAIL" >&2
    exit 1
  fi
  sleep 2
  ELAPSED=$((ELAPSED + 2))
done

if ! grep -q "CARACAL_SHOWCASE_PASS" <<<"${LOGS}"; then
  echo "${LOGS}"
  echo "error: showcase timed out after ${TIMEOUT_S}s waiting for CARACAL_SHOWCASE_PASS" >&2
  exit 1
fi

DENIALS="$(adb -s "${SERIAL}" logcat -d | grep -E 'FATAL EXCEPTION|SIGSEGV|SIGABRT|avc:.*dev\.caracal' | grep -v 'tcontext=u:object_r:shell_test_data_file:s0' || true)"
if [[ -n "${DENIALS}" ]]; then
  echo "${DENIALS}"
  echo "error: showcase hit fatal crash or SELinux denial" >&2
  exit 1
fi

mkdir -p "${OUT_DIR}"
CAPTURE_OUT="${OUT_DIR}/external-display-render.png"
adb -s "${SERIAL}" shell "run-as ${PKG} cat files/captures/external-display-render.png" > "${CAPTURE_OUT}"
if [[ ! -s "${CAPTURE_OUT}" ]]; then
  echo "error: failed to pull app-only capture ${CAPTURE_OUT}" >&2
  exit 1
fi

adb -s "${SERIAL}" shell "run-as ${PKG} rm -f files/rootfs.tar.gz"
echo "=== App-only external display capture saved to: ${CAPTURE_OUT} ==="
ls -lh "${CAPTURE_OUT}"
echo "=== FULL CORE SHOWCASE PASSED (${PKG} on ${SERIAL}) ==="
