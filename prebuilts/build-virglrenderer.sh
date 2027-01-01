#!/usr/bin/env bash
set -euo pipefail

# Reproducible MIT-only build script for virglrenderer Venus vtest server.
# For android-arm64 and android-x86_64, builds a self-contained static MIT-only cross-sysroot
# (libdrm 2.4.124 + libepoxy 1.5.10 + NDK vulkan.pc) automatically when PKG_CONFIG_LIBDIR is unset.
#
# Stages:
#   libcaracal_virgl_server.so        (from virgl_test_server)
#   libcaracal_virgl_render_server.so (from virgl_render_server)
#
# Usage:
#   ./prebuilts/build-virglrenderer.sh [host|android-arm64|android-x86_64]
# Optional env:
#   VIRGL_VERSION      Upstream virglrenderer release tag (default: 1.1.1).
#   VIRGL_SHA256       Pinned SHA-256 of virglrenderer tarball.
#   VIRGL_SRC_DIR      Use an existing unpacked virglrenderer source tree.
#   LIBDRM_VERSION     Upstream libdrm version (default: 2.4.124).
#   LIBDRM_SHA256      Pinned SHA-256 of libdrm tarball.
#   LIBEPOXY_VERSION   Upstream libepoxy version (default: 1.5.10).
#   LIBEPOXY_SHA256    Pinned SHA-256 of libepoxy tarball.
#   ANDROID_NDK_HOME   Path to Android NDK (auto-detected if unset).
#   ANDROID_API        NDK API level (default: 34).
#   PKG_CONFIG_LIBDIR  Optional pre-built Android cross-sysroot pkg-config path.
#   STAGE_ANDROID      Set to 1 to copy both .so files into android/app/src/main/jniLibs/<abi>/.
#   OUT_DIR            Output artifact directory (default: prebuilts/out/virglrenderer-<target>).

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
TARGET="${1:-host}"
ANDROID_API="${ANDROID_API:-34}"
VIRGL_VERSION="${VIRGL_VERSION:-1.1.1}"
VIRGL_SHA256="${VIRGL_SHA256:-1fc34ffbf2a4f5cf161228f13242e28283bd818901d7daf0027e6ae5fcaeaf9b}"
LIBDRM_VERSION="${LIBDRM_VERSION:-2.4.124}"
LIBDRM_SHA256="${LIBDRM_SHA256:-ac36293f61ca4aafaf4b16a2a7afff312aa4f5c37c9fbd797de9e3c0863ca379}"
LIBEPOXY_VERSION="${LIBEPOXY_VERSION:-1.5.10}"
LIBEPOXY_SHA256="${LIBEPOXY_SHA256:-a7ced37f4102b745ac86d6a70a9da399cc139ff168ba6b8002b4d8d43c900c15}"
STAGE_ANDROID="${STAGE_ANDROID:-0}"
CACHE_DIR="${SCRIPT_DIR}/cache"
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

mkdir -p "${OUT_DIR}" "${WORK_DIR}" "${CACHE_DIR}"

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

fetch_and_unpack() {
    local url="$1"
    local tarball="$2"
    local sha256="$3"
    local out_subdir="$4"
    local tarball_path="${CACHE_DIR}/${tarball}"
    if [[ ! -f "${tarball_path}" ]]; then
        echo "Downloading ${tarball}..."
        curl --fail --location --retry 3 --output "${tarball_path}" "${url}"
    fi
    verify_sha256 "${sha256}" "${tarball_path}"
    local dest="${WORK_DIR}/${out_subdir}"
    if [[ ! -d "${dest}" ]]; then
        tar -xf "${tarball_path}" -C "${WORK_DIR}"
    fi
}

