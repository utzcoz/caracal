#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
HOST_OS="$(uname -s)"
case "${HOST_OS}" in
  Darwin)
    NDK_HOST_TAG="darwin-x86_64"
    DEFAULT_SDK_ROOT="${HOME}/Library/Android/sdk"
    ;;
  *)
    NDK_HOST_TAG="linux-x86_64"
    DEFAULT_SDK_ROOT="${HOME}/Android/Sdk"
    ;;
esac

sort_versions_last() {
  python3 -c '
import re, sys
lines = [l.strip() for l in sys.stdin if l.strip()]
def key(s):
    name = s.rstrip("/").split("/")[-1]
    return [int(p) if p.isdigit() else p for p in re.split(r"(\d+)", name)]
if lines:
    print(max(lines, key=key))
' 2>/dev/null || sort | tail -n 1
}

check_no_dt_needed() {
  local elf="$1"
  local extra_bin="${2:-}"
  local reader=""
  if command -v readelf >/dev/null 2>&1; then
    reader="readelf"
  elif [[ -n "${extra_bin}" && -x "${extra_bin}/llvm-readelf" ]]; then
    reader="${extra_bin}/llvm-readelf"
  elif command -v llvm-readelf >/dev/null 2>&1; then
    reader="llvm-readelf"
  else
    echo "warning: neither readelf nor llvm-readelf found; skipping DT_NEEDED check for ${elf}" >&2
    return 0
  fi
  if "${reader}" -d "${elf}" | grep -q NEEDED; then
    echo "error: ${elf} has DT_NEEDED entries!" >&2
    exit 1
  fi
}

check_no_libgcc() {
  local elf="$1"
  local extra_bin="${2:-}"
  local reader=""
  if command -v aarch64-linux-gnu-readelf >/dev/null 2>&1; then
    reader="aarch64-linux-gnu-readelf"
  elif command -v readelf >/dev/null 2>&1; then
    reader="readelf"
  elif [[ -n "${extra_bin}" && -x "${extra_bin}/llvm-readelf" ]]; then
    reader="${extra_bin}/llvm-readelf"
  elif command -v llvm-readelf >/dev/null 2>&1; then
    reader="llvm-readelf"
  else
    echo "warning: no readelf found; skipping libgcc_s check for ${elf}" >&2
    return 0
  fi
  if "${reader}" -d "${elf}" | grep -q 'libgcc_s\.so'; then
    echo "error: ${elf} unexpectedly links libgcc_s!" >&2
    exit 1
  fi
  local size_bytes
  size_bytes="$(wc -c < "${elf}" | tr -d ' ')"
  if [[ "${size_bytes}" -ge 131072 ]]; then
    echo "error: ${elf} is ${size_bytes} bytes (expected < 131072 bytes for no_std shim)!" >&2
    exit 1
  fi
}

check_no_c_wayland_deps() {
  local elf="$1"
  local reader=""
  if command -v aarch64-linux-gnu-readelf >/dev/null 2>&1; then
    reader="aarch64-linux-gnu-readelf"
  elif command -v llvm-readelf >/dev/null 2>&1; then
    reader="llvm-readelf"
  elif command -v readelf >/dev/null 2>&1; then
    reader="readelf"
  else
    return 0
  fi
  if "${reader}" -d "${elf}" | grep -qE 'libwayland|libpixman|libffi'; then
    echo "error: ${elf} unexpectedly links C Wayland/pixman/ffi library!" >&2
    exit 1
  fi
}

resolve_ndk() {
  local sdk_root="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-${DEFAULT_SDK_ROOT}}}"
  local candidates=(
    "${ANDROID_NDK_HOME:-}"
    "${ANDROID_NDK_ROOT:-}"
    "${sdk_root}/ndk/28.2.13676358"
  )
  local c
  for c in "${candidates[@]}"; do
    if [[ -n "${c}" && -d "${c}/toolchains/llvm/prebuilt/${NDK_HOST_TAG}/bin" ]]; then
      echo "${c}"
      return 0
    fi
  done
  if [[ -d "${sdk_root}/ndk" ]]; then
    local newest
    newest="$(find "${sdk_root}/ndk" -mindepth 1 -maxdepth 1 -type d | sort_versions_last || true)"
    if [[ -n "${newest}" && -d "${newest}/toolchains/llvm/prebuilt/${NDK_HOST_TAG}/bin" ]]; then
      echo "${newest}"
      return 0
    fi
  fi
  echo "${sdk_root}/ndk/28.2.13676358"
}
NDK="$(resolve_ndk)"
API=34
MODE="${1:---host}"

