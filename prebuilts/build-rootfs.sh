#!/usr/bin/env bash
set -euo pipefail

# Reproducible Caracal guest overlay assembly (overlay-only by default).
# Usage:
#   ./prebuilts/build-rootfs.sh [--overlay-only|--with-debian-base] [amd64|arm64]
#
# By default, emits only Caracal's own overlay archive (guest-overlay/, static
# musl compositor/audio helpers, no_std libcaracal_shim.so, and optional MIT
# MESA_ARCHIVE) with zero Debian GPL/LGPL binaries. Pass --with-debian-base
# only for local testing or when distributing matching Debian source packages.
#
# Optional env:
#   DEBIAN_IMAGE_REF   Pinned oci image ref (required for --with-debian-base)
#   COMPOSITOR_DIR     Directory containing caracal-compositor, caracal-audio-fwd, libcaracal_shim.so
#   MESA_ARCHIVE       Optional tar.xz produced by build-mesa.sh
#   OUT_DIR            Output directory (default: prebuilts/out/rootfs-<arch>)

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
WITH_DEBIAN_BASE=0
ARCH="amd64"

while [[ "$#" -gt 0 ]]; do
    case "$1" in
        --overlay-only) WITH_DEBIAN_BASE=0 ;;
        --with-debian-base) WITH_DEBIAN_BASE=1 ;;
        amd64|arm64) ARCH="$1" ;;
        -h|--help)
            sed -n '4,18p' "$0"
            exit 0
            ;;
        *)
            echo "usage: $0 [--overlay-only|--with-debian-base] [amd64|arm64]" >&2
            exit 1
            ;;
    esac
    shift
done

OUT_DIR="${OUT_DIR:-${SCRIPT_DIR}/out/rootfs-${ARCH}}"
WORK_DIR="${WORK_DIR:-${SCRIPT_DIR}/work/rootfs-${ARCH}}"
COMPOSITOR_DIR="${COMPOSITOR_DIR:-${SCRIPT_DIR}/out/compositor}"
SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-1735689600}"
export SOURCE_DATE_EPOCH

# Replace with verified registry manifest digests when using --with-debian-base.
DEFAULT_AMD64_DIGEST="sha256:REPLACE_WITH_DEBIAN_13_TRIXIE_SLIM_AMD64_DIGEST"
DEFAULT_ARM64_DIGEST="sha256:REPLACE_WITH_DEBIAN_13_TRIXIE_SLIM_ARM64_DIGEST"

case "${ARCH}" in
    amd64)
        DEFAULT_REF="debian:trixie-slim@${DEFAULT_AMD64_DIGEST}"
        PLATFORM="linux/amd64"
        ;;
    arm64)
        DEFAULT_REF="debian:trixie-slim@${DEFAULT_ARM64_DIGEST}"
        PLATFORM="linux/arm64"
        ;;
esac

mkdir -p "${OUT_DIR}"
rm -rf "${WORK_DIR}/overlay"
mkdir -p "${WORK_DIR}/overlay/usr/local/bin" "${WORK_DIR}/overlay/usr/local/lib"

# Assemble Caracal overlay (zero Debian base binaries).
if [[ -d "${REPO_ROOT}/guest-overlay" ]]; then
    cp -a "${REPO_ROOT}/guest-overlay/." "${WORK_DIR}/overlay/"
fi

for bin in caracal-compositor caracal-audio-fwd; do
    if [[ -f "${COMPOSITOR_DIR}/${bin}" ]]; then
        install -m 0755 "${COMPOSITOR_DIR}/${bin}" "${WORK_DIR}/overlay/usr/local/bin/${bin}"
    else
        echo "warning: missing ${COMPOSITOR_DIR}/${bin}; run build-compositor.sh first" >&2
    fi
done

if [[ -f "${COMPOSITOR_DIR}/libcaracal_shim.so" ]]; then
    install -m 0755 "${COMPOSITOR_DIR}/libcaracal_shim.so" \
        "${WORK_DIR}/overlay/usr/local/lib/libcaracal_shim.so"
