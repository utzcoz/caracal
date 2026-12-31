#!/usr/bin/env bash
set -euo pipefail

# Runs Caracal's full real-device verification suite over ADB:
#   1. Runs scripts/run-showcase.sh against the debug APK (all 6 core
#      features, including the app-only private VirtualDisplay render capture).
#   2. Runs am instrument against dev.caracal.app.test (runtime & Debian 13
#      guest instrumentation tests).
#
# Safety guarantees:
#   - Never reboots or roots the device.
#   - Never modifies device settings, permissions outside Caracal, or other apps.
#   - Never captures the device launcher or main display.
#
# Usage:
#   scripts/test-device.sh [--reuse-rootfs] <adb-serial>

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
REUSE_ROOTFS=0
SERIAL="${ANDROID_SERIAL:-}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --reuse-rootfs)
      REUSE_ROOTFS=1
      shift
      ;;
    -h|--help)
      sed -n '3,17p' "$0"
      exit 0
      ;;
    *)
      SERIAL="$1"
      shift
      ;;
  esac
done

APP_PKG="dev.caracal.app"

if [[ -z "${SERIAL}" ]]; then
  echo "usage: $0 [--reuse-rootfs] <adb-serial> (or set ANDROID_SERIAL)" >&2
  exit 2
fi

if [[ "$(adb -s "${SERIAL}" get-state 2>/dev/null || true)" != "device" ]]; then
  echo "error: device '${SERIAL}' is not online in 'device' state" >&2
  exit 1
fi

cleanup() {
  adb -s "${SERIAL}" shell "am force-stop ${APP_PKG}" >/dev/null 2>&1 || true
}
trap cleanup EXIT

adb_install() {
  local apk="$1"
  if ! adb -s "${SERIAL}" install -r --no-streaming "${apk}"; then
    echo "warn: retrying install (--no-streaming) for ${apk}..." >&2
    sleep 2
    adb -s "${SERIAL}" install -r --no-streaming "${apk}"
  fi
}

SHOWCASE_ARGS=()
if [[ "${REUSE_ROOTFS}" -eq 1 ]]; then
  SHOWCASE_ARGS+=(--reuse-rootfs)
fi

echo "=== 1. Running final-APK Full Core Showcase (run-showcase.sh) ==="
"${ROOT}/scripts/run-showcase.sh" "${SHOWCASE_ARGS[@]}" "${SERIAL}"

echo "=== 2. Running instrumentation & guest E2E suite (am instrument) ==="
TEST_APK="${ROOT}/android/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk"
if [[ ! -f "${TEST_APK}" ]]; then
  (
    cd "${ROOT}/android"
    gradle :app:assembleDebugAndroidTest --no-daemon
  )
fi
adb_install "${TEST_APK}"
INSTR_OUT="$(adb -s "${SERIAL}" shell am instrument -w dev.caracal.app.test/androidx.test.runner.AndroidJUnitRunner)"
echo "${INSTR_OUT}"
if grep -qE "FAILURES!!!|Process crashed|INSTRUMENTATION_ABORTED" <<<"${INSTR_OUT}"; then
  echo "error: instrumentation suite reported failures" >&2
  exit 1
fi
TEST_COUNT="$(echo "${INSTR_OUT}" | sed -n 's/.*OK (\([0-9][0-9]*\) tests).*/\1/p' | tail -n 1)"
if [[ -z "${TEST_COUNT}" ]] || [[ "${TEST_COUNT}" -lt 17 ]]; then
  echo "error: expected 'OK (<count> tests)' with count >= 17 from instrumentation suite" >&2
  exit 1
fi

echo "=== ALL DEVICE CHECKS PASSED (${SERIAL}) ==="
