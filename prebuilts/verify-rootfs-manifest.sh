#!/bin/sh
set -eu

PREBUILTS_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
MANIFEST_FILE="${1:-${PREBUILTS_DIR}/rootfs-manifest.json}"
SIG_FILE="${2:-${PREBUILTS_DIR}/rootfs-manifest.sig}"
PUBKEY_FILE="${3:-${PREBUILTS_DIR}/rootfs-pubkey.ed25519}"

for required in "$MANIFEST_FILE" "$SIG_FILE" "$PUBKEY_FILE"; do
  if [ ! -f "$required" ]; then
    echo "verify-rootfs-manifest: missing file: $required" >&2
    exit 1
  fi
done

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT HUP INT TERM

PUB_DER="${TMP_DIR}/pubkey.der"
SIG_BIN="${TMP_DIR}/rootfs-manifest.sig.bin"

openssl base64 -d -A -in "$PUBKEY_FILE" -out "$PUB_DER"
openssl base64 -d -A -in "$SIG_FILE" -out "$SIG_BIN"

SIG_SIZE="$(wc -c < "$SIG_BIN" | tr -d ' ')"
if [ "$SIG_SIZE" -ne 64 ]; then
  echo "verify-rootfs-manifest: expected 64-byte raw Ed25519 signature, got ${SIG_SIZE}" >&2
  exit 1
fi

openssl pkeyutl -verify -pubin -keyform DER -inkey "$PUB_DER" -rawin \
  -in "$MANIFEST_FILE" -sigfile "$SIG_BIN"

if command -v python3 >/dev/null 2>&1; then
  python3 - "$MANIFEST_FILE" <<'PY'
import json
import re
import sys

path = sys.argv[1]
sha_re = re.compile(r"^[0-9a-f]{64}$")
with open(path, "r", encoding="utf-8") as fh:
    doc = json.load(fh)

if doc.get("manifestVersion") != 1:
    raise SystemExit(f"Unsupported manifestVersion: {doc.get('manifestVersion')}")
base_images = doc.get("baseImages")
if not isinstance(base_images, dict) or not base_images:
    raise SystemExit("baseImages must be a non-empty object")
for img_id, img in base_images.items():
    artifacts = img.get("artifacts")
    if not isinstance(artifacts, dict) or not artifacts:
        raise SystemExit(f"baseImages.{img_id}.artifacts must be non-empty")
    for arch, art in artifacts.items():
        urls = art.get("urls")
        if not isinstance(urls, list) or not urls:
            raise SystemExit(f"baseImages.{img_id}.artifacts.{arch}.urls must be non-empty")
        sha = str(art.get("sha256", "")).lower()
        if not sha_re.match(sha):
            raise SystemExit(f"Invalid sha256 for {img_id}/{arch}: {sha}")
        size = art.get("sizeBytes")
        if not isinstance(size, int) or size <= 0:
            raise SystemExit(f"Invalid sizeBytes for {img_id}/{arch}: {size}")
        for chunk_sha in art.get("chunkSha256", []):
            if not sha_re.match(str(chunk_sha).lower()):
                raise SystemExit(f"Invalid chunkSha256 for {img_id}/{arch}: {chunk_sha}")

runtime_packs = doc.get("runtimePacks", {})
if not isinstance(runtime_packs, dict):
    raise SystemExit("runtimePacks must be an object")
for pack_id, pack in runtime_packs.items():
    for arch, art in pack.get("artifacts", {}).items():
        sha = str(art.get("sha256", "")).lower()
        if not sha_re.match(sha):
            raise SystemExit(f"Invalid sha256 for pack {pack_id}/{arch}: {sha}")
PY
fi

KEYRING_FILE="${PREBUILTS_DIR}/rootfs-keyring.json"
if [ -f "$KEYRING_FILE" ] && command -v python3 >/dev/null 2>&1; then
  python3 - "$KEYRING_FILE" "$PUBKEY_FILE" <<'PY'
import json
import sys

keyring_path, pubkey_path = sys.argv[1], sys.argv[2]
with open(keyring_path, "r", encoding="utf-8") as fh:
    doc = json.load(fh)
with open(pubkey_path, "r", encoding="utf-8") as fh:
    pubkey = fh.read().strip()

keys = doc.get("keys")
revoked = set(doc.get("revokedKeyIds", []))
if not isinstance(keys, dict) or not keys:
    raise SystemExit("verify-rootfs-manifest: rootfs-keyring.json must define non-empty 'keys'")
matching = [kid for kid, val in keys.items() if str(val).strip() == pubkey and kid not in revoked]
if not matching:
    raise SystemExit("verify-rootfs-manifest: rootfs-pubkey.ed25519 missing or revoked in keyring")
PY
fi

echo "verify-rootfs-manifest: OK (${MANIFEST_FILE})"
