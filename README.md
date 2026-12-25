<p align="center">
  <img src="docs/assets/caracal-icon.png" alt="Caracal" width="128" />
</p>

# Caracal

Caracal is a clean-room, open-source runtime for running GPU-accelerated Debian 13 (`trixie/slim`) desktop applications as native multi-window tasks on unmodified Android 14-17 tablets and desktop modes (Android Desktop Mode, Samsung DeX, and external USB-C/HDMI displays).

## Goals

- Install as a normal APK (`untrusted_app`) with no root, custom ROM, bootloader unlock, or OEM SELinux changes.
- Support both `arm64-v8a` (Adreno, Mali, Xclipse) and `x86_64` (Intel, AMD) on Android 14-17 (API 34-37).
- Use host Vulkan `gfxstream`/Venus in an isolated `:gpu` process as the default hardware graphics path, with software fallback and opt-in (default-off) experimental Turnip/KGSL support.
- Ship prebuilt pure-Rust compositor, `LD_PRELOAD` shim, and patched Mesa tarballs (SHA-256 pinned) to avoid slow on-device compilation.
- Present every Linux window as an Android freeform task with zero extra APK installs by default, plus optional per-app Bridge APKs strictly in the `foss` flavor.
- Keep execution pluggable through `RuntimeBackend` across Tier 0 (`backend-tracebox`), Tier 1 (`backend-shizuku`), Tier 2 (`backend-avf`), and Tier 3 (`backend-root`).

## Non-goals

- Bundling CPU emulation for 32-bit x86 binaries on ARM64 in MVP.
- Docker, Podman, or KVM inside the unprivileged Tier 0 runner (covered by the optional Tier 2 `backend-avf` backend).
- Reusing any proprietary Google APKs, certificates, icons, or decompiled code.

## Repository layout

```text
caracal/
├── android/         # Kotlin (src/main/kotlin) host app, play/foss flavors, Spotless + zero-baseline Detekt
│   ├── core-protocol/      # JNI/Kotlin protocol bindings (CaracalProto, host/bridge/PTY JNI)
│   ├── backend-api/        # RuntimeBackend interface + capability probing
│   ├── backend-tracebox/   # Tier 0 TraceboxBackend + SHA-256-pinned RootfsProvisioner
│   ├── backend-shizuku/    # Tier 1 optional Shizuku / Wireless ADB backend
│   ├── backend-avf/        # Tier 2 optional AVF Linux Terminal vsock backend
│   ├── backend-root/       # Tier 3 optional root clone-namespace backend
│   ├── gpu-host/           # Isolated :gpu CaracalGpuService + JNI bindings
│   ├── bridge-template/    # Optional foss Bridge APK builder, EC v2 signer, constant-time verifier
│   └── app/                # Host UI, :slot_0..15 services, DocumentsProvider, bridges, catalog, .deb installer
├── crates/          # 100% pure-Rust native workspace (Apache-2.0)
│   ├── caracal-proto/      # Shared wire protocol, layout asserts, RW-lock, SO_PEERCRED, SCM_RIGHTS, 18-mode fuzzer
│   ├── caracal-loader/     # #![no_std] static-PIE ELF loader (zero DT_NEEDED, x86_64 + aarch64)
│   ├── caracal-tracebox/   # ptrace + seccomp-BPF + Landlock + SIGSYS + --anon-exec + CRLB supervisor
│   ├── caracal-shim/       # LD_PRELOAD cdylib (libcaracal_shim.so: SysV IPC + V4L2 camera bridge)
│   ├── caracal-host/       # Android JNI cdylib (broker sockets, swapchain, ANativeWindow, AAudio, bridges)
│   ├── caracal-gpu/        # Isolated :gpu CRGS Vulkan/AHardwareBuffer RPC server + guest probe
│   └── caracal-compositor/ # Pure-Rust Wayland compositor, quirks, XWayland/IME, clipboard, caracal-audio-fwd
├── catalog/         # Ed25519-signed open JSON desktop app catalog, pinned pubkey, schema, verify-catalog.sh
├── prebuilts/       # Reproducible scripts for Mesa Zink/Venus, compositor/shim, and Debian 13 rootfs
├── guest-overlay/   # Debian 13 runtime scripts, PulseAudio config, apt/dpkg/sudo/portal wrappers
├── scripts/         # Native build (build-native.sh), arm64 Docker guest bundle (build-guest-arm64.sh), local/device/showcase (test-local.sh, test-device.sh, run-showcase.sh)
└── docs/            # Architecture, wire protocol, and security documentation
```

## Documentation

- [Architecture Design](docs/ARCHITECTURE.md)
- [Wire Protocol Specification (`v1`)](docs/PROTOCOL.md)
- [Security Architecture & Threat Model](docs/SECURITY.md)

## Status

Implemented in pure Rust + Kotlin (`src/main/kotlin`) with Spotless + zero-baseline Detekt, verified on Linux host (`x86_64`), Android 17 `untrusted_app` (`x86_64` and `arm64-v8a` Pixel 8), with NDK builds verified for both `x86_64` and `arm64-v8a`.

## License

Licensed under the [Apache License, Version 2.0](LICENSE) (`Apache-2.0`).