build_host_via_docker() {
  local image="${CARACAL_HOST_DOCKER_IMAGE:-rust:1-bookworm}"
  if ! command -v docker >/dev/null 2>&1; then
    echo "error: Linux --host binaries cannot be compiled natively on ${HOST_OS} and docker is not installed." >&2
    echo "       Install Docker Desktop or run './scripts/build-native.sh --android' (native on macOS)." >&2
    exit 1
  fi
  echo "[host] ${HOST_OS} detected; building Linux host binaries in Docker (${image})..."
  docker run --rm \
    -v "${ROOT}:/src" \
    -w /src \
    -e CARGO_TARGET_DIR=/tmp/caracal-host-target \
    "${image}" \
    bash -lc '
      set -euo pipefail
      cargo build --release --workspace --exclude caracal-host --exclude caracal-shim
      cargo build --release -p caracal-shim --bins
      RUSTFLAGS="-C link-arg=-Wl,--as-needed" cargo build --release -p caracal-shim --lib
      out=/src/build/host
      mkdir -p "${out}"
      for pair in \
        "caracal-fuzz-proto:caracal-fuzz-proto" \
        "libcaracal_shim.so:libcaracal_shim.so" \
        "test_shim:test_shim" \
        "test_compat:test_compat" \
        "test_v4l2_bridge:test_v4l2_bridge" \
        "caracal-loader:libcaracal_loader.so" \
        "caracal-tracebox:libcaracal_tracebox.so" \
        "caracal-compositor:caracal-compositor" \
        "caracal-audio-fwd:caracal-audio-fwd" \
        "caracal-xdg-portal:caracal-xdg-portal" \
        "test_wl_client:test_wl_client" \
        "test_compositor_host:test_compositor_host" \
        "test_gpu_host:test_gpu_host" \
        "caracal-gpu-probe:caracal-gpu-probe" \
        "caracal-avf-agent:caracal-avf-agent"; do
        src="${pair%%:*}"
        dst="${pair##*:}"
        cp "/tmp/caracal-host-target/release/${src}" "${out}/${dst}"
      done
    '
  check_no_dt_needed "${ROOT}/build/host/libcaracal_loader.so" "${NDK}/toolchains/llvm/prebuilt/${NDK_HOST_TAG}/bin"
  echo "[host] OK -> ${ROOT}/build/host"
}

build_host() {
  if [[ "${HOST_OS}" == "Darwin" ]]; then
    build_host_via_docker
    return 0
  fi

  local out="${ROOT}/build/host"
  mkdir -p "${out}"

  echo "[host] building pure-Rust workspace (release)..."
  (
    cd "${ROOT}"
    cargo build --release --workspace --exclude caracal-host --exclude caracal-shim
    cargo build --release -p caracal-shim --bins
    RUSTFLAGS="-C link-arg=-Wl,--as-needed" cargo build --release -p caracal-shim --lib
  )

  cp "${ROOT}/target/release/caracal-fuzz-proto" "${out}/caracal-fuzz-proto"
  cp "${ROOT}/target/release/libcaracal_shim.so" "${out}/libcaracal_shim.so"
  cp "${ROOT}/target/release/test_shim" "${out}/test_shim"
  cp "${ROOT}/target/release/test_compat" "${out}/test_compat"
  cp "${ROOT}/target/release/test_v4l2_bridge" "${out}/test_v4l2_bridge"
  cp "${ROOT}/target/release/caracal-loader" "${out}/libcaracal_loader.so"
  cp "${ROOT}/target/release/caracal-tracebox" "${out}/libcaracal_tracebox.so"
  cp "${ROOT}/target/release/caracal-compositor" "${out}/caracal-compositor"
  cp "${ROOT}/target/release/caracal-audio-fwd" "${out}/caracal-audio-fwd"
  cp "${ROOT}/target/release/caracal-xdg-portal" "${out}/caracal-xdg-portal"
  cp "${ROOT}/target/release/test_wl_client" "${out}/test_wl_client"
  cp "${ROOT}/target/release/test_compositor_host" "${out}/test_compositor_host"
  cp "${ROOT}/target/release/test_gpu_host" "${out}/test_gpu_host"
  cp "${ROOT}/target/release/caracal-gpu-probe" "${out}/caracal-gpu-probe"
  cp "${ROOT}/target/release/caracal-avf-agent" "${out}/caracal-avf-agent"

  check_no_dt_needed "${out}/libcaracal_loader.so"
  check_no_libgcc "${out}/libcaracal_shim.so"

  # Stage amd64 guest binaries for APK asset bundling (from-zero self-contained install).
  local stage="${ROOT}/build/guest/amd64"
  rm -rf "${stage}"
  mkdir -p "${stage}/usr/local/lib" "${stage}/usr/local/bin"
  cp "${out}/libcaracal_shim.so" "${stage}/usr/local/lib/libcaracal_shim.so"
  chmod 755 "${stage}/usr/local/lib/libcaracal_shim.so"
  for b in test_shim test_compat test_v4l2_bridge caracal-compositor caracal-audio-fwd caracal-xdg-portal test_wl_client caracal-gpu-probe caracal-avf-agent; do
    cp "${out}/${b}" "${stage}/usr/local/bin/${b}"
    chmod 755 "${stage}/usr/local/bin/${b}"
  done

  echo "[host] OK -> ${out}"
  ls -lh "${out}"
}

