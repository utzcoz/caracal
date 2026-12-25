#!/bin/sh
set -eu

CATALOG_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
CATALOG_FILE="${1:-${CATALOG_DIR}/catalog.json}"
SIG_FILE="${2:-${CATALOG_DIR}/catalog.sig}"
PUBKEY_FILE="${3:-${CATALOG_DIR}/pubkey.ed25519}"

for required in "$CATALOG_FILE" "$SIG_FILE" "$PUBKEY_FILE"; do
  if [ ! -f "$required" ]; then
    echo "verify-catalog: missing file: $required" >&2
    exit 1
  fi
done

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT HUP INT TERM

PUB_DER="${TMP_DIR}/pubkey.der"
SIG_BIN="${TMP_DIR}/catalog.sig.bin"

openssl base64 -d -A -in "$PUBKEY_FILE" -out "$PUB_DER"
openssl base64 -d -A -in "$SIG_FILE" -out "$SIG_BIN"

SIG_SIZE="$(wc -c < "$SIG_BIN" | tr -d ' ')"
if [ "$SIG_SIZE" -ne 64 ]; then
  echo "verify-catalog: expected 64-byte raw Ed25519 signature, got ${SIG_SIZE}" >&2
  exit 1
fi

openssl pkeyutl -verify -pubin -keyform DER -inkey "$PUB_DER" -rawin -in "$CATALOG_FILE" -sigfile "$SIG_BIN"
