#!/usr/bin/env bash
set -euo pipefail

# Reproducible build skeleton for Debian 13 (trixie) Mesa with Zink + Freedreno/Virtio Vulkan.
# Usage:
#   MESA_VERSION=25.0.0 MESA_SHA256=<64-hex> ./prebuilts/build-mesa.sh [amd64|arm64]
# Optional env:
#   MESA_SRC_DIR   Use an existing unpacked Mesa source tree instead of downloading.
#   CROSS_FILE     Path to a Meson cross file when cross-compiling.
#   OUT_DIR        Output artifact directory (default: prebuilts/out/mesa-<arch>).

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ARCH="${1:-arm64}"
MESA_VERSION="${MESA_VERSION:-25.0.0}"
MESA_SHA256="${MESA_SHA256:-REPLACE_WITH_PINNED_MESA_TARBALL_SHA256}"
OUT_DIR="${OUT_DIR:-${SCRIPT_DIR}/out/mesa-${ARCH}}"
WORK_DIR="${WORK_DIR:-${SCRIPT_DIR}/work/mesa-${ARCH}}"
SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-1735689600}"
export SOURCE_DATE_EPOCH

case "${ARCH}" in
    amd64|arm64) ;;
    *)
        echo "error: unsupported arch '${ARCH}' (expected amd64 or arm64)" >&2
        exit 1
        ;;
esac

mkdir -p "${OUT_DIR}" "${WORK_DIR}"

if [[ -n "${MESA_SRC_DIR:-}" ]]; then
    SRC_DIR="${MESA_SRC_DIR}"
else
    TARBALL="mesa-${MESA_VERSION}.tar.xz"
    TARBALL_PATH="${WORK_DIR}/${TARBALL}"
    MESA_URL="https://archive.mesa3d.org/${TARBALL}"
    if [[ "${MESA_SHA256}" == REPLACE_WITH_* ]]; then
        echo "error: set MESA_SHA256 to the pinned SHA-256 for ${TARBALL} (or pass MESA_SRC_DIR)" >&2
        exit 1
    fi
    if [[ ! -f "${TARBALL_PATH}" ]]; then
        curl --fail --location --retry 3 --output "${TARBALL_PATH}" "${MESA_URL}"
    fi
    echo "${MESA_SHA256}  ${TARBALL_PATH}" | sha256sum -c -
    tar -xf "${TARBALL_PATH}" -C "${WORK_DIR}"
    SRC_DIR="${WORK_DIR}/mesa-${MESA_VERSION}"
fi

BUILD_DIR="${WORK_DIR}/build"
MESON_ARGS=(
    --buildtype=release
    --prefix=/usr/local/lib/caracal/mesa
    -Dplatforms=wayland,x11
    -Dgallium-drivers=zink,swrast
    -Dvulkan-drivers=freedreno,virtio
    -Dglx=dri
    -Degl=enabled
    -Dgles1=disabled
    -Dgles2=enabled
    -Dopengl=true
    -Dvideo-codecs=
    -Dllvm=disabled
    -Dbuild-tests=false
)

if [[ -n "${CROSS_FILE:-}" ]]; then
    MESON_ARGS+=(--cross-file "${CROSS_FILE}")
fi

echo "Configuring Mesa (${ARCH})..."
meson setup "${BUILD_DIR}" "${SRC_DIR}" "${MESON_ARGS[@]}"
echo "Building Mesa (${ARCH})..."
ninja -C "${BUILD_DIR}"
echo "Installing Mesa (${ARCH}) to ${OUT_DIR}/sysroot..."
DESTDIR="${OUT_DIR}/sysroot" ninja -C "${BUILD_DIR}" install

ARCHIVE="${OUT_DIR}/caracal-mesa-${MESA_VERSION}-${ARCH}.tar.xz"
tar --sort=name --mtime="@${SOURCE_DATE_EPOCH}" --owner=0 --group=0 --numeric-owner \
    -C "${OUT_DIR}/sysroot" -cJf "${ARCHIVE}" .

sha256sum "${ARCHIVE}" | tee "${OUT_DIR}/SHA256SUMS"
echo "Done: ${ARCHIVE}"
