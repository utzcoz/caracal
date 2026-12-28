#!/usr/bin/env bash
set -euo pipefail

# Runs caracal-gpu-probe --bench-frames on a connected Android device/emulator
# against the live Caracal host gpu.sock bridge and prints CARACAL_GPU_BENCH metrics.
#
# Usage:
#   scripts/bench-gpu-device.sh [options]
#
# Options:
#   --serial <adb-serial>   ADB device serial (or ANDROID_SERIAL env var)
#   --pkg <android-pkg>     Android package name (default: dev.caracal.app.play)
#   --frames <N>            Number of frames to benchmark (default: 60)
#   --width <W>             Frame width in pixels (default: 1280)
#   --height <H>            Frame height in pixels (default: 720)
#   -h, --help              Show this help

SERIAL="${ANDROID_SERIAL:-}"
APP_PKG="dev.caracal.app.play"
FRAMES=60
WIDTH=1280
HEIGHT=720

while [[ $# -gt 0 ]]; do
  case "$1" in
    --serial) SERIAL="$2"; shift 2 ;;
    --pkg) APP_PKG="$2"; shift 2 ;;
    --frames) FRAMES="$2"; shift 2 ;;
    --width) WIDTH="$2"; shift 2 ;;
    --height) HEIGHT="$2"; shift 2 ;;
    -h|--help) sed -n '3,16p' "$0"; exit 0 ;;
    *) echo "error: unknown option: $1" >&2; exit 2 ;;
  esac
done

if [[ -z "${SERIAL}" ]]; then
  SERIAL="$(adb devices | awk 'NR>1 && $2=="device" {print $1; exit}')"
fi
if [[ -z "${SERIAL}" ]]; then
  echo "error: no online adb device found; pass --serial <adb-serial>" >&2
  exit 2
fi

ABI="$(adb -s "${SERIAL}" shell getprop ro.product.cpu.abi | tr -d '\r\n')"
case "${ABI}" in
  x86_64) LIB_ARCH="x86_64" ;;
  arm64-v8a) LIB_ARCH="arm64" ;;
  *) echo "error: unsupported device ABI '${ABI}'" >&2; exit 1 ;;
esac

APK_PATH="$(adb -s "${SERIAL}" shell pm path "${APP_PKG}" | tr -d '\r' | sed 's/^package://' | head -n 1)"
if [[ -z "${APK_PATH}" ]]; then
  echo "error: package '${APP_PKG}' is not installed on ${SERIAL}" >&2
  exit 1
fi
NATIVE_LIB_DIR="$(dirname "${APK_PATH}")/lib/${LIB_ARCH}"

if ! adb -s "${SERIAL}" shell "run-as ${APP_PKG} test -S files/run/caps/gpu.sock" >/dev/null 2>&1; then
  echo "Starting ${APP_PKG}/dev.caracal.app.MainActivity to bring up gpu.sock..."
  adb -s "${SERIAL}" shell "am start -W -n ${APP_PKG}/dev.caracal.app.MainActivity" >/dev/null
  sleep 3
fi

OUTPUT="$(adb -s "${SERIAL}" shell "run-as ${APP_PKG} sh -c '
  APP_FILES=\"\$(pwd)/files\"
  ROOTFS=\"\${APP_FILES}/rootfs\"
  CAPS=\"\${APP_FILES}/run/caps\"
  \"${NATIVE_LIB_DIR}/libcaracal_tracebox.so\" \
    --rootfs \"\${ROOTFS}\" \
    --bind \"\${CAPS}:/run/caracal-host/caps\" \
    --loader \"${NATIVE_LIB_DIR}/libcaracal_loader.so\" \
    -- /usr/local/bin/caracal-gpu-probe --bench-frames ${FRAMES} --width ${WIDTH} --height ${HEIGHT}
'" | tr -d '\r')"

echo "${OUTPUT}"
if ! grep -q '^CARACAL_GPU_BENCH ' <<<"${OUTPUT}"; then
  echo "error: CARACAL_GPU_BENCH output line not found" >&2
  exit 1
fi