fi

if [[ -n "${MESA_ARCHIVE:-}" ]]; then
    if [[ ! -f "${MESA_ARCHIVE}" ]]; then
        echo "error: MESA_ARCHIVE not found: ${MESA_ARCHIVE}" >&2
        exit 1
    fi
    tar -xf "${MESA_ARCHIVE}" -C "${WORK_DIR}/overlay"
fi

sha256_file() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1"
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1"
    else
        echo "error: neither sha256sum nor shasum found" >&2
        exit 1
    fi
}

resolve_gnu_tar() {
    if tar --version 2>/dev/null | grep -qi gnu; then
        echo "tar"
    elif command -v gtar >/dev/null 2>&1; then
        echo "gtar"
    else
        echo "error: GNU tar is required for reproducible archives (on macOS: brew install gnu-tar)" >&2
        exit 1
    fi
}

GNU_TAR="$(resolve_gnu_tar)"

if [[ "${WITH_DEBIAN_BASE}" -eq 0 ]]; then
    OUT_TAR="${OUT_DIR}/caracal-overlay-${ARCH}.tar.zst"
    "${GNU_TAR}" --sort=name --mtime="@${SOURCE_DATE_EPOCH}" --owner=0 --group=0 --numeric-owner \
        -C "${WORK_DIR}/overlay" -cf - . | zstd -T0 -19 -o "${OUT_TAR}"
    sha256_file "${OUT_TAR}" | tee "${OUT_DIR}/SHA256SUMS"
    echo "Done (overlay-only): ${OUT_TAR}"
    exit 0
fi

echo "note: --with-debian-base includes Debian GPL/LGPL binaries; redistributing the" >&2
echo "      resulting archive requires matching Debian source packages/offers." >&2

DEBIAN_IMAGE_REF="${DEBIAN_IMAGE_REF:-${DEFAULT_REF}}"
if [[ "${DEBIAN_IMAGE_REF}" == *REPLACE_WITH_* ]]; then
    echo "error: pin DEBIAN_IMAGE_REF to a verified debian:trixie-slim@sha256:<digest> for ${ARCH}" >&2
    exit 1
fi

echo "Pulling pinned base image (${PLATFORM}): ${DEBIAN_IMAGE_REF}"
if command -v docker >/dev/null 2>&1; then
    CONTAINER_TOOL="docker"
elif command -v podman >/dev/null 2>&1; then
    CONTAINER_TOOL="podman"
else
    echo "error: neither docker nor podman found in PATH" >&2
    exit 1
fi

"${CONTAINER_TOOL}" pull --platform "${PLATFORM}" "${DEBIAN_IMAGE_REF}"
CID="$("${CONTAINER_TOOL}" create --platform "${PLATFORM}" "${DEBIAN_IMAGE_REF}")"
trap '"${CONTAINER_TOOL}" rm -f "${CID}" >/dev/null 2>&1 || true' EXIT

BASE_TAR="${WORK_DIR}/debian-trixie-slim-${ARCH}.tar"
"${CONTAINER_TOOL}" export "${CID}" -o "${BASE_TAR}"

ROOTFS_DIR="${WORK_DIR}/rootfs"
rm -rf "${ROOTFS_DIR}"
mkdir -p "${ROOTFS_DIR}"
tar -xf "${BASE_TAR}" -C "${ROOTFS_DIR}"
cp -a "${WORK_DIR}/overlay/." "${ROOTFS_DIR}/"

OUT_TAR="${OUT_DIR}/caracal-rootfs-trixie-${ARCH}.tar.zst"
"${GNU_TAR}" --sort=name --mtime="@${SOURCE_DATE_EPOCH}" --owner=0 --group=0 --numeric-owner \
    -C "${ROOTFS_DIR}" -cf - . | zstd -T0 -19 -o "${OUT_TAR}"

sha256_file "${OUT_TAR}" | tee "${OUT_DIR}/SHA256SUMS"
echo "Done (with Debian base): ${OUT_TAR}"
