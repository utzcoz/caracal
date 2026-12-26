#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
resolve_ndk() {
  local sdk_root="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-/home/dev/Android/Sdk}}"
  local candidates=(
    "${ANDROID_NDK_HOME:-}"
    "${ANDROID_NDK_ROOT:-}"
    "${sdk_root}/ndk/28.2.13676358"
  )
  local c
  for c in "${candidates[@]}"; do
    if [[ -n "${c}" && -d "${c}/toolchains/llvm/prebuilt/linux-x86_64/bin" ]]; then
      echo "${c}"
      return 0
    fi
  done
  if [[ -d "${sdk_root}/ndk" ]]; then
    local newest
    newest="$(find "${sdk_root}/ndk" -mindepth 1 -maxdepth 1 -type d | sort -V | tail -n 1 || true)"
    if [[ -n "${newest}" && -d "${newest}/toolchains/llvm/prebuilt/linux-x86_64/bin" ]]; then
      echo "${newest}"
      return 0
    fi
  fi
  echo "${sdk_root}/ndk/28.2.13676358"
}
NDK="$(resolve_ndk)"
API=34
MODE="${1:---host}"

build_host() {
  local out="${ROOT}/build/host"
  mkdir -p "${out}"

  echo "[host] building pure-Rust workspace (release)..."
  (
    cd "${ROOT}"
    cargo build --release --workspace --exclude caracal-host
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
  cp "${ROOT}/target/release/test_wl_client" "${out}/test_wl_client"
  cp "${ROOT}/target/release/test_compositor_host" "${out}/test_compositor_host"
  cp "${ROOT}/target/release/test_gpu_host" "${out}/test_gpu_host"
  cp "${ROOT}/target/release/caracal-gpu-probe" "${out}/caracal-gpu-probe"

  if readelf -d "${out}/libcaracal_loader.so" | grep -q NEEDED; then
    echo "error: host libcaracal_loader.so has DT_NEEDED entries!" >&2
    exit 1
  fi

  # Stage amd64 guest binaries for APK asset bundling (from-zero self-contained install).
  local stage="${ROOT}/build/guest/amd64"
  rm -rf "${stage}"
  mkdir -p "${stage}/usr/local/lib" "${stage}/usr/local/bin"
  cp "${out}/libcaracal_shim.so" "${stage}/usr/local/lib/libcaracal_shim.so"
  chmod 755 "${stage}/usr/local/lib/libcaracal_shim.so"
  for b in test_shim test_compat test_v4l2_bridge caracal-compositor caracal-audio-fwd test_wl_client caracal-gpu-probe; do
    cp "${out}/${b}" "${stage}/usr/local/bin/${b}"
    chmod 755 "${stage}/usr/local/bin/${b}"
  done

  echo "[host] OK -> ${out}"
  ls -lh "${out}"
}

build_android() {
  local bin="${NDK}/toolchains/llvm/prebuilt/linux-x86_64/bin"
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

    if readelf -d "${out}/libcaracal_loader.so" | grep -q NEEDED; then
      echo "error: libcaracal_loader.so (${abi}) has DT_NEEDED entries!" >&2
      exit 1
    fi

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
      cargo build --release --target "${triple}" -p caracal-shim -p caracal-compositor -p caracal-gpu
  )

  local bins=(
    test_shim
    test_compat
    test_v4l2_bridge
    caracal-compositor
    caracal-audio-fwd
    test_wl_client
    caracal-gpu-probe
  )

  if command -v aarch64-linux-gnu-readelf >/dev/null 2>&1; then
    for b in caracal-compositor test_wl_client caracal-audio-fwd; do
      if aarch64-linux-gnu-readelf -d "${out}/${b}" | grep -qE 'libwayland|libpixman|libffi'; then
        echo "error: ${b} unexpectedly links C Wayland/pixman/ffi library!" >&2
        exit 1
      fi
    done
  fi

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
