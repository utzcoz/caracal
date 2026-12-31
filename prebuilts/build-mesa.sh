#!/usr/bin/env bash
set -euo pipefail

# Reproducible build skeleton for Debian 13 (trixie) Mesa with Zink + Freedreno/Virtio Vulkan.
# License policy: MIT-only configuration (-Dllvm=disabled, -Dvideo-codecs=). Do not enable
# GPL/patent-encumbered codecs or link libLLVM into redistributed Mesa tarballs.
# Usage:
#   MESA_VERSION=25.0.0 MESA_SHA256=<64-hex> ./prebuilts/build-mesa.sh [amd64|arm64]
# Optional env:
#   MESA_SRC_DIR             Use an existing unpacked Mesa source tree instead of downloading.
#   CROSS_FILE               Path to a Meson cross file when cross-compiling.
#   OUT_DIR                  Output artifact directory (default: prebuilts/out/mesa-<arch>).
#   MESA_SIGN_KEY            Optional path to an Ed25519 private key PEM to emit .sig.
#   MESA_SIGN_KID            Optional keyring key ID (emits kid:<id>:<base64> signature format).
#   MESA_MANIFEST_EXPIRES_AT Optional ISO-8601 UTC expiry emitted as "expiresAt" in manifest.
#   STAGE_APK                Set to 1 (or pass --stage-apk) to stage pack into build/mesa/<arch>/.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
STAGE_APK="${STAGE_APK:-0}"
ARCH="arm64"
for arg in "$@"; do
    case "${arg}" in
        --stage-apk) STAGE_APK=1 ;;
        amd64|arm64) ARCH="${arg}" ;;
        *)
            echo "error: unsupported argument '${arg}' (expected amd64, arm64, or --stage-apk)" >&2
            exit 1
            ;;
    esac
done
MESA_VERSION="${MESA_VERSION:-25.0.0}"
MESA_SHA256="${MESA_SHA256:-96a53501fd59679654273258c6c6a1055a20e352ee1429f0b123516c7190e5b0}"
OUT_DIR="${OUT_DIR:-${SCRIPT_DIR}/out/mesa-${ARCH}}"
WORK_DIR="${WORK_DIR:-${SCRIPT_DIR}/work/mesa-${ARCH}}"
CACHE_DIR="${CACHE_DIR:-${SCRIPT_DIR}/cache}"
SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-1735689600}"
export SOURCE_DATE_EPOCH

case "${ARCH}" in
    amd64|arm64) ;;
    *)
        echo "error: unsupported arch '${ARCH}' (expected amd64 or arm64)" >&2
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

if [[ -n "${MESA_SRC_DIR:-}" ]]; then
    SRC_DIR="${MESA_SRC_DIR}"
else
    TARBALL="mesa-${MESA_VERSION}.tar.xz"
    TARBALL_PATH="${CACHE_DIR}/${TARBALL}"
    MESA_URL="https://archive.mesa3d.org/${TARBALL}"
    if [[ "${MESA_SHA256}" == REPLACE_WITH_* ]]; then
        echo "error: set MESA_SHA256 to the pinned SHA-256 for ${TARBALL} (or pass MESA_SRC_DIR)" >&2
        exit 1
    fi
    if [[ ! -f "${TARBALL_PATH}" ]]; then
        curl --fail --location --retry 3 --output "${TARBALL_PATH}" "${MESA_URL}"
    fi
    verify_sha256 "${MESA_SHA256}" "${TARBALL_PATH}"
    rm -rf "${WORK_DIR}/mesa-${MESA_VERSION}"
    tar -xf "${TARBALL_PATH}" -C "${WORK_DIR}"
    SRC_DIR="${WORK_DIR}/mesa-${MESA_VERSION}"
fi

BUILD_DIR="${WORK_DIR}/build"
MESON_ARGS=(
    --buildtype=release
    --prefix=/usr/local/lib/caracal/mesa
    -Dlibdir=lib
    -Dplatforms=wayland,x11
    -Dgallium-drivers=zink,softpipe
    -Dglx=dri
    -Degl=enabled
    -Dgles1=disabled
    -Dgles2=enabled
    -Dopengl=true
    -Dvideo-codecs=
    -Dllvm=disabled
    -Dbuild-tests=false
)
if [[ "${ARCH}" == "arm64" ]]; then
    MESON_ARGS+=(
        -Dvulkan-drivers=freedreno,virtio
        -Dfreedreno-kmds=kgsl
    )
    VK_ICD_JSON=$'    "share/vulkan/icd.d/virtio_icd.json",\n    "share/vulkan/icd.d/freedreno_icd.json"'
else
    MESON_ARGS+=(
        -Dvulkan-drivers=virtio
    )
    VK_ICD_JSON='    "share/vulkan/icd.d/virtio_icd.json"'
fi

if [[ -n "${CROSS_FILE:-}" ]]; then
    MESON_ARGS+=(--cross-file "${CROSS_FILE}")
fi

echo "Configuring Mesa (${ARCH})..."
meson setup "${BUILD_DIR}" "${SRC_DIR}" "${MESON_ARGS[@]}"
echo "Building Mesa (${ARCH})..."
ninja -C "${BUILD_DIR}"
echo "Installing Mesa (${ARCH}) to ${OUT_DIR}/sysroot..."
rm -rf "${OUT_DIR}/sysroot"
DESTDIR="${OUT_DIR}/sysroot" ninja -C "${BUILD_DIR}" install

PACK_ROOT="${OUT_DIR}/sysroot/usr/local/lib/caracal/mesa"
if [[ ! -d "${PACK_ROOT}" ]]; then
    echo "error: expected Mesa install prefix at ${PACK_ROOT}" >&2
    exit 1
fi