resolve_ndk() {
    local sdk_root="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-${HOME}/Android/Sdk}}"
    local c
    for c in "${ANDROID_NDK_HOME:-}" "${ANDROID_NDK_ROOT:-}" "${sdk_root}/ndk/28.2.13676358"; do
        if [[ -n "${c}" && -d "${c}/toolchains/llvm/prebuilt" ]]; then
            echo "${c}"
            return 0
        fi
    done
    if [[ -d "${sdk_root}/ndk" ]]; then
        local newest
        newest="$(find "${sdk_root}/ndk" -mindepth 1 -maxdepth 1 -type d | sort -V | tail -n 1 || true)"
        if [[ -n "${newest}" && -d "${newest}/toolchains/llvm/prebuilt" ]]; then
            echo "${newest}"
            return 0
        fi
    fi
    echo "error: ANDROID_NDK_HOME must point to an installed Android NDK" >&2
    exit 1
}

MESON_ARGS=(
    --default-library=static
    --buildtype=release
    -Dvenus=true
    -Drender-server-worker=thread
    -Dtests=false
    -Dvalgrind=false
    -Dvideo=false
)

READELF_BIN=""
if [[ "${TARGET}" == android-* ]]; then
    MESON_ARGS+=(-Dplatforms=[] -Dminigbm_allocation=true)
    NDK_ROOT="$(resolve_ndk)"
    HOST_OS="$(uname -s)"
    if [[ "${HOST_OS}" == "Darwin" ]]; then
        HOST_TAG="darwin-x86_64"
    else
        HOST_TAG="linux-x86_64"
    fi
    TOOLCHAIN="${NDK_ROOT}/toolchains/llvm/prebuilt/${HOST_TAG}"
    if [[ ! -d "${TOOLCHAIN}/bin" ]]; then
        echo "error: NDK toolchain not found at ${TOOLCHAIN}/bin" >&2
        exit 1
    fi
    READELF_BIN="${TOOLCHAIN}/bin/llvm-readelf"
    if [[ "${TARGET}" == "android-arm64" ]]; then
        TRIPLE="aarch64-linux-android"
        CPU_FAMILY="aarch64"
        CPU="armv8-a"
        JNI_ABI="arm64-v8a"
    else
        TRIPLE="x86_64-linux-android"
        CPU_FAMILY="x86_64"
        CPU="x86_64"
        JNI_ABI="x86_64"
    fi

    SYSROOT="${WORK_DIR}/sysroot"
    CROSS_FILE="${WORK_DIR}/android-cross.ini"
    EFFECTIVE_PKG_CONFIG="${PKG_CONFIG_LIBDIR:-${SYSROOT}/lib/pkgconfig}"

    cat > "${CROSS_FILE}" <<EOF
[binaries]
c = '${TOOLCHAIN}/bin/${TRIPLE}${ANDROID_API}-clang'
cpp = '${TOOLCHAIN}/bin/${TRIPLE}${ANDROID_API}-clang++'
ar = '${TOOLCHAIN}/bin/llvm-ar'
strip = '${TOOLCHAIN}/bin/llvm-strip'
pkg-config = 'pkg-config'

[built-in options]
c_args = ['-I${SYSROOT}/include']
c_link_args = ['-Wl,-z,max-page-size=16384', '-llog']

[properties]
pkg_config_libdir = '${EFFECTIVE_PKG_CONFIG}'

[host_machine]
system = 'android'
cpu_family = '${CPU_FAMILY}'
cpu = '${CPU}'
endian = 'little'
EOF

    if [[ -z "${PKG_CONFIG_LIBDIR:-}" ]]; then
        echo "Building self-contained MIT cross-sysroot (${TARGET}) at ${SYSROOT}..."
        mkdir -p "${SYSROOT}/lib/pkgconfig"

        # Expose NDK Vulkan stub library to pkg-config.
        cat > "${SYSROOT}/lib/pkgconfig/vulkan.pc" <<EOF
