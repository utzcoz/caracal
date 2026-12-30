#!/usr/bin/env bash
set -euo pipefail

# Build release binaries for caracal-compositor and caracal-shim and emit SHA-256 sums.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
OUT_DIR="${OUT_DIR:-${SCRIPT_DIR}/out/compositor}"
SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-1735689600}"
export SOURCE_DATE_EPOCH

mkdir -p "${OUT_DIR}"

echo "Building caracal-compositor and caracal-shim (release)..."
(
    cd "${REPO_ROOT}"
    cargo build --release -p caracal-compositor
    RUSTFLAGS="-C link-arg=-Wl,--as-needed" cargo build --release -p caracal-shim --lib
)

TARGET_DIR="${CARGO_TARGET_DIR:-${REPO_ROOT}/target}/release"
BINS=(
    "caracal-compositor"
    "caracal-audio-fwd"
    "libcaracal_shim.so"
)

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

for bin in "${BINS[@]}"; do
    SRC="${TARGET_DIR}/${bin}"
    if [[ -f "${SRC}" ]]; then
        cp -f "${SRC}" "${OUT_DIR}/${bin}"
        sha256_file "${OUT_DIR}/${bin}" >> "${SUMS_FILE}"
    else
        echo "warning: expected release artifact not found: ${SRC}" >&2
    fi
done

echo "SHA-256 checksums written to ${SUMS_FILE}:"
cat "${SUMS_FILE}"
