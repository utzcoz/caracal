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
      cargo build --release -p caracal-shim --bin test_shim --bin test_compat
      RUSTFLAGS="-C link-arg=-Wl,--as-needed" cargo build --release -p caracal-shim --lib
      rustup target add x86_64-unknown-linux-musl
      CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
        RUSTFLAGS="-C linker-flavor=ld.lld -C link-self-contained=yes -C target-feature=+crt-static" \
        cargo build --release --target x86_64-unknown-linux-musl \
          -p caracal-compositor --bin caracal-compositor --bin caracal-audio-fwd --bin caracal-xdg-portal --bin caracal-sudo --bin test_wl_client
      CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
        RUSTFLAGS="-C linker-flavor=ld.lld -C link-self-contained=yes -C target-feature=+crt-static" \
        cargo build --release --target x86_64-unknown-linux-musl \
          -p caracal-gpu --bin caracal-gpu-probe
      CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
        RUSTFLAGS="-C linker-flavor=ld.lld -C link-self-contained=yes -C target-feature=+crt-static" \
        cargo build --release --target x86_64-unknown-linux-musl \
          -p caracal-avf-agent --bin caracal-avf-agent
      CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
        RUSTFLAGS="-C linker-flavor=ld.lld -C link-self-contained=yes -C target-feature=+crt-static" \
        cargo build --release --target x86_64-unknown-linux-musl \
          -p caracal-shim --bin test_v4l2_bridge
      out=/src/build/host
      mkdir -p "${out}"
      for pair in \
        "caracal-fuzz-proto:caracal-fuzz-proto" \
        "libcaracal_shim.so:libcaracal_shim.so" \
        "test_shim:test_shim" \
        "test_compat:test_compat" \
        "caracal-loader:libcaracal_loader.so" \
        "caracal-tracebox:libcaracal_tracebox.so" \
        "test_compositor_host:test_compositor_host" \
        "test_gpu_host:test_gpu_host"; do
        src="${pair%%:*}"
        dst="${pair##*:}"
        cp "/tmp/caracal-host-target/release/${src}" "${out}/${dst}"
      done
      for b in \
        caracal-compositor \
        caracal-audio-fwd \
        caracal-xdg-portal \
        caracal-sudo \
        test_wl_client \
        caracal-gpu-probe \
        caracal-avf-agent \
        test_v4l2_bridge; do
        cp "/tmp/caracal-host-target/x86_64-unknown-linux-musl/release/${b}" "${out}/${b}"
      done
    '
  check_no_dt_needed "${ROOT}/build/host/libcaracal_loader.so" "${NDK}/toolchains/llvm/prebuilt/${NDK_HOST_TAG}/bin"
  check_no_libgcc "${ROOT}/build/host/libcaracal_shim.so" "${NDK}/toolchains/llvm/prebuilt/${NDK_HOST_TAG}/bin"
  for b in caracal-compositor caracal-audio-fwd caracal-xdg-portal caracal-sudo test_wl_client caracal-gpu-probe caracal-avf-agent test_v4l2_bridge; do
    check_no_dt_needed "${ROOT}/build/host/${b}" "${NDK}/toolchains/llvm/prebuilt/${NDK_HOST_TAG}/bin"
  done
  echo "[host] OK -> ${ROOT}/build/host"
}

build_host() {
  if [[ "${HOST_OS}" == "Darwin" ]]; then
    build_host_via_docker
    return 0
  fi

  local out="${ROOT}/build/host"
  mkdir -p "${out}"

  local musl_triple="x86_64-unknown-linux-musl"
  local musl_bins=(
    caracal-compositor
    caracal-audio-fwd
    caracal-xdg-portal
    caracal-sudo
    test_wl_client
    caracal-gpu-probe
    caracal-avf-agent
    test_v4l2_bridge
  )

  echo "[host] building pure-Rust workspace (release gnu + static musl guest helpers)..."
  (
    cd "${ROOT}"
    cargo build --release --workspace --exclude caracal-host --exclude caracal-shim
    cargo build --release -p caracal-shim --bin test_shim --bin test_compat
    RUSTFLAGS="-C link-arg=-Wl,--as-needed" cargo build --release -p caracal-shim --lib
    CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
      RUSTFLAGS="-C linker-flavor=ld.lld -C link-self-contained=yes -C target-feature=+crt-static" \
      cargo build --release --target "${musl_triple}" \
        -p caracal-compositor --bin caracal-compositor --bin caracal-audio-fwd --bin caracal-xdg-portal --bin caracal-sudo --bin test_wl_client
    CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
      RUSTFLAGS="-C linker-flavor=ld.lld -C link-self-contained=yes -C target-feature=+crt-static" \
      cargo build --release --target "${musl_triple}" \
        -p caracal-gpu --bin caracal-gpu-probe
    CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
      RUSTFLAGS="-C linker-flavor=ld.lld -C link-self-contained=yes -C target-feature=+crt-static" \
      cargo build --release --target "${musl_triple}" \
        -p caracal-avf-agent --bin caracal-avf-agent
    CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
      RUSTFLAGS="-C linker-flavor=ld.lld -C link-self-contained=yes -C target-feature=+crt-static" \
      cargo build --release --target "${musl_triple}" \
        -p caracal-shim --bin test_v4l2_bridge
  )

  cp "${ROOT}/target/release/caracal-fuzz-proto" "${out}/caracal-fuzz-proto"
  cp "${ROOT}/target/release/libcaracal_shim.so" "${out}/libcaracal_shim.so"
  cp "${ROOT}/target/release/test_shim" "${out}/test_shim"
  cp "${ROOT}/target/release/test_compat" "${out}/test_compat"
  cp "${ROOT}/target/release/caracal-loader" "${out}/libcaracal_loader.so"
  cp "${ROOT}/target/release/caracal-tracebox" "${out}/libcaracal_tracebox.so"
  cp "${ROOT}/target/release/test_compositor_host" "${out}/test_compositor_host"
  cp "${ROOT}/target/release/test_gpu_host" "${out}/test_gpu_host"
  for b in "${musl_bins[@]}"; do
    cp "${ROOT}/target/${musl_triple}/release/${b}" "${out}/${b}"
  done

  check_no_dt_needed "${out}/libcaracal_loader.so"
  check_no_libgcc "${out}/libcaracal_shim.so"
  for b in "${musl_bins[@]}"; do
    check_no_dt_needed "${out}/${b}"
  done

  # Stage amd64 guest binaries for APK asset bundling (zero LD_PRELOAD injection).
  local stage="${ROOT}/build/guest/amd64"
  rm -rf "${stage}"
  mkdir -p "${stage}/usr/local/bin"
  for b in test_shim test_compat test_v4l2_bridge caracal-compositor caracal-audio-fwd caracal-xdg-portal caracal-sudo test_wl_client caracal-gpu-probe caracal-avf-agent; do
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

    local virgl_target="android-x86_64"
    if [[ "${abi}" == "arm64-v8a" ]]; then
      virgl_target="android-arm64"
    fi
    for virgl_so in libcaracal_virgl_server.so libcaracal_virgl_render_server.so; do
      local virgl_bin="${ROOT}/prebuilts/out/virglrenderer-${virgl_target}/${virgl_so}"
      if [[ -f "${virgl_bin}" ]]; then
        cp -f "${virgl_bin}" "${out}/${virgl_so}"
        chmod 0755 "${out}/${virgl_so}"
        echo "[android:${abi}] staged optional ${virgl_so}"
      fi
    done

    check_no_dt_needed "${out}/libcaracal_loader.so" "${bin}"

    echo "[android:${abi}] OK:"
    ls -lh "${out}"/libcaracal_*.so
  done
}

