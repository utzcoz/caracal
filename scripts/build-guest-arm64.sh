#!/usr/bin/env bash
set -euo pipefail

# Cross-compiles Caracal's Linux arm64 guest binaries via Docker (read-only repo
# mount so no root-owned files are written into the workspace) and packs a
# SHA-256-verified Debian 13 (trixie/slim arm64) rootfs bundle tarball.
#
# Compliance notice: the packed Debian 13 bundle tarball includes Debian
# GPL/LGPL packages and is strictly for local/device testing. Do NOT
# redistribute it without matching Debian deb-src source archives.
#
# Optional environment overrides:
#   CARACAL_ARM64_DOCKER_IMAGE  Docker image with rustc + aarch64-linux-gnu-gcc
#   CARACAL_ARM64_BUILD_DIR     Host output dir for Cargo target cache
#   CARACAL_ARM64_DEBIAN_TAR    Cached Debian 13 arm64 rootfs tarball path
#   CARACAL_ARM64_ROOTFS_DIR    Scratch extraction directory
#   CARACAL_ARM64_BUNDLE_TAR    Final packed bundle tarball path
#
# Flags:
#   --skip-build  Reuse previously built arm64 binaries and only repack rootfs.

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DOCKER_IMAGE="${CARACAL_ARM64_DOCKER_IMAGE:-rust:1-bookworm}"
BUILD_DIR="${CARACAL_ARM64_BUILD_DIR:-/tmp/caracal-arm64-build}"
DEBIAN_URL="https://raw.githubusercontent.com/debuerreotype/docker-debian-artifacts/e36653f9967231373aeba7cff2102fd004ac4f4a/trixie/slim/oci/blobs/rootfs.tar.gz"
DEBIAN_SHA256="2b70e040f7d132c8d366ee0223462552686510fb372ea5a83822973c30f19e36"
DEBIAN_TAR="${CARACAL_ARM64_DEBIAN_TAR:-/tmp/caracal-debian13-arm64.tar.gz}"
ROOTFS_DIR="${CARACAL_ARM64_ROOTFS_DIR:-/tmp/caracal-arm64-rootfs}"
BUNDLE_TAR="${CARACAL_ARM64_BUNDLE_TAR:-/tmp/caracal-arm64-rootfs-bundle.tar.gz}"
SKIP_BUILD=0

for arg in "$@"; do
  case "${arg}" in
    --skip-build) SKIP_BUILD=1 ;;
    -h|--help)
      sed -n '3,16p' "$0"
      exit 0
      ;;
    *)
      echo "usage: $0 [--skip-build]" >&2
      exit 2
      ;;
  esac
done

REL_DIR="${BUILD_DIR}/target/aarch64-unknown-linux-gnu/release"
MUSL_REL_DIR="${BUILD_DIR}/target/aarch64-unknown-linux-musl/release"
GNU_BINS=(
  test_shim
  test_compat
)
MUSL_BINS=(
  test_v4l2_bridge
  caracal-compositor
  caracal-audio-fwd
  caracal-xdg-portal
  test_wl_client
  caracal-gpu-probe
  caracal-avf-agent
)
GUEST_BINS=("${GNU_BINS[@]}" "${MUSL_BINS[@]}")

verify_sha256() {
  local expected="$1"
  local file="$2"
  if command -v sha256sum >/dev/null 2>&1; then
    echo "${expected}  ${file}" | sha256sum --check --strict
  elif command -v shasum >/dev/null 2>&1; then
    echo "${expected}  ${file}" | shasum -a 256 -c -
  else
    echo "error: neither sha256sum nor shasum found" >&2
    exit 1
  fi
}

tar_extract_args=()
if tar --version 2>/dev/null | grep -qi gnu; then
  tar_extract_args+=(--no-same-owner)
fi

