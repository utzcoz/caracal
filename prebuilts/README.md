# Caracal Reproducible Prebuilts

This directory contains pinned, reproducible build scripts and checksum
templates for the three guest/host artifacts shipped with Caracal:

1. **Mesa (Zink + Freedreno/Virtio Vulkan ICDs)** — `build-mesa.sh`
2. **Compositor & SHIM (`caracal-compositor`, `caracal-shim`)** — `build-compositor.sh`
3. **Debian 13 (`trixie/slim`) Rootfs Overlay (`amd64` + `arm64`)** — `build-rootfs.sh`

## Integrity & Reproducibility Policy

- Every upstream tarball, container digest, and output artifact is pinned by
  SHA-256 (see `SHA256SUMS.template`).
- `caracal-compositor` is pure Rust with zero dynamic dependency on
  `libwayland-*`, `libpixman-*`, or `libffi`, and targets `GLIBC <= 2.41`
  (Debian 13 Trixie baseline).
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

# Build compositor + shim release binaries and print SHA-256 sums
./prebuilts/build-compositor.sh

# Build Mesa Zink/Venus ICD skeleton (requires Meson, Ninja, cross/container toolchain)
MESA_VERSION=25.0.0 MESA_SHA256=<sha256> ./prebuilts/build-mesa.sh arm64

# Fetch/verify Debian 13 trixie/slim base digest and assemble overlay
./prebuilts/build-rootfs.sh amd64
./prebuilts/build-rootfs.sh arm64
```
