#!/usr/bin/env bash
set -euo pipefail

# Validates Caracal's Vulkan 3D executor, Venus vtest server, virglrenderer binaries,
# bundled Mesa pack, kernel page size (4 KB / 16 KB), and SELinux audit status over ADB.
#
# Safety guarantees:
#   - Never reboots or roots the device.
#   - Never accesses personal data or modifies settings outside Caracal's scope.
#   - Cleans up /data/local/tmp/caracal-* temporary files on exit.
#
# Usage:
#   scripts/test-gpu-venus-device.sh [--apk <path>] [--skip-install] <adb-serial>

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP_PKG="dev.caracal.app"
APK_PATH=""
SKIP_INSTALL=0
SERIAL="${ANDROID_SERIAL:-}"
LOG_TIMEOUT_SECS="${LOG_TIMEOUT_SECS:-45}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --apk)
      APK_PATH="${2:-}"
      shift 2
      ;;
    --skip-install)
      SKIP_INSTALL=1
      shift
      ;;
    -h|--help)
      sed -n '3,14p' "$0"
      exit 0
      ;;
    *)
      SERIAL="$1"
      shift
      ;;
  esac
done

if [[ -z "${SERIAL}" ]]; then
  echo "usage: $0 [--apk <path>] [--skip-install] <adb-serial> (or set ANDROID_SERIAL)" >&2
  exit 2
fi

if [[ "$(adb -s "${SERIAL}" get-state 2>/dev/null || true)" != "device" ]]; then
  echo "error: device '${SERIAL}' is not online in 'device' state" >&2
  exit 1
fi

cleanup() {
  adb -s "${SERIAL}" shell "am force-stop ${APP_PKG}" >/dev/null 2>&1 || true
  adb -s "${SERIAL}" shell "rm -rf /data/local/tmp/caracal-*" >/dev/null 2>&1 || true
}
trap cleanup EXIT

DEVICE_ABI="$(adb -s "${SERIAL}" shell getprop ro.product.cpu.abi | tr -d '\r')"
ANDROID_REL="$(adb -s "${SERIAL}" shell getprop ro.build.version.release | tr -d '\r')"
ANDROID_SDK="$(adb -s "${SERIAL}" shell getprop ro.build.version.sdk | tr -d '\r')"
PAGE_SIZE="$(adb -s "${SERIAL}" shell getconf PAGESIZE | tr -d '\r')"

case "${DEVICE_ABI}" in
  arm64-v8a) MESA_ARCH="arm64" ;;
  x86_64) MESA_ARCH="amd64" ;;
  *) MESA_ARCH="${DEVICE_ABI}" ;;
esac

echo "=== Device Info ==="
echo "serial=${SERIAL} abi=${DEVICE_ABI} android=${ANDROID_REL} (API ${ANDROID_SDK}) page_size=${PAGE_SIZE}"
if [[ "${PAGE_SIZE}" -ge 16384 ]]; then
  echo "kernel_page_mode=16KB+"
else
  echo "kernel_page_mode=4KB"
fi

if [[ "${SKIP_INSTALL}" -eq 0 && -n "${APK_PATH}" ]]; then
  if [[ ! -f "${APK_PATH}" ]]; then
    echo "error: APK not found: ${APK_PATH}" >&2
    exit 1
  fi
  echo "=== Installing APK (--no-streaming) ==="
  adb -s "${SERIAL}" install -r --no-streaming "${APK_PATH}"
fi

echo "=== Checking Installed APK Libraries and Bundled Mesa Pack ==="
INSPECT_APK="${APK_PATH}"
if [[ -z "${INSPECT_APK}" ]]; then
  REMOTE_APK="$(adb -s "${SERIAL}" shell pm path "${APP_PKG}" | sed -n 's/^package://p' | head -n 1 | tr -d '\r')"
  if [[ -z "${REMOTE_APK}" ]]; then
    echo "error: ${APP_PKG} is not installed (pass --apk <path>)" >&2
    exit 1
  fi
  echo "remote_apk=${REMOTE_APK}"
  APK_LIST="$(adb -s "${SERIAL}" shell unzip -l "${REMOTE_APK}" 2>/dev/null || true)"
  if [[ -z "${APK_LIST}" ]]; then
    TMP_APK="$(mktemp --suffix=.apk)"
    adb -s "${SERIAL}" pull "${REMOTE_APK}" "${TMP_APK}" >/dev/null
    APK_LIST="$(python3 -m zipfile -l "${TMP_APK}")"
    rm -f "${TMP_APK}"
  fi