if [[ "${SKIP_BUILD}" -eq 0 ]]; then
  echo "=== 1. Cross-compiling arm64 guest binaries in Docker (${DOCKER_IMAGE}) ==="
  mkdir -p "${BUILD_DIR}/cargo-registry" "${BUILD_DIR}/target"
  docker run --rm \
    -v "${ROOT}:/src:ro" \
    -v "${BUILD_DIR}/target:/build/target" \
    -v "${BUILD_DIR}/cargo-registry:/usr/local/cargo/registry" \
    -w /src \
    -e CARGO_TARGET_DIR=/build/target \
    "${DOCKER_IMAGE}" \
    bash -lc '
      set -euo pipefail
      export PATH="/usr/local/cargo/bin:${PATH}"
      rustup target add aarch64-unknown-linux-gnu aarch64-unknown-linux-musl
      if [ "$(uname -m)" != "aarch64" ]; then
        if ! command -v aarch64-linux-gnu-gcc >/dev/null 2>&1; then
          apt-get update -qq
          DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends gcc-aarch64-linux-gnu libc6-dev-arm64-cross
        fi
        export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
      fi
      cargo build --release --target aarch64-unknown-linux-gnu -p caracal-shim --bin test_shim --bin test_compat
      RUSTFLAGS="-C link-arg=-Wl,--as-needed" cargo build --release --target aarch64-unknown-linux-gnu -p caracal-shim --lib
      CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
        RUSTFLAGS="-C linker-flavor=ld.lld -C link-self-contained=yes -C target-feature=+crt-static" \
        cargo build --release --target aarch64-unknown-linux-musl \
          -p caracal-compositor --bin caracal-compositor --bin caracal-audio-fwd --bin caracal-xdg-portal --bin test_wl_client
      CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
        RUSTFLAGS="-C linker-flavor=ld.lld -C link-self-contained=yes -C target-feature=+crt-static" \
        cargo build --release --target aarch64-unknown-linux-musl \
          -p caracal-gpu --bin caracal-gpu-probe
      CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
        RUSTFLAGS="-C linker-flavor=ld.lld -C link-self-contained=yes -C target-feature=+crt-static" \
        cargo build --release --target aarch64-unknown-linux-musl \
          -p caracal-avf-agent --bin caracal-avf-agent
      CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
        RUSTFLAGS="-C linker-flavor=ld.lld -C link-self-contained=yes -C target-feature=+crt-static" \
        cargo build --release --target aarch64-unknown-linux-musl \
          -p caracal-shim --bin test_v4l2_bridge
      chmod -R a+rX /build/target/aarch64-unknown-linux-gnu/release /build/target/aarch64-unknown-linux-musl/release
    '
else
  echo "=== 1. Skipping Docker build (--skip-build) ==="
fi

echo "=== 2. Verifying aarch64 ELF artifacts ==="
artifact_path() {
  local name="$1"
  local b
  for b in "${MUSL_BINS[@]}"; do
    if [[ "${name}" == "${b}" ]]; then
      echo "${MUSL_REL_DIR}/${name}"
      return 0
    fi
  done
  echo "${REL_DIR}/${name}"
}

for artifact in libcaracal_shim.so "${GUEST_BINS[@]}"; do
  path="$(artifact_path "${artifact}")"
  if [[ ! -f "${path}" ]]; then
    echo "error: missing expected arm64 artifact: ${path}" >&2
    exit 1
  fi
  desc="$(file "${path}")"
  echo "  ${artifact}: ${desc}"
  if ! grep -q "ARM aarch64" <<<"${desc}"; then
    echo "error: ${artifact} is not an ARM aarch64 ELF binary" >&2
    exit 1
  fi
done

if command -v aarch64-linux-gnu-readelf >/dev/null 2>&1; then
  for b in "${MUSL_BINS[@]}"; do
    if aarch64-linux-gnu-readelf -d "${MUSL_REL_DIR}/${b}" | grep -q NEEDED; then
      echo "error: ${b} has unexpected DT_NEEDED entries!" >&2
      exit 1
    fi
  done
  if aarch64-linux-gnu-readelf -d "${REL_DIR}/libcaracal_shim.so" | grep -q 'libgcc_s\.so'; then
    echo "error: libcaracal_shim.so unexpectedly links libgcc_s!" >&2
    exit 1
  fi
  echo "  -> zero DT_NEEDED on static musl helpers and zero libgcc_s on shim"
