#!/usr/bin/env bash
set -euo pipefail

# Stage built Mesa GPU packs (into build/mesa/<arch>/) and optional virglrenderer Venus vtest
# servers (into android/app/src/main/jniLibs/<abi>/) for APK bundling.
#
# Usage:
#   ./prebuilts/stage-apk-gpu-packs.sh
#   ./prebuilts/stage-apk-gpu-packs.sh --build-mesa [amd64|arm64|all]
#   ./prebuilts/stage-apk-gpu-packs.sh --build-virgl [arm64|x86_64|all]
#   ./prebuilts/stage-apk-gpu-packs.sh --build-all

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
MESA_VERSION="${MESA_VERSION:-25.0.0}"
BUILD_MESA_MODE=""
BUILD_VIRGL_MODE=""

case "${1:-}" in
    "") ;;
    --build-mesa)
        BUILD_MESA_MODE="${2:-all}"
        case "${BUILD_MESA_MODE}" in
            amd64|arm64|all) ;;
            *)
                echo "error: unsupported arch '${BUILD_MESA_MODE}' (expected amd64, arm64, or all)" >&2
                exit 1
                ;;
        esac
        ;;
    --build-virgl)
        BUILD_VIRGL_MODE="${2:-all}"
        case "${BUILD_VIRGL_MODE}" in
            arm64|x86_64|all) ;;
            *)
                echo "error: unsupported arch '${BUILD_VIRGL_MODE}' (expected arm64, x86_64, or all)" >&2
                exit 1
                ;;
        esac
        ;;
    --build-all)
        BUILD_MESA_MODE="all"
        BUILD_VIRGL_MODE="all"
        ;;
    *)
        echo "usage: $0 [--build-mesa [amd64|arm64|all]|--build-virgl [arm64|x86_64|all]|--build-all]" >&2
        exit 2
        ;;
esac

build_mesa_in_docker() {
    local arch="$1"
    if ! command -v docker >/dev/null 2>&1; then
        echo "error: docker is required for --build-mesa" >&2
        exit 1
    fi
    local platform="linux/amd64"
    if [[ "${arch}" == "arm64" ]]; then
        platform="linux/arm64"
    fi
    echo "[stage] building MIT-only Mesa ${MESA_VERSION} (${arch}) in debian:trixie-slim..."
    docker run --rm --platform "${platform}" \
        -v "${REPO_ROOT}:/src" \
        -w /src \
        -e MESA_VERSION="${MESA_VERSION}" \
        debian:trixie-slim \
        bash -lc "
            set -euo pipefail
            apt-get update
            DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
                bison build-essential ca-certificates curl flex git libdrm-dev libelf-dev \
                libexpat1-dev libwayland-dev libwayland-egl-backend-dev libx11-dev \
                libx11-xcb-dev libxcb-dri2-0-dev libxcb-dri3-dev libxcb-glx0-dev \
                libxcb-present-dev libxcb-randr0-dev libxcb-shm0-dev libxcb-sync-dev \
                libxcb-xfixes0-dev libxext-dev libxfixes-dev libxshmfence-dev libxxf86vm-dev \
                libzstd-dev meson ninja-build openssl pkg-config python3 python3-mako \
                python3-packaging python3-yaml wayland-protocols xz-utils zlib1g-dev \
                binutils tar
            ./prebuilts/build-mesa.sh ${arch} --stage-apk
        "
}

if [[ -n "${BUILD_MESA_MODE}" ]]; then
    if [[ "${BUILD_MESA_MODE}" == "all" ]]; then
        build_mesa_in_docker amd64
        build_mesa_in_docker arm64
    else
        build_mesa_in_docker "${BUILD_MESA_MODE}"
    fi
fi

if [[ -n "${BUILD_VIRGL_MODE}" ]]; then
    if [[ "${BUILD_VIRGL_MODE}" == "all" ]]; then
        STAGE_ANDROID=1 "${SCRIPT_DIR}/build-virglrenderer.sh" android-arm64
        STAGE_ANDROID=1 "${SCRIPT_DIR}/build-virglrenderer.sh" android-x86_64
    else
        STAGE_ANDROID=1 "${SCRIPT_DIR}/build-virglrenderer.sh" "android-${BUILD_VIRGL_MODE}"
    fi
fi

STAGED_COUNT=0
for arch in amd64 arm64; do
    OUT_DIR="${SCRIPT_DIR}/out/mesa-${arch}"
    ARCHIVE="${OUT_DIR}/caracal-mesa-${MESA_VERSION}-${arch}.tar.gz"
    MANIFEST="${OUT_DIR}/mesa-manifest.json"
    if [[ -f "${ARCHIVE}" && -f "${MANIFEST}" ]]; then
        DEST="${REPO_ROOT}/build/mesa/${arch}"
        mkdir -p "${DEST}"
        cp -f "${ARCHIVE}" "${DEST}/mesa-pack.tar.gz"
        cp -f "${MANIFEST}" "${DEST}/mesa-manifest.json"
        echo "[stage] Mesa ${arch} -> ${DEST}/mesa-pack.tar.gz"
        STAGED_COUNT=$((STAGED_COUNT + 1))
    fi
done

for pair in "android-arm64:arm64-v8a" "android-x86_64:x86_64"; do
    TARGET="${pair%%:*}"
    ABI="${pair##*:}"
    for so_name in libcaracal_virgl_server.so libcaracal_virgl_render_server.so; do
        VIRGL_BIN="${SCRIPT_DIR}/out/virglrenderer-${TARGET}/${so_name}"
        if [[ -f "${VIRGL_BIN}" ]]; then
            DEST_DIR="${REPO_ROOT}/android/app/src/main/jniLibs/${ABI}"
            mkdir -p "${DEST_DIR}"
            cp -f "${VIRGL_BIN}" "${DEST_DIR}/${so_name}"
            chmod 0755 "${DEST_DIR}/${so_name}"
            echo "[stage] virglrenderer ${ABI} -> ${DEST_DIR}/${so_name}"
            STAGED_COUNT=$((STAGED_COUNT + 1))
        fi
    done
done

if [[ "${STAGED_COUNT}" -eq 0 ]]; then
    echo "No prebuilt Mesa or virglrenderer artifacts found under ${SCRIPT_DIR}/out/."
    echo "Run with '--build-mesa', '--build-virgl', or '--build-all' first."
else
    echo "[stage] staged ${STAGED_COUNT} GPU pack artifact(s) for APK bundling."
fi
