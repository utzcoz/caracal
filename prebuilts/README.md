# Caracal Reproducible Prebuilts

This directory contains pinned, reproducible build scripts and checksum
templates for the three guest/host artifacts shipped with Caracal:

1. **Mesa (Zink + Freedreno/Virtio Vulkan ICDs)** — `build-mesa.sh` (supports optional `MESA_SIGN_KEY` for `mesa-manifest.json.sig`)
2. **Compositor & Guest Helpers (`caracal-compositor`, `caracal-audio-fwd`, `caracal-xdg-portal`, `caracal-sudo`)** — `build-compositor.sh`
3. **Caracal Guest Overlay & Signed Rootfs Manifest (`amd64` + `arm64`)** — `build-rootfs.sh`, `rootfs-manifest.json`, `rootfs-manifest.sig`, `rootfs-pubkey.ed25519`, `verify-rootfs-manifest.sh`

## Integrity & Reproducibility Policy

- Every upstream tarball, container digest, and output artifact is pinned by
  SHA-256 (see `SHA256SUMS.template`).
- Standalone guest helpers (`caracal-compositor`, `caracal-audio-fwd`, etc.) are
  pure Rust linked statically against `musl` (zero `DT_NEEDED`, zero
  `libc.so.6`, zero `libgcc_s.so.1`, zero `libwayland-*`/`libpixman-*`/`libffi`).
- `rootfs-manifest.json` is signed with raw 64-byte Ed25519 (`rootfs-manifest.sig`,
  base64-encoded) against the pinned SPKI DER base64 public key
  `rootfs-pubkey.ed25519` and verified by `./prebuilts/verify-rootfs-manifest.sh`.
- Optional `MESA_SIGN_KEY=/path/to/ed25519.pem` makes `build-mesa.sh` emit a
  detached base64 Ed25519 signature at `mesa-manifest.json.sig`.
- `libcaracal_shim.so` is retained as an optional host-side `#![no_std]`
  `MIT OR Apache-2.0` `cdylib` (zero `libgcc_s.so.1`) and is not bundled into
  APK guest-bins or injected via `LD_PRELOAD`.
- `build-rootfs.sh` defaults to `--overlay-only` (`caracal-overlay-<arch>.tar.zst`)
  so Debian GPL/LGPL binaries are never bundled by accident; combined Debian
  rootfs assembly requires the explicit `--with-debian-base` opt-in flag.
- All Caracal-managed artifacts install strictly under `/usr/local/`:
  `build-rootfs.sh` stages guest binaries under `/usr/local/{bin,lib}`, and
  `build-mesa.sh` configures `--prefix=/usr/local/lib/caracal/mesa`.
- Release builds use `SOURCE_DATE_EPOCH` and deterministic archive ordering
  where applicable.
- Copy `SHA256SUMS.template` to `SHA256SUMS` and populate verified digests when
  cutting a release tag.

## Quick Usage

```bash
# Cross-compile and stage Debian 13 arm64 guest binaries via Docker
./scripts/build-guest-arm64.sh

# Build static musl compositor/audio helpers + no_std shim and print SHA-256 sums
./prebuilts/build-compositor.sh x86_64

# Verify signed rootfs manifest
./prebuilts/verify-rootfs-manifest.sh

# Build Mesa Zink/Venus ICD skeleton (requires Meson, Ninja, cross/container toolchain)
MESA_VERSION=25.0.0 MESA_SHA256=<sha256> ./prebuilts/build-mesa.sh arm64

# Assemble overlay-only archive (default; zero Debian GPL/LGPL binaries)
./prebuilts/build-rootfs.sh amd64
./prebuilts/build-rootfs.sh arm64

# Optional local combined rootfs (requires matching Debian sources if redistributed)
DEBIAN_IMAGE_REF=debian:trixie-slim@sha256:<digest> ./prebuilts/build-rootfs.sh --with-debian-base amd64
```
