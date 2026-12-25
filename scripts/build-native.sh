#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
NDK="${ANDROID_NDK_HOME:-/home/dev/Android/Sdk/ndk/28.2.13676358}"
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

case "${MODE}" in
  --host) build_host ;;
  --android) build_android ;;
  --all) build_host; build_android ;;
  *) echo "usage: $0 [--host|--android|--all]" >&2; exit 2 ;;
esac