else
  APK_LIST="$(python3 -m zipfile -l "${INSPECT_APK}")"
fi

if ! grep -q "lib/${DEVICE_ABI}/libcaracal_gpu.so" <<<"${APK_LIST}"; then
  echo "error: missing lib/${DEVICE_ABI}/libcaracal_gpu.so in APK" >&2
  exit 1
fi
echo "libcaracal_gpu.so=present"

for vlib in libcaracal_virgl_server.so libcaracal_virgl_render_server.so; do
  if grep -q "lib/${DEVICE_ABI}/${vlib}" <<<"${APK_LIST}"; then
    echo "${vlib}=present"
  else
    echo "${vlib}=absent"
  fi
done

if grep -q "assets/mesa/${MESA_ARCH}/mesa-pack.tgz" <<<"${APK_LIST}"; then
  echo "mesa_pack=bundled (assets/mesa/${MESA_ARCH}/mesa-pack.tgz)"
else
  echo "mesa_pack=download-only (not bundled in APK)"
fi

echo "=== Launching :gpu Diagnostics Check ==="
adb -s "${SERIAL}" shell "am force-stop ${APP_PKG}" >/dev/null 2>&1 || true
sleep 1
adb -s "${SERIAL}" logcat -c
adb -s "${SERIAL}" shell am start -S -W -f 0x10008000 \
  -n "${APP_PKG}/dev.caracal.app.MainActivity" \
  --ez autostart_gpu_test true >/dev/null

LOGS=""
DEADLINE=$(( $(date +%s) + LOG_TIMEOUT_SECS ))
while [[ $(date +%s) -lt ${DEADLINE} ]]; do
  LOGS="$(adb -s "${SERIAL}" logcat -d -s Caracal:* || true)"
  if grep -q "CARACAL_GPU_FAIL" <<<"${LOGS}"; then
    echo "${LOGS}" | grep -E "GpuSlots:|CARACAL_GPU" || true
    echo "error: :gpu diagnostics check reported CARACAL_GPU_FAIL" >&2
    exit 1
  fi
  if grep -q "CARACAL_GPU_PASS" <<<"${LOGS}"; then
    break
  fi
  sleep 1
done

if ! grep -q "CARACAL_GPU_PASS" <<<"${LOGS}"; then
  echo "error: timed out waiting for CARACAL_GPU_PASS in logcat (${LOG_TIMEOUT_SECS}s)" >&2
  echo "note: debug autostart requires a debuggable APK built with BuildConfig.DEBUG=true" >&2
  exit 1
fi

SUMMARY_LINE="$(grep -m 1 "GpuSlots:.*execbuffer=" <<<"${LOGS}" || true)"
if [[ -z "${SUMMARY_LINE}" ]]; then
  echo "error: CARACAL_GPU_PASS logged without GpuSlots summary line" >&2
  exit 1
fi

echo "gpu_summary=${SUMMARY_LINE}"
if ! grep -q "execbuffer=vk_3d+ahb_sync" <<<"${SUMMARY_LINE}"; then
  echo "error: expected execbuffer=vk_3d+ahb_sync in :gpu summary" >&2
  exit 1
fi

if grep -q "venus_vtest=ready" <<<"${SUMMARY_LINE}"; then
  echo "venus_vtest=ready"
elif grep -q "venus_vtest=unavailable" <<<"${SUMMARY_LINE}"; then
  echo "venus_vtest=unavailable"
else
  echo "venus_vtest=not_reported"
fi

echo "=== Auditing SELinux AVC Denials for Caracal ==="
# Filter only the known benign Android 17 linker64 shell_test_data_file denial.
DENIALS="$(
  adb -s "${SERIAL}" logcat -d \
    | grep "avc: denied" \
    | grep -i "caracal" \
    | grep -v "tcontext=u:object_r:shell_test_data_file:s0" \
    || true
)"
if [[ -n "${DENIALS}" ]]; then
  echo "error: unexpected Caracal SELinux AVC denials detected:" >&2
  echo "${DENIALS}" >&2
  exit 1
fi
echo "selinux_avc_caracal=clean"

echo "=== GPU/VENUS DEVICE CHECK PASS (${SERIAL}) ==="