Name: vulkan
Description: Android NDK Vulkan Loader Stub
Version: 1.3.0
Libs: -lvulkan
Cflags:
EOF

        # Minimal NDK shim headers for virglrenderer's src/mesa/util/os_misc.c (AOSP-only paths).
        mkdir -p "${SYSROOT}/include/log" "${SYSROOT}/include/cutils"
        cat > "${SYSROOT}/include/log/log.h" <<'EOF'
#ifndef CARACAL_NDK_LOG_SHIM_H
#define CARACAL_NDK_LOG_SHIM_H
#include <android/log.h>
#ifndef LOG_PRI
#define LOG_PRI(prio, tag, ...) __android_log_print((prio), (tag), __VA_ARGS__)
#endif
#endif
EOF
        cat > "${SYSROOT}/include/cutils/properties.h" <<'EOF'
#ifndef CARACAL_NDK_PROPERTIES_SHIM_H
#define CARACAL_NDK_PROPERTIES_SHIM_H
#include <sys/system_properties.h>
#ifndef PROPERTY_KEY_MAX
#define PROPERTY_KEY_MAX PROP_NAME_MAX
#endif
#ifndef PROPERTY_VALUE_MAX
#define PROPERTY_VALUE_MAX PROP_VALUE_MAX
#endif
static inline int property_get(const char *key, char *value, const char *default_value) {
    int len = __system_property_get(key, value);
    if (len > 0) return len;
    if (default_value) {
        int i = 0;
        while (default_value[i] && i < PROPERTY_VALUE_MAX - 1) {
            value[i] = default_value[i];
            i++;
        }
        value[i] = '\0';
        return i;
    }
    value[0] = '\0';
    return 0;
}
#endif
EOF

        # 1. Static MIT libdrm (KMS/vendor backends disabled; core drm headers + libdrm.a only).
        LIBDRM_TAR="libdrm-${LIBDRM_VERSION}.tar.xz"
        fetch_and_unpack \
            "https://dri.freedesktop.org/libdrm/${LIBDRM_TAR}" \
            "${LIBDRM_TAR}" \
            "${LIBDRM_SHA256}" \
            "libdrm-${LIBDRM_VERSION}"
        LIBDRM_BUILD="${WORK_DIR}/build-libdrm"
        rm -rf "${LIBDRM_BUILD}"
        meson setup "${LIBDRM_BUILD}" "${WORK_DIR}/libdrm-${LIBDRM_VERSION}" \
            --cross-file "${CROSS_FILE}" \
            --default-library=static \
            --buildtype=release \
            --prefix="${SYSROOT}" \
            --libdir=lib \
            -Dintel=disabled \
            -Dradeon=disabled \
            -Damdgpu=disabled \
            -Dnouveau=disabled \
            -Dvmwgfx=disabled \
            -Domap=disabled \
            -Dexynos=disabled \
            -Dfreedreno=disabled \
            -Dtegra=disabled \
            -Dvc4=disabled \
            -Detnaviv=disabled \
            -Dcairo-tests=disabled \
            -Dman-pages=disabled \
            -Dvalgrind=disabled \
            -Dinstall-test-programs=false \
            -Dudev=false \
            -Dtests=false
        ninja -C "${LIBDRM_BUILD}"
        ninja -C "${LIBDRM_BUILD}" install

        # Minimal NDK AHardwareBuffer DMA-BUF shim implementing the subset of gbm/minigbm used
        # by virglrenderer Venus (vkr_physical_device.c + vkr_device_memory.c). Built after
        # libdrm so <drm_fourcc.h> is available in the sysroot include directory.
        mkdir -p "${SYSROOT}/include/minigbm" "${SYSROOT}/lib"
        cat > "${SYSROOT}/include/gbm.h" <<'EOF'
