#!/usr/bin/env bash
set -euo pipefail

# Reproducible MIT-only build script for virglrenderer Venus vtest server.
# Stages libcaracal_virgl_server.so for optional launch by caracal-gpu's venus_vtest supervisor.
#
# Usage:
#   ./prebuilts/build-virglrenderer.sh [host|android-arm64|android-x86_64]
# Optional env:
#   VIRGL_VERSION   Upstream virglrenderer release tag/version (default: 1.1.1).
#   VIRGL_SHA256    Pinned SHA-256 of the upstream tarball.
#   VIRGL_SRC_DIR   Use an existing unpacked virglrenderer source tree instead of downloading.
#   ANDROID_NDK_HOME Path to Android NDK (required for android-arm64 / android-x86_64).
#   ANDROID_API     NDK API level (default: 34).
#   PKG_CONFIG_LIBDIR Cross sysroot pkg-config path providing MIT libepoxy + libdrm for Android.
#   STAGE_ANDROID   Set to 1 to copy libcaracal_virgl_server.so into android/app/src/main/jniLibs/.
#   OUT_DIR         Output artifact directory (default: prebuilts/out/virglrenderer-<target>).

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
TARGET="${1:-host}"
ANDROID_API="${ANDROID_API:-34}"
VIRGL_VERSION="${VIRGL_VERSION:-1.1.1}"
VIRGL_SHA256="${VIRGL_SHA256:-1fc34ffbf2a4f5cf161228f13242e28283bd818901d7daf0027e6ae5fcaeaf9b}"
STAGE_ANDROID="${STAGE_ANDROID:-0}"
OUT_DIR="${OUT_DIR:-${SCRIPT_DIR}/out/virglrenderer-${TARGET}}"
WORK_DIR="${WORK_DIR:-${SCRIPT_DIR}/work/virglrenderer-${TARGET}}"
SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-1735689600}"
export SOURCE_DATE_EPOCH

case "${TARGET}" in
    host|android-arm64|android-x86_64) ;;
    *)
        echo "error: unsupported target '${TARGET}' (expected host, android-arm64, android-x86_64)" >&2
        exit 1
        ;;
esac

mkdir -p "${OUT_DIR}" "${WORK_DIR}"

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

verify_sha256() {
    local expected="$1"
    local file="$2"
    if command -v sha256sum >/dev/null 2>&1; then
        echo "${expected}  ${file}" | sha256sum -c -
    elif command -v shasum >/dev/null 2>&1; then
        echo "${expected}  ${file}" | shasum -a 256 -c -
    else
        echo "error: neither sha256sum nor shasum found" >&2
        exit 1
    fi
}

if [[ -n "${VIRGL_SRC_DIR:-}" ]]; then
    SRC_DIR="${VIRGL_SRC_DIR}"
else
    if [[ -z "${VIRGL_VERSION:-}" || -z "${VIRGL_SHA256:-}" ]]; then
        echo "error: set VIRGL_VERSION and VIRGL_SHA256 (or pass VIRGL_SRC_DIR)" >&2
        exit 1
    fi
    TARBALL="virglrenderer-${VIRGL_VERSION}.tar.gz"
    TARBALL_PATH="${WORK_DIR}/${TARBALL}"
    VIRGL_URL="https://gitlab.freedesktop.org/virgl/virglrenderer/-/archive/${VIRGL_VERSION}/${TARBALL}"
    if [[ ! -f "${TARBALL_PATH}" ]]; then
        curl --fail --location --retry 3 --output "${TARBALL_PATH}" "${VIRGL_URL}"
    fi
    verify_sha256 "${VIRGL_SHA256}" "${TARBALL_PATH}"
    tar -xf "${TARBALL_PATH}" -C "${WORK_DIR}"
    SRC_DIR="${WORK_DIR}/virglrenderer-${VIRGL_VERSION}"
fi

BUILD_DIR="${WORK_DIR}/build"
MESON_ARGS=(
    --buildtype=release
    -Dvenus=true
    -Dminigbm_allocation=false
    -Dtests=false
    -Dvalgrind=false
    -Dvideo=false
)

