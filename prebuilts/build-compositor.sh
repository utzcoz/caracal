#!/usr/bin/env bash
set -euo pipefail

# Build release binaries for caracal-compositor and caracal-shim and emit SHA-256 sums.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
OUT_DIR="${OUT_DIR:-${SCRIPT_DIR}/out/compositor}"
SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-1735689600}"
export SOURCE_DATE_EPOCH

mkdir -p "${OUT_DIR}"

ARCH="${1:-$(uname -m)}"
case "${ARCH}" in
    x86_64|amd64)
        MUSL_TRIPLE="x86_64-unknown-linux-musl"
        ;;
    aarch64|arm64)
        MUSL_TRIPLE="aarch64-unknown-linux-musl"
        ;;
    *)
        echo "error: unsupported arch '${ARCH}' (expected x86_64 or aarch64)" >&2
        exit 1
        ;;
esac

echo "Building static musl caracal-compositor and no_std caracal-shim (release)..."
(
    cd "${REPO_ROOT}"
    if [[ "${MUSL_TRIPLE}" == "x86_64-unknown-linux-musl" ]]; then
        CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
            RUSTFLAGS="-C linker-flavor=ld.lld -C link-self-contained=yes -C target-feature=+crt-static" \
            cargo build --release --target "${MUSL_TRIPLE}" \
            -p caracal-compositor --bin caracal-compositor --bin caracal-audio-fwd --bin caracal-sudo
    else
        CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
            RUSTFLAGS="-C linker-flavor=ld.lld -C link-self-contained=yes -C target-feature=+crt-static" \
            cargo build --release --target "${MUSL_TRIPLE}" \
            -p caracal-compositor --bin caracal-compositor --bin caracal-audio-fwd --bin caracal-sudo
    fi
    RUSTFLAGS="-C link-arg=-Wl,--as-needed" cargo build --release -p caracal-shim --lib
)

TARGET_DIR="${CARGO_TARGET_DIR:-${REPO_ROOT}/target}"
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

SUMS_FILE="${OUT_DIR}/SHA256SUMS"
: > "${SUMS_FILE}"

for entry in \
    "${MUSL_TRIPLE}/release/caracal-compositor:caracal-compositor" \
    "${MUSL_TRIPLE}/release/caracal-audio-fwd:caracal-audio-fwd" \
    "${MUSL_TRIPLE}/release/caracal-sudo:caracal-sudo" \
    "release/libcaracal_shim.so:libcaracal_shim.so"; do
    SRC="${TARGET_DIR}/${entry%%:*}"
    DST="${OUT_DIR}/${entry##*:}"
    if [[ -f "${SRC}" ]]; then
        cp -f "${SRC}" "${DST}"
        sha256_file "${DST}" >> "${SUMS_FILE}"
    else
        echo "warning: expected release artifact not found: ${SRC}" >&2
    fi
done

echo "SHA-256 checksums written to ${SUMS_FILE}:"
cat "${SUMS_FILE}"