#ifndef CARACAL_AHB_GBM_H
#define CARACAL_AHB_GBM_H
#include <drm_fourcc.h>
#include <stdint.h>
struct gbm_device;
struct gbm_bo;
union gbm_bo_handle {
    void *ptr;
    int32_t s32;
    uint32_t u32;
    int64_t s64;
    uint64_t u64;
};
#define GBM_MAX_PLANES 4
#define GBM_FORMAT_R8 DRM_FORMAT_R8
#define GBM_FORMAT_RGB565 DRM_FORMAT_RGB565
#define GBM_FORMAT_XRGB8888 DRM_FORMAT_XRGB8888
#define GBM_FORMAT_ARGB8888 DRM_FORMAT_ARGB8888
#define GBM_FORMAT_XBGR8888 DRM_FORMAT_XBGR8888
#define GBM_FORMAT_ABGR8888 DRM_FORMAT_ABGR8888
#define GBM_FORMAT_XRGB2101010 DRM_FORMAT_XRGB2101010
#define GBM_FORMAT_ABGR2101010 DRM_FORMAT_ABGR2101010
#define GBM_FORMAT_XBGR16161616 DRM_FORMAT_XBGR16161616
#define GBM_FORMAT_ABGR16161616 DRM_FORMAT_ABGR16161616
#define GBM_FORMAT_XBGR16161616F DRM_FORMAT_XBGR16161616F
#define GBM_FORMAT_ABGR16161616F DRM_FORMAT_ABGR16161616F
#define GBM_FORMAT_NV12 DRM_FORMAT_NV12
#define GBM_FORMAT_YVU420 DRM_FORMAT_YVU420
#define GBM_BO_USE_SCANOUT (1u << 0)
#define GBM_BO_USE_CURSOR (1u << 1)
#define GBM_BO_USE_RENDERING (1u << 2)
#define GBM_BO_USE_LINEAR (1u << 4)
#define GBM_BO_USE_TEXTURING (1u << 5)
#define GBM_BO_USE_SW_READ_RARELY (1u << 10)
#define GBM_BO_USE_SW_READ_OFTEN (1u << 11)
#define GBM_BO_USE_SW_WRITE_RARELY (1u << 12)
#define GBM_BO_USE_SW_WRITE_OFTEN (1u << 13)
#define GBM_BO_USE_PROTECTED (1u << 14)
#define GBM_BO_USE_CAMERA_READ (1u << 15)
#define GBM_BO_USE_CAMERA_WRITE (1u << 16)
#define GBM_BO_USE_HW_VIDEO_DECODER (1u << 17)
#define GBM_BO_USE_HW_VIDEO_ENCODER (1u << 18)
#define GBM_BO_TRANSFER_READ (1u << 0)
#define GBM_BO_TRANSFER_WRITE (1u << 1)
enum gbm_bo_map_cache_mode {
    GBM_BO_MAP_CACHE_NONE = 0,
    GBM_BO_MAP_CACHE_CACHED = 1,
    GBM_BO_MAP_CACHE_UNCACHED = 2,
    GBM_BO_MAP_CACHE_WC = 3
};
enum gbm_bo_map_cache_mode gbm_bo_get_map_info(struct gbm_bo *bo);
struct gbm_device *gbm_create_device(int fd);
void gbm_device_destroy(struct gbm_device *gbm);
int gbm_device_get_fd(struct gbm_device *gbm);
const char *gbm_device_get_backend_name(struct gbm_device *gbm);
struct gbm_bo *gbm_bo_create(
    struct gbm_device *gbm,
    uint32_t width,
    uint32_t height,
    uint32_t format,
    uint32_t flags);
int gbm_bo_get_fd(struct gbm_bo *bo);
void gbm_bo_destroy(struct gbm_bo *bo);
void *gbm_bo_map(
    struct gbm_bo *bo,
    uint32_t x,
    uint32_t y,
    uint32_t width,
    uint32_t height,
    uint32_t flags,
    uint32_t *stride,
    void **map_data);