build_android() {
  local bin="${NDK}/toolchains/llvm/prebuilt/${NDK_HOST_TAG}/bin"
  if [[ ! -d "${bin}" ]]; then
    echo "error: NDK toolchain not found at ${bin}" >&2
    exit 1
  fi

  export CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER="${bin}/x86_64-linux-android${API}-clang"
  export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="${bin}/aarch64-linux-android${API}-clang"
  export RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384"

  for target_pair in "x86_64:x86_64-linux-android" "arm64-v8a:aarch64-linux-android"; do
    local abi="${target_pair%%:*}"
    local triple="${target_pair##*:}"
    local out="${ROOT}/android/app/src/main/jniLibs/${abi}"
    mkdir -p "${out}"

    echo "[android:${abi}] building Rust loader, tracebox, host, and gpu..."
    (
      cd "${ROOT}"
      cargo build --release --target "${triple}" -p caracal-loader -p caracal-tracebox -p caracal-host -p caracal-gpu
    )

    cp "${ROOT}/target/${triple}/release/caracal-loader" "${out}/libcaracal_loader.so"
    cp "${ROOT}/target/${triple}/release/caracal-tracebox" "${out}/libcaracal_tracebox.so"
    cp "${ROOT}/target/${triple}/release/libcaracal_host.so" "${out}/libcaracal_host.so"
    cp "${ROOT}/target/${triple}/release/libcaracal_gpu.so" "${out}/libcaracal_gpu.so"

    check_no_dt_needed "${out}/libcaracal_loader.so"
  check_no_libgcc "${out}/libcaracal_shim.so" "${bin}"

    echo "[android:${abi}] OK:"
    ls -lh "${out}"/libcaracal_*.so
  done
}

build_guest_arm64() {
  local triple="aarch64-unknown-linux-gnu"
  if ! command -v aarch64-linux-gnu-gcc >/dev/null 2>&1; then
    echo "error: aarch64-linux-gnu-gcc not found (install gcc-aarch64-linux-gnu libc6-dev-arm64-cross)" >&2
    exit 1
  fi

  local out="${ROOT}/target/${triple}/release"
  echo "[guest:arm64] cross-compiling caracal-shim, caracal-compositor, and caracal-gpu..."
  (
    cd "${ROOT}"
    CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
      cargo build --release --target "${triple}" -p caracal-compositor -p caracal-gpu -p caracal-avf-agent
    CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
      cargo build --release --target "${triple}" -p caracal-shim --bins
    CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
      RUSTFLAGS="-C link-arg=-Wl,--as-needed" \
      cargo build --release --target "${triple}" -p caracal-shim --lib
  )

  local bins=(
    test_shim
    test_compat
    test_v4l2_bridge
    caracal-compositor
    caracal-audio-fwd
    caracal-xdg-portal
    test_wl_client
    caracal-gpu-probe
    caracal-avf-agent
  )

  for b in caracal-compositor test_wl_client caracal-audio-fwd caracal-xdg-portal; do
    check_no_c_wayland_deps "${out}/${b}"
  done
  check_no_libgcc "${out}/libcaracal_shim.so"

  local stage="${ROOT}/build/guest/arm64"
  rm -rf "${stage}"
  mkdir -p "${stage}/usr/local/lib" "${stage}/usr/local/bin"
  cp "${out}/libcaracal_shim.so" "${stage}/usr/local/lib/libcaracal_shim.so"
  chmod 755 "${stage}/usr/local/lib/libcaracal_shim.so"
  for b in "${bins[@]}"; do
    cp "${out}/${b}" "${stage}/usr/local/bin/${b}"
    chmod 755 "${stage}/usr/local/bin/${b}"
  done

  echo "[guest:arm64] OK -> ${stage}"
  ls -lh "${stage}/usr/local/lib/libcaracal_shim.so" "${stage}/usr/local/bin/"
}

case "${MODE}" in
  --host) build_host ;;
  --guest-arm64) build_guest_arm64 ;;
  --android) build_android ;;
  --all) build_host; build_android ;;
  *) echo "usage: $0 [--host|--guest-arm64|--android|--all]" >&2; exit 2 ;;
esac
