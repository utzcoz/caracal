# Caracal Reproducible Prebuilts

This directory contains pinned build scripts and checksum templates for five guest/host artifacts:

1. **Mesa `25.0.0` (Zink + Freedreno/Virtio ICDs)** — `build-mesa.sh`
   - Pinned SHA-256: `96a53501fd59679654273258c6c6a1055a20e352ee1429f0b123516c7190e5b0`.
   - Supports `--stage-apk` / `STAGE_APK=1` and optional signing via `MESA_SIGN_KEY`, `MESA_SIGN_KID`, and `MESA_MANIFEST_EXPIRES_AT`.
   - Used by `.github/workflows/build-mesa-packs.yml` and `.github/workflows/release.yml`.
2. **Venus `vtest` server (`libcaracal_virgl_server.so`, `libcaracal_virgl_render_server.so`)** — `build-virglrenderer.sh`
   - Builds an MIT-only Android cross-sysroot: static `libdrm 2.4.124`, `libepoxy 1.5.10`, and unpatched `virglrenderer 1.1.1`.
   - Links a static Android NDK `AHardwareBuffer` DMA-BUF `gbm` shim (`libcaracal_ahb_gbm.a`) with `-Dminigbm_allocation=true -Dvenus=true -Drender-server-worker=thread -Dvideo=false`, NDK `log/log.h` & `cutils/properties.h` shims, and 16 KB `PT_LOAD` alignment.
   - Uses only Android system `DT_NEEDED` libraries; supports `STAGE_ANDROID=1` and runs automatically in `release.yml`.
3. **APK GPU pack staging** — `stage-apk-gpu-packs.sh`
   - Stages Mesa packs at `build/mesa/<arch>/mesa-pack.tar.gz` (bundled uncompressed as `assets/mesa/<arch>/mesa-pack.tgz`) and virglrenderer servers under `android/app/src/main/jniLibs/<abi>/`.
   - Supports `--build-mesa`, `--build-virgl`, and `--build-all`.
4. **Compositor & guest helpers** — `build-compositor.sh`
   - Builds static `musl` binaries: `caracal-compositor`, `caracal-audio-fwd`, `caracal-xdg-portal`, and `caracal-sudo`.
5. **Guest overlay & signed rootfs manifest (`amd64` + `arm64`)** — `build-rootfs.sh`
   - Produces overlay-only archives by default alongside `rootfs-manifest.json`, `rootfs-manifest.sig`, `rootfs-pubkey.ed25519`, and `verify-rootfs-manifest.sh`.

## Integrity & Reproducibility Policy

- Every upstream tarball, container digest, and output artifact is pinned by SHA-256 (`SHA256SUMS.template`).
- Guest helpers (`caracal-compositor`, `caracal-audio-fwd`, `caracal-xdg-portal`, `caracal-sudo`) are pure Rust linked statically against `musl` (zero `DT_NEEDED`, zero `libc.so.6`, `libgcc_s.so.1`, `libwayland-*`, `libpixman-*`, or `libffi`).
- `rootfs-manifest.json` is signed with raw 64-byte Ed25519 (`rootfs-manifest.sig`, base64) against `rootfs-pubkey.ed25519` and checked by `./prebuilts/verify-rootfs-manifest.sh`.
- Optional `MESA_SIGN_KEY=/path/to/ed25519.pem` writes `mesa-manifest.json.sig`. Set `MESA_SIGN_KID=<id>` for `kid:<id>:<base64>` keyring format and `MESA_MANIFEST_EXPIRES_AT=<iso8601>` to emit `"expiresAt"`.
- `.github/workflows/build-mesa-packs.yml` builds MIT-only `amd64` and `arm64` Mesa packs in `debian:trixie-slim` on manual dispatch and optionally signs them with `secrets.MESA_SIGN_KEY_PEM`.
- `libcaracal_shim.so` is an optional host-side `#![no_std]` `MIT OR Apache-2.0` `cdylib` (zero `libgcc_s.so.1`). It is not bundled in APK guest-bins or injected via `LD_PRELOAD`.
- `build-rootfs.sh` defaults to `--overlay-only` (`caracal-overlay-<arch>.tar.zst`) so Debian GPL/LGPL binaries are not bundled by accident. Combined Debian rootfs assembly requires `--with-debian-base`.
- Caracal-managed artifacts install strictly under `/usr/local/`: `build-rootfs.sh` stages guest binaries in `/usr/local/{bin,lib}`, and `build-mesa.sh` uses `--prefix=/usr/local/lib/caracal/mesa`.
- Release builds use `SOURCE_DATE_EPOCH` and deterministic archive ordering where supported.
- Copy `SHA256SUMS.template` to `SHA256SUMS` and record verified digests when cutting a release tag.

## Quick Usage

```bash
# Cross-compile and stage Debian 13 arm64 guest binaries via Docker
./scripts/build-guest-arm64.sh

# Build static musl compositor/audio helpers + no_std shim and print SHA-256 sums
./prebuilts/build-compositor.sh x86_64

# Verify signed rootfs manifest
./prebuilts/verify-rootfs-manifest.sh

# Build Mesa 25.0.0 Zink/Venus ICD pack and stage for APK bundling
./prebuilts/build-mesa.sh arm64 --stage-apk

# Build in debian:trixie-slim Docker and stage all APK GPU packs
./prebuilts/stage-apk-gpu-packs.sh --build-mesa all

# Build MIT-only virglrenderer Venus vtest server + render server
STAGE_ANDROID=1 ./prebuilts/build-virglrenderer.sh android-arm64
STAGE_ANDROID=1 ./prebuilts/build-virglrenderer.sh android-x86_64

# Build and stage both Mesa packs and virglrenderer servers
./prebuilts/stage-apk-gpu-packs.sh --build-all

# Assemble overlay-only archive (default; zero Debian GPL/LGPL binaries)
./prebuilts/build-rootfs.sh amd64
./prebuilts/build-rootfs.sh arm64

# Optional local combined rootfs (requires matching Debian sources if redistributed)
DEBIAN_IMAGE_REF=debian:trixie-slim@sha256:<digest> ./prebuilts/build-rootfs.sh --with-debian-base amd64
```