if [[ "${TARGET}" == android-* ]]; then
    NDK_ROOT="${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-}}"
    if [[ -z "${NDK_ROOT}" || ! -d "${NDK_ROOT}" ]]; then
        echo "error: ANDROID_NDK_HOME must point to an installed Android NDK" >&2
        exit 1
    fi
    HOST_TAG="linux-x86_64"
    TOOLCHAIN="${NDK_ROOT}/toolchains/llvm/prebuilt/${HOST_TAG}"
    if [[ "${TARGET}" == "android-arm64" ]]; then
        TRIPLE="aarch64-linux-android"
        CPU_FAMILY="aarch64"
        CPU="armv8-a"
    else
        TRIPLE="x86_64-linux-android"
        CPU_FAMILY="x86_64"
        CPU="x86_64"
    fi
    CROSS_FILE="${WORK_DIR}/android-cross.ini"
    cat > "${CROSS_FILE}" <<EOF
[binaries]
c = '${TOOLCHAIN}/bin/${TRIPLE}${ANDROID_API}-clang'
cpp = '${TOOLCHAIN}/bin/${TRIPLE}${ANDROID_API}-clang++'
ar = '${TOOLCHAIN}/bin/llvm-ar'
strip = '${TOOLCHAIN}/bin/llvm-strip'
pkg-config = 'pkg-config'

[built-in options]
c_link_args = ['-Wl,-z,max-page-size=16384']

[host_machine]
system = 'android'
cpu_family = '${CPU_FAMILY}'
cpu = '${CPU}'
endian = 'little'
EOF
    MESON_ARGS+=(--cross-file "${CROSS_FILE}")
fi

echo "Configuring virglrenderer Venus vtest server (${TARGET})..."
meson setup "${BUILD_DIR}" "${SRC_DIR}" "${MESON_ARGS[@]}"
echo "Building virglrenderer (${TARGET})..."
ninja -C "${BUILD_DIR}"

BUILT_BIN="$(find "${BUILD_DIR}" -maxdepth 3 -type f -name 'virgl_test_server' | head -n1 || true)"
if [[ -z "${BUILT_BIN}" ]]; then
    echo "error: virgl_test_server binary not found under ${BUILD_DIR}" >&2
    exit 1
fi

OUT_BIN="${OUT_DIR}/libcaracal_virgl_server.so"
cp -f "${BUILT_BIN}" "${OUT_BIN}"
chmod 0755 "${OUT_BIN}"

if command -v readelf >/dev/null 2>&1 || command -v llvm-readelf >/dev/null 2>&1; then
    READELF_BIN="$(command -v readelf || command -v llvm-readelf)"
    if "${READELF_BIN}" -d "${OUT_BIN}" 2>/dev/null | grep -qi 'libLLVM'; then
        echo "error: ${OUT_BIN} unexpectedly links libLLVM (violates MIT-only policy)" >&2
        exit 1
    fi
    if [[ "${TARGET}" == android-* ]]; then
        if ! "${READELF_BIN}" -lW "${OUT_BIN}" | awk '$1 == "LOAD" { print $NF }' | \
            awk '{ if (strtonum($1) < 16384) exit 1 }'; then
            echo "error: ${OUT_BIN} is not 16 KB PT_LOAD aligned" >&2
            exit 1
        fi
    fi
fi

sha256_file "${OUT_BIN}" | tee "${OUT_DIR}/SHA256SUMS"
if [[ "${STAGE_ANDROID}" == "1" && "${TARGET}" == android-* ]]; then
    if [[ "${TARGET}" == "android-arm64" ]]; then
        JNI_ABI="arm64-v8a"
    else
        JNI_ABI="x86_64"
    fi
    JNI_DIR="${REPO_ROOT}/android/app/src/main/jniLibs/${JNI_ABI}"
    mkdir -p "${JNI_DIR}"
    cp -f "${OUT_BIN}" "${JNI_DIR}/libcaracal_virgl_server.so"
    chmod 0755 "${JNI_DIR}/libcaracal_virgl_server.so"
    echo "Staged for APK jniLibs: ${JNI_DIR}/libcaracal_virgl_server.so"
fi
echo "Done: ${OUT_BIN}"