fi

echo "=== 3. Preparing pinned Debian 13 (trixie/slim arm64) rootfs ==="
if [[ ! -f "${DEBIAN_TAR}" ]]; then
  echo "Downloading pinned Debian 13 arm64 rootfs tarball..."
  curl -fSL --retry 3 --retry-delay 2 --retry-all-errors -o "${DEBIAN_TAR}" "${DEBIAN_URL}"
fi
verify_sha256 "${DEBIAN_SHA256}" "${DEBIAN_TAR}"

rm -rf "${ROOTFS_DIR}"
mkdir -p "${ROOTFS_DIR}"
tar -xzf "${DEBIAN_TAR}" -C "${ROOTFS_DIR}" "${tar_extract_args[@]}" --exclude='dev/*'
mkdir -p "${ROOTFS_DIR}/proc" "${ROOTFS_DIR}/dev" "${ROOTFS_DIR}/sys" "${ROOTFS_DIR}/tmp"

cp -a "${ROOT}/guest-overlay/." "${ROOTFS_DIR}/"
chmod +x "${ROOTFS_DIR}/usr/sbin/policy-rc.d" \
  "${ROOTFS_DIR}/usr/local/bin/sudo" \
  "${ROOTFS_DIR}"/usr/local/bin/caracal-*

ln -sf caracal-apt "${ROOTFS_DIR}/usr/local/bin/apt"
ln -sf caracal-apt "${ROOTFS_DIR}/usr/local/bin/apt-get"
ln -sf caracal-apt "${ROOTFS_DIR}/usr/local/bin/dpkg"
ln -sf caracal-apt "${ROOTFS_DIR}/usr/local/bin/apt-cache"

mkdir -p "${ROOTFS_DIR}/usr/local/lib" "${ROOTFS_DIR}/usr/local/bin"
cp "${REL_DIR}/libcaracal_shim.so" "${ROOTFS_DIR}/usr/local/lib/libcaracal_shim.so"
for b in "${GNU_BINS[@]}"; do
  cp "${REL_DIR}/${b}" "${ROOTFS_DIR}/usr/local/bin/${b}"
  chmod +x "${ROOTFS_DIR}/usr/local/bin/${b}"
done
for b in "${MUSL_BINS[@]}"; do
  cp "${MUSL_REL_DIR}/${b}" "${ROOTFS_DIR}/usr/local/bin/${b}"
  chmod +x "${ROOTFS_DIR}/usr/local/bin/${b}"
done

# Stage arm64 guest binaries for APK asset bundling (from-zero self-contained install).
STAGE_DIR="${ROOT}/build/guest/arm64"
rm -rf "${STAGE_DIR}"
mkdir -p "${STAGE_DIR}/usr/local/lib" "${STAGE_DIR}/usr/local/bin"
cp "${REL_DIR}/libcaracal_shim.so" "${STAGE_DIR}/usr/local/lib/libcaracal_shim.so"
chmod 755 "${STAGE_DIR}/usr/local/lib/libcaracal_shim.so"
for b in "${GNU_BINS[@]}"; do
  cp "${REL_DIR}/${b}" "${STAGE_DIR}/usr/local/bin/${b}"
  chmod 755 "${STAGE_DIR}/usr/local/bin/${b}"
done
for b in "${MUSL_BINS[@]}"; do
  cp "${MUSL_REL_DIR}/${b}" "${STAGE_DIR}/usr/local/bin/${b}"
  chmod 755 "${STAGE_DIR}/usr/local/bin/${b}"
done

echo "=== 4. Packing arm64 bundle tarball (local/testing only; includes Debian GPL/LGPL packages) ==="
tar -czf "${BUNDLE_TAR}" -C "${ROOTFS_DIR}" .
ls -lh "${BUNDLE_TAR}"
echo "=== ARM64 GUEST BUNDLE READY (do not redistribute without matching Debian deb-src) ==="