void gbm_bo_unmap(struct gbm_bo *bo, void *map_data);
struct gbm_device *gbm_bo_get_device(struct gbm_bo *bo);
uint32_t gbm_bo_get_width(struct gbm_bo *bo);
uint32_t gbm_bo_get_height(struct gbm_bo *bo);
uint32_t gbm_bo_get_format(struct gbm_bo *bo);
uint64_t gbm_bo_get_modifier(struct gbm_bo *bo);
int gbm_bo_get_plane_count(struct gbm_bo *bo);
uint32_t gbm_bo_get_stride_for_plane(struct gbm_bo *bo, int plane);
uint32_t gbm_bo_get_offset(struct gbm_bo *bo, int plane);
union gbm_bo_handle gbm_bo_get_handle_for_plane(struct gbm_bo *bo, int plane);
#endif
EOF
        cat > "${SYSROOT}/include/minigbm/minigbm_helpers.h" <<'EOF'
#ifndef CARACAL_AHB_MINIGBM_HELPERS_H
#define CARACAL_AHB_MINIGBM_HELPERS_H
struct gbm_device;
struct gbm_device *minigbm_create_default_device(int *out_fd);
#endif
EOF
        cat > "${WORK_DIR}/ahb_gbm.c" <<'EOF'
#include <android/hardware_buffer.h>
#include <errno.h>
#include <fcntl.h>
#include <gbm.h>
#include <minigbm/minigbm_helpers.h>
#include <stdint.h>
#include <unistd.h>

typedef struct native_handle {
    int version;
    int numFds;
    int numInts;
    int data[0];
} native_handle_t;

extern const native_handle_t *AHardwareBuffer_getNativeHandle(const AHardwareBuffer *buffer);

struct gbm_device *minigbm_create_default_device(int *out_fd) {
    if (out_fd) {
        *out_fd = -1;
    }
    return (struct gbm_device *)(uintptr_t)1;
}

struct gbm_bo *gbm_bo_create(
    struct gbm_device *gbm,
    uint32_t width,
    uint32_t height,
    uint32_t format,
    uint32_t flags) {
    (void)gbm;
    (void)format;
    (void)flags;
    if (width == 0) {
        return NULL;
    }
    AHardwareBuffer_Desc desc = {
        .width = width,
        .height = height ? height : 1u,
        .layers = 1u,
        .format = AHARDWAREBUFFER_FORMAT_BLOB,
        .usage = AHARDWAREBUFFER_USAGE_CPU_READ_OFTEN |
                 AHARDWAREBUFFER_USAGE_CPU_WRITE_OFTEN |
                 AHARDWAREBUFFER_USAGE_GPU_DATA_BUFFER,
        .stride = 0u,
        .rfu0 = 0u,
        .rfu1 = 0u,
    };
    AHardwareBuffer *ahb = NULL;
    if (AHardwareBuffer_allocate(&desc, &ahb) != 0 || !ahb) {
        desc.usage = AHARDWAREBUFFER_USAGE_CPU_READ_RARELY |
                     AHARDWAREBUFFER_USAGE_CPU_WRITE_RARELY |
                     AHARDWAREBUFFER_USAGE_GPU_DATA_BUFFER;
        ahb = NULL;
        if (AHardwareBuffer_allocate(&desc, &ahb) != 0 || !ahb) {
            return NULL;
        }
    }
    return (struct gbm_bo *)ahb;
}

int gbm_bo_get_fd(struct gbm_bo *bo) {
    if (!bo) {
        return -EINVAL;
    }
    const native_handle_t *nh = AHardwareBuffer_getNativeHandle((const AHardwareBuffer *)bo);
    if (!nh || nh->numFds <= 0 || nh->data[0] < 0) {
        return -EINVAL;
    }
    int dup_fd = fcntl(nh->data[0], F_DUPFD_CLOEXEC, 0);
    if (dup_fd < 0) {
        return -errno;
    }
    return dup_fd;
}

void gbm_bo_destroy(struct gbm_bo *bo) {
    if (bo) {
        AHardwareBuffer_release((AHardwareBuffer *)bo);
    }
}