build_guest_arm64() {
  local triple="aarch64-unknown-linux-gnu"
  local musl_triple="aarch64-unknown-linux-musl"
  local have_gnu_cross=0
  if command -v aarch64-linux-gnu-gcc >/dev/null 2>&1; then
    have_gnu_cross=1
  fi

  local out="${ROOT}/target/${triple}/release"
  local musl_out="${ROOT}/target/${musl_triple}/release"
  local gnu_bins=(
    test_shim
    test_compat
  )
  local musl_bins=(
    caracal-compositor
    caracal-audio-fwd
    caracal-xdg-portal
    caracal-sudo
    test_wl_client
    caracal-gpu-probe
    caracal-avf-agent
    test_v4l2_bridge
  )

  echo "[guest:arm64] cross-compiling standalone guest helpers (static musl)..."
  (
    cd "${ROOT}"
    if [[ "${have_gnu_cross}" -eq 1 ]]; then
      CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
        cargo build --release --target "${triple}" -p caracal-shim --bin test_shim --bin test_compat
    fi
    CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
      RUSTFLAGS="-C linker-flavor=ld.lld -C link-self-contained=yes -C target-feature=+crt-static" \
      cargo build --release --target "${musl_triple}" \
        -p caracal-compositor --bin caracal-compositor --bin caracal-audio-fwd --bin caracal-xdg-portal --bin caracal-sudo --bin test_wl_client
    CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
      RUSTFLAGS="-C linker-flavor=ld.lld -C link-self-contained=yes -C target-feature=+crt-static" \
      cargo build --release --target "${musl_triple}" \
        -p caracal-gpu --bin caracal-gpu-probe
    CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
      RUSTFLAGS="-C linker-flavor=ld.lld -C link-self-contained=yes -C target-feature=+crt-static" \
      cargo build --release --target "${musl_triple}" \
        -p caracal-avf-agent --bin caracal-avf-agent
    CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
      RUSTFLAGS="-C linker-flavor=ld.lld -C link-self-contained=yes -C target-feature=+crt-static" \
      cargo build --release --target "${musl_triple}" \
        -p caracal-shim --bin test_v4l2_bridge
  )

  for b in "${musl_bins[@]}"; do
    check_no_dt_needed "${musl_out}/${b}"
  done

  local stage="${ROOT}/build/guest/arm64"
  rm -rf "${stage}"
  mkdir -p "${stage}/usr/local/bin"
  if [[ "${have_gnu_cross}" -eq 1 ]]; then
    for b in "${gnu_bins[@]}"; do
      cp "${out}/${b}" "${stage}/usr/local/bin/${b}"
      chmod 755 "${stage}/usr/local/bin/${b}"
    done
  fi
  for b in "${musl_bins[@]}"; do
    cp "${musl_out}/${b}" "${stage}/usr/local/bin/${b}"
    chmod 755 "${stage}/usr/local/bin/${b}"
  done

  echo "[guest:arm64] OK -> ${stage}"
  ls -lh "${stage}/usr/local/bin/"
}

case "${MODE}" in
  --host) build_host ;;
  --guest-arm64) build_guest_arm64 ;;
  --android) build_android ;;
  --all) build_host; build_android ;;
  *) echo "usage: $0 [--host|--guest-arm64|--android|--all]" >&2; exit 2 ;;
esac