ICD_DIR="${PACK_ROOT}/share/vulkan/icd.d"
ensure_icd_alias() {
    local canonical="$1"
    local glob_pat="$2"
    if [[ ! -e "${ICD_DIR}/${canonical}" ]]; then
        local match
        match="$(find "${ICD_DIR}" -maxdepth 1 -type f -name "${glob_pat}" | head -n 1 || true)"
        if [[ -n "${match}" ]]; then
            ln -sf "$(basename "${match}")" "${ICD_DIR}/${canonical}"
        fi
    fi
    if [[ ! -e "${ICD_DIR}/${canonical}" ]]; then
        echo "error: missing Vulkan ICD ${ICD_DIR}/${canonical}" >&2
        exit 1
    fi
}
ensure_icd_alias "virtio_icd.json" "virtio_icd.*.json"
if [[ "${ARCH}" == "arm64" ]]; then
    ensure_icd_alias "freedreno_icd.json" "freedreno_icd.*.json"
fi

if command -v readelf >/dev/null 2>&1 || command -v llvm-readelf >/dev/null 2>&1 || command -v aarch64-linux-gnu-readelf >/dev/null 2>&1; then
    READELF_BIN="$(command -v readelf || command -v llvm-readelf || command -v aarch64-linux-gnu-readelf)"
    while IFS= read -r -d '' so; do
        if "${READELF_BIN}" -d "${so}" 2>/dev/null | grep -qi 'libLLVM'; then
            echo "error: ${so} unexpectedly links libLLVM (violates MIT-only Mesa policy)" >&2
            exit 1
        fi
    done < <(find "${PACK_ROOT}" -type f -name '*.so*' -print0)
fi

GNU_TAR="$(resolve_gnu_tar)"
ARCHIVE_XZ="${OUT_DIR}/caracal-mesa-${MESA_VERSION}-${ARCH}.tar.xz"
ARCHIVE_GZ="${OUT_DIR}/caracal-mesa-${MESA_VERSION}-${ARCH}.tar.gz"
"${GNU_TAR}" --sort=name --mtime="@${SOURCE_DATE_EPOCH}" --owner=0 --group=0 --numeric-owner \
    -C "${PACK_ROOT}" -cJf "${ARCHIVE_XZ}" .
"${GNU_TAR}" --sort=name --mtime="@${SOURCE_DATE_EPOCH}" --owner=0 --group=0 --numeric-owner \
    -C "${PACK_ROOT}" -czf "${ARCHIVE_GZ}" .

SHA_XZ_LINE="$(sha256_file "${ARCHIVE_XZ}")"
SHA_GZ_LINE="$(sha256_file "${ARCHIVE_GZ}")"
printf '%s\n%s\n' "${SHA_XZ_LINE}" "${SHA_GZ_LINE}" | tee "${OUT_DIR}/SHA256SUMS"
ARCHIVE_XZ_SHA="${SHA_XZ_LINE%% *}"
ARCHIVE_GZ_SHA="${SHA_GZ_LINE%% *}"
ARCHIVE_GZ_BYTES="$(wc -c < "${ARCHIVE_GZ}" | tr -d '[:space:]')"
EXPIRES_LINE=""
if [[ -n "${MESA_MANIFEST_EXPIRES_AT:-}" ]]; then
    EXPIRES_LINE="  \"expiresAt\": \"${MESA_MANIFEST_EXPIRES_AT}\","$'\n'
fi
cat > "${OUT_DIR}/mesa-manifest.json" <<EOF
{
  "version": "${MESA_VERSION}",
  "arch": "${ARCH}",
  "archive": "caracal-mesa-${MESA_VERSION}-${ARCH}.tar.gz",
  "sha256": "${ARCHIVE_GZ_SHA}",
  "sizeBytes": ${ARCHIVE_GZ_BYTES},
  "archiveXz": "caracal-mesa-${MESA_VERSION}-${ARCH}.tar.xz",
  "sha256Xz": "${ARCHIVE_XZ_SHA}",
${EXPIRES_LINE}  "installPrefix": "/usr/local/lib/caracal/mesa",
  "vkIcdPaths": [
${VK_ICD_JSON}
  ]
}
EOF
if [[ -n "${MESA_SIGN_KEY:-}" ]]; then
    if [[ ! -f "${MESA_SIGN_KEY}" ]]; then
        echo "error: MESA_SIGN_KEY file not found: ${MESA_SIGN_KEY}" >&2
        exit 1
    fi
    SIG_B64="$(openssl pkeyutl -sign -inkey "${MESA_SIGN_KEY}" -rawin \
        -in "${OUT_DIR}/mesa-manifest.json" | openssl base64 -A)"
    if [[ -n "${MESA_SIGN_KID:-}" ]]; then
        printf 'kid:%s:%s\n' "${MESA_SIGN_KID}" "${SIG_B64}" > "${OUT_DIR}/mesa-manifest.json.sig"
    else
        printf '%s\n' "${SIG_B64}" > "${OUT_DIR}/mesa-manifest.json.sig"
    fi
    echo "Signed: ${OUT_DIR}/mesa-manifest.json.sig"
fi
if [[ "${STAGE_APK}" == "1" ]]; then
    APK_STAGE_DIR="${REPO_ROOT}/build/mesa/${ARCH}"
    mkdir -p "${APK_STAGE_DIR}"
    cp -f "${ARCHIVE_GZ}" "${APK_STAGE_DIR}/mesa-pack.tar.gz"
    cp -f "${OUT_DIR}/mesa-manifest.json" "${APK_STAGE_DIR}/mesa-manifest.json"
    echo "Staged for APK bundling: ${APK_STAGE_DIR}/mesa-pack.tar.gz"
fi
echo "Done: ${ARCHIVE_XZ} and ${ARCHIVE_GZ}"