enum gbm_bo_map_cache_mode gbm_bo_get_map_info(struct gbm_bo *bo) {
    (void)bo;
    return GBM_BO_MAP_CACHE_CACHED;
}
struct gbm_device *gbm_create_device(int fd) {
    (void)fd;
    return (struct gbm_device *)(uintptr_t)1;
}

void gbm_device_destroy(struct gbm_device *gbm) { (void)gbm; }
int gbm_device_get_fd(struct gbm_device *gbm) { (void)gbm; return -1; }
const char *gbm_device_get_backend_name(struct gbm_device *gbm) { (void)gbm; return "caracal-ahb"; }
void *gbm_bo_map(
    struct gbm_bo *bo,
    uint32_t x,
    uint32_t y,
    uint32_t width,
    uint32_t height,
    uint32_t flags,
    uint32_t *stride,
    void **map_data) {
    (void)bo; (void)x; (void)y; (void)width; (void)height; (void)flags;
    if (stride) *stride = 0u;
    if (map_data) *map_data = NULL;
    return NULL;
}
void gbm_bo_unmap(struct gbm_bo *bo, void *map_data) { (void)bo; (void)map_data; }
struct gbm_device *gbm_bo_get_device(struct gbm_bo *bo) { (void)bo; return (struct gbm_device *)(uintptr_t)1; }
uint32_t gbm_bo_get_width(struct gbm_bo *bo) {
    if (!bo) return 0u;
    AHardwareBuffer_Desc d;
    AHardwareBuffer_describe((const AHardwareBuffer *)bo, &d);
    return d.width;
}
uint32_t gbm_bo_get_height(struct gbm_bo *bo) {
    if (!bo) return 0u;
    AHardwareBuffer_Desc d;
    AHardwareBuffer_describe((const AHardwareBuffer *)bo, &d);
    return d.height;
}
uint32_t gbm_bo_get_format(struct gbm_bo *bo) { (void)bo; return GBM_FORMAT_R8; }
uint64_t gbm_bo_get_modifier(struct gbm_bo *bo) { (void)bo; return DRM_FORMAT_MOD_LINEAR; }
int gbm_bo_get_plane_count(struct gbm_bo *bo) { (void)bo; return 1; }
uint32_t gbm_bo_get_stride_for_plane(struct gbm_bo *bo, int plane) {
    (void)plane;
    return gbm_bo_get_width(bo);
}
uint32_t gbm_bo_get_offset(struct gbm_bo *bo, int plane) { (void)bo; (void)plane; return 0u; }
union gbm_bo_handle gbm_bo_get_handle_for_plane(struct gbm_bo *bo, int plane) {
    (void)bo; (void)plane;
    union gbm_bo_handle h = { .u64 = 0u };
    return h;
}
EOF
        "${TOOLCHAIN}/bin/${TRIPLE}${ANDROID_API}-clang" -O2 -fPIC \
            -I"${SYSROOT}/include" -I"${SYSROOT}/include/libdrm" \
            -c "${WORK_DIR}/ahb_gbm.c" -o "${WORK_DIR}/ahb_gbm.o"
        "${TOOLCHAIN}/bin/llvm-ar" rcs "${SYSROOT}/lib/libcaracal_ahb_gbm.a" "${WORK_DIR}/ahb_gbm.o"
        cat > "${SYSROOT}/lib/pkgconfig/gbm.pc" <<EOF
