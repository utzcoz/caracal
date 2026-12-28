#!/usr/bin/env bash
set -euo pipefail

# Runs a guest command under caracal-tracebox with --profile-traps on an Android
# device/emulator and prints the ranked syscall hotspot table.
#
# Usage:
#   scripts/profile-tracebox.sh [options] -- <guest cmd> [args...]
#
# Options:
#   --serial <adb-serial>   ADB device serial (or ANDROID_SERIAL env var)
#   --pkg <android-pkg>     Android package name (default: dev.caracal.app.play)
#   -h, --help              Show this help

SERIAL="${ANDROID_SERIAL:-}"
APP_PKG="dev.caracal.app.play"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --serial) SERIAL="$2"; shift 2 ;;
    --pkg) APP_PKG="$2"; shift 2 ;;
    --) shift; break ;;
    -h|--help) sed -n '3,13p' "$0"; exit 0 ;;
    *) echo "error: unknown option: $1 (pass guest command after --)" >&2; exit 2 ;;
  esac
done

if [[ $# -eq 0 ]]; then
  echo "error: missing guest command after --" >&2
  exit 2
fi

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

QUOTED_CMD=""
for arg in "$@"; do
  printf -v q '%q' "${arg}"
  QUOTED_CMD+=" ${q}"
done

adb -s "${SERIAL}" shell "run-as ${APP_PKG} sh -c '
  FILES=\"\$(pwd)/files\"
  PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    \"${NATIVE_LIB_DIR}/libcaracal_tracebox.so\" \
      -r \"\${FILES}/rootfs\" \
      -l \"${NATIVE_LIB_DIR}/libcaracal_loader.so\" \
      -0 --anon-exec --profile-traps \
      --${QUOTED_CMD}
'" 2>&1 | tr -d '\r'