Name: gbm
Description: Caracal Android AHardwareBuffer DMA-BUF GBM Shim
Version: 24.0.0
Cflags: -I${SYSROOT}/include -I${SYSROOT}/include/libdrm -DMINIGBM=1 -DMINIGBM_HAS_GBM_BO_GET_MAP_INFO=1
Libs: -L${SYSROOT}/lib -lcaracal_ahb_gbm -landroid
EOF

        # 2. Static MIT libepoxy (EGL enabled, GLX/X11 disabled).
        LIBEPOXY_TAR="libepoxy-${LIBEPOXY_VERSION}.tar.gz"
        fetch_and_unpack \
            "https://github.com/anholt/libepoxy/archive/refs/tags/${LIBEPOXY_VERSION}.tar.gz" \
            "${LIBEPOXY_TAR}" \
            "${LIBEPOXY_SHA256}" \
            "libepoxy-${LIBEPOXY_VERSION}"
        LIBEPOXY_BUILD="${WORK_DIR}/build-libepoxy"
        rm -rf "${LIBEPOXY_BUILD}"
        meson setup "${LIBEPOXY_BUILD}" "${WORK_DIR}/libepoxy-${LIBEPOXY_VERSION}" \
            --cross-file "${CROSS_FILE}" \
            --default-library=static \
            --buildtype=release \
            --prefix="${SYSROOT}" \
            --libdir=lib \
            -Ddocs=false \
            -Dglx=no \
            -Degl=yes \
            -Dx11=false \
            -Dtests=false
        ninja -C "${LIBEPOXY_BUILD}"
        ninja -C "${LIBEPOXY_BUILD}" install
    fi

    MESON_ARGS+=(--cross-file "${CROSS_FILE}")
else
    MESON_ARGS+=(-Dplatforms=auto -Dminigbm_allocation=false)
fi

if [[ -n "${VIRGL_SRC_DIR:-}" ]]; then
    SRC_DIR="${VIRGL_SRC_DIR}"
else
    VIRGL_TAR="virglrenderer-${VIRGL_VERSION}.tar.gz"
    fetch_and_unpack \
        "https://gitlab.freedesktop.org/virgl/virglrenderer/-/archive/${VIRGL_VERSION}/${VIRGL_TAR}" \
        "${VIRGL_TAR}" \
        "${VIRGL_SHA256}" \
        "virglrenderer-${VIRGL_VERSION}"
    SRC_DIR="${WORK_DIR}/virglrenderer-${VIRGL_VERSION}"
fi

# virglrenderer 1.1.1 destroys dev->object_mutex before calling vkr_device_object_destroy(),
# which locks that mutex. Android Bionic Fortify aborts with AbortOnDestroyedMutex (SIGABRT)
# whenever a Vulkan/Zink client exits with live objects.
python3 - "${SRC_DIR}/src/venus/vkr_device.c" <<'PY'
import sys
path = sys.argv[1]
src = open(path, "r", encoding="utf-8").read()
old = """   mtx_destroy(&dev->object_mutex);

   if (!list_is_empty(&dev->objects)) {
      list_for_each_entry_safe (struct vkr_object, obj, &dev->objects, track_head)
         vkr_device_object_destroy(ctx, dev, obj);
   }"""
new = """   if (!list_is_empty(&dev->objects)) {
      list_for_each_entry_safe (struct vkr_object, obj, &dev->objects, track_head)
         vkr_device_object_destroy(ctx, dev, obj);
   }

   mtx_destroy(&dev->object_mutex);"""
if new in src:
    print("vkr_device.c object_mutex patch already applied")
elif old in src:
    open(path, "w", encoding="utf-8").write(src.replace(old, new, 1))
    print("Patched vkr_device.c to destroy object_mutex after object teardown")
else:
    raise SystemExit(f"error: failed to locate object_mutex teardown block in {path}")
PY

BUILD_DIR="${WORK_DIR}/build-virglrenderer"
rm -rf "${BUILD_DIR}"
echo "Configuring virglrenderer Venus vtest server (${TARGET})..."
meson setup "${BUILD_DIR}" "${SRC_DIR}" "${MESON_ARGS[@]}"
echo "Building virglrenderer (${TARGET})..."
ninja -C "${BUILD_DIR}"

VTEST_BIN="$(find "${BUILD_DIR}" -maxdepth 3 -type f -name 'virgl_test_server' | head -n1 || true)"
RENDER_BIN="$(find "${BUILD_DIR}" -maxdepth 3 -type f -name 'virgl_render_server' | head -n1 || true)"
if [[ -z "${VTEST_BIN}" || -z "${RENDER_BIN}" ]]; then
    echo "error: expected virgl_test_server and virgl_render_server under ${BUILD_DIR}" >&2
    exit 1
fi

OUT_VTEST="${OUT_DIR}/libcaracal_virgl_server.so"
OUT_RENDER="${OUT_DIR}/libcaracal_virgl_render_server.so"
SYMBOLS_DIR="${OUT_DIR}/symbols"
mkdir -p "${SYMBOLS_DIR}"
cp -f "${VTEST_BIN}" "${SYMBOLS_DIR}/libcaracal_virgl_server.so"
cp -f "${RENDER_BIN}" "${SYMBOLS_DIR}/libcaracal_virgl_render_server.so"
cp -f "${VTEST_BIN}" "${OUT_VTEST}"
cp -f "${RENDER_BIN}" "${OUT_RENDER}"

STRIP_BIN=""
if [[ "${TARGET}" == android-* && -x "${TOOLCHAIN}/bin/llvm-strip" ]]; then
    STRIP_BIN="${TOOLCHAIN}/bin/llvm-strip"
elif command -v strip >/dev/null 2>&1; then
    STRIP_BIN="$(command -v strip)"
fi
if [[ -n "${STRIP_BIN}" ]]; then
    "${STRIP_BIN}" --strip-unneeded "${OUT_VTEST}" "${OUT_RENDER}"
fi
chmod 0755 "${OUT_VTEST}" "${OUT_RENDER}"

if [[ -z "${READELF_BIN}" ]]; then
    READELF_BIN="$(command -v readelf || command -v llvm-readelf || true)"
fi
if [[ -n "${READELF_BIN}" ]]; then
    for bin_file in "${OUT_VTEST}" "${OUT_RENDER}"; do
        if "${READELF_BIN}" -d "${bin_file}" 2>/dev/null | grep -qi 'libLLVM'; then
            echo "error: ${bin_file} unexpectedly links libLLVM (violates MIT-only policy)" >&2
            exit 1
        fi
        if [[ "${TARGET}" == android-* ]]; then
            bad_aligns="$("${READELF_BIN}" -W -l "${bin_file}" | awk '/^[[:space:]]*LOAD[[:space:]]/{print $NF}' | while read -r al; do
                dec="$(printf '%d' "${al}" 2>/dev/null || echo 0)"
                if [[ "${dec}" -lt 16384 ]]; then
                    echo "${al}"
                fi
            done)"
            if [[ -n "${bad_aligns}" ]]; then
                echo "error: ${bin_file} has PT_LOAD alignment < 0x4000 (16 KB): ${bad_aligns}" >&2
                exit 1
            fi
            echo "DT_NEEDED for $(basename "${bin_file}"):"
            "${READELF_BIN}" -d "${bin_file}" | grep NEEDED || true
        fi
    done
fi

{
    sha256_file "${OUT_VTEST}"
    sha256_file "${OUT_RENDER}"
} | tee "${OUT_DIR}/SHA256SUMS"

if [[ "${STAGE_ANDROID}" == "1" && "${TARGET}" == android-* ]]; then
    JNI_DIR="${REPO_ROOT}/android/app/src/main/jniLibs/${JNI_ABI}"
    mkdir -p "${JNI_DIR}"
    cp -f "${OUT_VTEST}" "${JNI_DIR}/libcaracal_virgl_server.so"
    cp -f "${OUT_RENDER}" "${JNI_DIR}/libcaracal_virgl_render_server.so"
    chmod 0755 "${JNI_DIR}/libcaracal_virgl_server.so" "${JNI_DIR}/libcaracal_virgl_render_server.so"
    echo "Staged for APK jniLibs: ${JNI_DIR}/libcaracal_virgl_{server,render_server}.so"
fi
echo "Done: ${OUT_VTEST} and ${OUT_RENDER}"
