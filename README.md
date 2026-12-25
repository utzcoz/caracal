<p align="center">
  <img src="docs/assets/caracal-icon.svg" alt="Caracal" width="128" />
</p>

<h1 align="center">Caracal</h1>

<p align="center">
  Run GPU-accelerated Debian 13 (<code>trixie/slim</code>) desktop apps as native multi-window tasks on unmodified Android 14–17.
</p>

<p align="center">
  <a href="LICENSE"><img alt="License: Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-blue.svg" /></a>
  <img alt="Android 14–17" src="https://img.shields.io/badge/Android-14--17%20(API%2034--37)-3DDC84.svg" />
  <img alt="Architectures" src="https://img.shields.io/badge/arch-arm64--v8a%20%7C%20x86__64-orange.svg" />
  <img alt="Pure Rust + Kotlin" src="https://img.shields.io/badge/core-Rust%20%2B%20Kotlin-E87435.svg" />
</p>

Caracal is a clean-room, open-source Linux desktop runtime for normal Android tablets and desktop modes (Android Desktop Mode, Samsung DeX, and external USB-C/HDMI displays). It installs as an unprivileged `untrusted_app` APK—no root, custom ROM, bootloader unlock, or OEM SELinux changes required.

## Live Demos

Recorded directly from Caracal's Wayland surfaces on a stock **Pixel 8** (`arm64-v8a`, Android 17 `DP21.261204.009`, SELinux `Enforcing`)—app-only animated WebP clips with no Android status bar, navigation bar, or launcher chrome.

| Real Wayland Terminal (`foot 1.21.0`) | Real GTK3 Editor (`Mousepad 0.6.3`, live resize) |
| :---: | :---: |
| ![Caracal running foot terminal on Debian 13 arm64](docs/assets/media/linux-terminal-demo.webp) | ![Caracal running Mousepad GTK3 on Debian 13 arm64](docs/assets/media/linux-gui-app-demo.webp) |
| Live Debian 13 `arm64` shell inside `caracal-tracebox` | Dynamic Wayland window resize (`692×569` → `692×512`) |

## Screenshots

| Terminal (`foot 1.21.0`) | Desktop GUI (`Mousepad 0.6.3`) |
| :---: | :---: |
| <img src="docs/assets/media/linux-terminal.webp" alt="foot terminal screenshot" width="420" /> | <img src="docs/assets/media/linux-gui-app.webp" alt="Mousepad GTK3 screenshot" width="420" /> |
| Native Wayland + `wl_subcompositor` | Real GTK3 fonts, menus, and CSD |

| App Store (Adaptive Two-Pane) | Settings (Adaptive Two-Pane) |
| :---: | :---: |
| <img src="docs/assets/media/caracal-app-store.webp" alt="Caracal App Store adaptive screenshot" width="420" /> | <img src="docs/assets/media/caracal-settings-adaptive.webp" alt="Caracal Settings adaptive screenshot" width="420" /> |
| Detects `arm64` / `x86_64`, verifies Ed25519 | Debian updates, `caracal` user, schema status |

| Apps Home (Compact Phone) | Open-Source Licenses (Two-Pane) |
| :---: | :---: |
| <img src="docs/assets/media/caracal-apps-home.webp" alt="Caracal Apps home phone screenshot" width="230" /> | <img src="docs/assets/media/caracal-licenses.webp" alt="Caracal Open-Source Licenses screenshot" width="420" /> |
| Bottom navigation bar + starter apps | Bundled Apache-2.0 and dependency notices |

## Key Features

- **Material 3 Adaptive & Expressive UI:** Built in Jetpack Compose (`compose-bom:2026.12.00`, `material3:1.5.0`, `material3.adaptive:1.3.0`) with automatic `NavigationBar` (`< 600dp`), `NavigationRail` (`600–839dp`), and `PermanentDrawerSheet` (`>= 840dp`), two-pane Setup, Store, Settings, Diagnostics, and a built-in Open-Source Licenses viewer bundling Apache-2.0 and third-party notices.
- **Unprivileged Multi-Window Runtime:** Runs inside normal `untrusted_app` using a pure-Rust `ptrace` + `seccomp-BPF` + Landlock + `--anon-exec` supervisor (`caracal-tracebox`) and a zero-`DT_NEEDED` `#![no_std]` static-PIE loader (`caracal-loader`).
- **Standard User, Landlock & Safe Updates:** Desktop sessions run as standard user `caracal` (`uid 1000`, `/home/caracal`) with ABI-safe kernel Landlock profiles (`none`/`user`/`compositor`/`admin`), dynamic DNS synced from Android `ConnectivityManager` (`HostDnsResolver`), atomic runtime migrations (`SubsystemMigrator`), and independent Debian **Software Updates** in Settings.
- **Pure-Rust Wayland Compositor, Input & Audio:** `caracal-compositor` exposes `wl_compositor`, `wl_subcompositor`, `wl_shm`, `xdg_wm_base`, `wl_seat`, `wl_output`, `wl_data_device_manager`, and `zwp_text_input_manager_v3`, with full hardware keyboard/IME (`InputEventMapper`, XKB US-QWERTY), mouse hover/chords/wheel, `caracal-audio-fwd` (AAudio), and app quirk profiles.
- **Isolated `:gpu` Process:** Host Vulkan `gfxstream`/Venus and `AHardwareBuffer` run inside a dedicated `:gpu` service process (`caracal-gpu`) with automatic crash recovery and opt-in (default-off) experimental Turnip/KGSL support.
- **Architecture-Aware App Store:** Detects the host ABI (`arm64-v8a` → `arm64`, `x86_64` → `amd64`), verifies the Ed25519-signed catalog (`catalog/catalog.json`), hides incompatible apps (e.g., `box64` on `arm64` only, `wine` on `x86_64` only), resolves per-arch `.deb` URLs (e.g., VS Code), reads real `/var/lib/dpkg/status`, supports `Install`/`Launch`/`Pin`/`Uninstall`, and handles `.deb` intents.
- **Host Bridges & Security:** Scoped `DocumentsProvider` (`/home/caracal` as **Caracal Files**), live read-only/read-write late-bind mounts (`CRLB`), V4L2 camera bridge, Android KeyStore AES-GCM secret store, clipboard/IME sync, and `0700`/`0600` UNIX sockets checked with `SO_PEERCRED`.
- **Pluggable Backends:** Unified `RuntimeBackend` across Tier 0 (`backend-tracebox`), Tier 1 (`backend-shizuku`), Tier 2 (`backend-avf`), and Tier 3 (`backend-root`).
- **Strict Code Quality & Testing:** 100% pure-Rust native workspace (`0` C/C++ files), Kotlin under `src/main/kotlin`, Spotless (`ktfmt`), zero-baseline Detekt, package-import enforcement, and Robolectric Android UI & logic unit tests (`4.18.1`).

## Verified Environment & Test Suite

| Target | Hardware / OS | Results |
| :--- | :--- | :--- |
| **Linux Host** | `x86_64` | `cargo fmt`, `clippy -D warnings`, Rust unit tests, 15s proto fuzzing, SysV IPC, compositor/audio, GPU 14-opcode, V4L2, catalog Ed25519 |
| **Android Device** | **Pixel 8** (`arm64-v8a`), Android 17 (`DP21.261204.009`), kernel `6.1.176`, `Mali-G715 MC7` (Vulkan `1.4.349`, `AHardwareBuffer=true`), SELinux `Enforcing` | **6/6** final-APK showcase stages (including private `VirtualDisplay` render capture), **17/17** instrumentation & Debian 13 guest E2E tests, live `foot 1.21.0` & `Mousepad 0.6.3`, `foss` smoke test |
| **Android Static/Unit** | Gradle `9.4.1`, AGP `9.1.1`, `compileSdk 37`, Compose BOM `2026.12.00` / Material 3 `1.5.0`, NDK `28.2.13676358`, Robolectric `4.18.1` | Spotless, zero-baseline Detekt, `checkNoFullyQualifiedNames`, all 7 module unit test suites (**38** `:app` unit & Robolectric tests), `play` & `foss` debug APKs |

## Quick Start

### 1. Build Native Libraries & Run Local Tests

```bash
./scripts/build-native.sh --host
./scripts/build-native.sh --android   # Builds x86_64 + arm64-v8a jniLibs
./scripts/test-local.sh
```

### 2. Cross-Compile Guest Binaries & Debian 13 `arm64` Bundle (Docker)

```bash
./scripts/build-guest-arm64.sh
```

### 3. Check Formatting, Static Analysis, Unit Tests & Build APKs

```bash
cd android
gradle spotlessCheck detekt \
  :core-protocol:testDebugUnitTest :backend-tracebox:testDebugUnitTest \
  :bridge-template:testDebugUnitTest :backend-shizuku:testDebugUnitTest \
  :backend-avf:testDebugUnitTest :backend-root:testDebugUnitTest \
  :app:testPlayDebugUnitTest \
  :app:assemblePlayDebug :app:assembleFossDebug :app:assemblePlayDebugAndroidTest --no-daemon
```

### 4. Run Real-Device Verification & Showcase

```bash
# All-in-one showcase using the normal final APK (pulls app-only VirtualDisplay PNG)
./scripts/run-showcase.sh --flavor play --reuse-rootfs <adb-serial>

# Full device suite: showcase + 17 instrumentation/E2E tests + foss smoke test
./scripts/test-device.sh --reuse-rootfs <adb-serial>
```

## Repository Layout

```text
caracal/
├── android/         # Kotlin (src/main/kotlin) host app, play/foss flavors, Spotless + Detekt
│   ├── core-protocol/      # JNI/Kotlin protocol bindings (CaracalProto, host/bridge/PTY JNI)
│   ├── backend-api/        # RuntimeBackend interface + capability probing
│   ├── backend-tracebox/   # Tier 0 TraceboxBackend, RootfsProvisioner, SubsystemMigrator, HostDnsResolver
│   ├── backend-shizuku/    # Tier 1 optional Shizuku / Wireless ADB backend
│   ├── backend-avf/        # Tier 2 optional AVF Linux Terminal vsock backend
│   ├── backend-root/       # Tier 3 optional root clone-namespace backend
│   ├── gpu-host/           # Isolated :gpu CaracalGpuService + JNI bindings
│   ├── bridge-template/    # Optional foss Bridge APK builder, EC v2 signer, verifier
│   └── app/                # Compose Adaptive UI, LicensesActivity, App Store, :slot_0..15, DocumentsProvider, .deb installer
├── crates/          # 100% pure-Rust native workspace (Apache-2.0)
│   ├── caracal-proto/      # Shared wire protocol, layout asserts, RW-lock, SCM_RIGHTS, fuzzer
│   ├── caracal-loader/     # #![no_std] static-PIE ELF loader (zero DT_NEEDED, x86_64 + aarch64)
│   ├── caracal-tracebox/   # ptrace + seccomp-BPF + Landlock + SIGSYS + --anon-exec + CRLB
│   ├── caracal-shim/       # LD_PRELOAD cdylib (libcaracal_shim.so: SysV IPC + V4L2 camera)
│   ├── caracal-host/       # Android JNI cdylib (broker, swapchain, ANativeWindow, AAudio, bridges)
│   ├── caracal-gpu/        # Isolated :gpu CRGS Vulkan/AHardwareBuffer RPC server + probe
│   └── caracal-compositor/ # Pure-Rust Wayland compositor, quirks, XWayland/IME, clipboard, audio-fwd
├── catalog/         # Ed25519-signed v2 catalog (arm64/x86_64), schema, verify-catalog.sh
├── prebuilts/       # Reproducible build scripts for Mesa Zink/Venus, guest bins, and rootfs
├── guest-overlay/   # Debian 13 runtime scripts, PulseAudio config, apt/dpkg/sudo/portal wrappers
├── scripts/         # build-native.sh, build-guest-arm64.sh, test-local.sh, test-device.sh, run-showcase.sh, check-commit-msg.sh
└── docs/            # APP_UI_DESIGN.md, LINUX_SUBSYSTEM_UPDATE_AND_USERS.md, ARCHITECTURE.md, PROTOCOL.md, SECURITY.md, icon, media
```

## Non-Goals

- Bundling 32-bit x86 CPU emulation on ARM64 in the base runtime.
- Docker, Podman, or KVM inside the unprivileged Tier 0 runner (use optional Tier 2 `backend-avf`).
- Reusing any proprietary APKs, certificates, icons, or decompiled code.

## Documentation

- [App Structure & UI Design](docs/APP_UI_DESIGN.md)
- [Linux Subsystem Update & User Architecture](docs/LINUX_SUBSYSTEM_UPDATE_AND_USERS.md)
- [Architecture Design](docs/ARCHITECTURE.md)
- [Wire Protocol Specification (`v1`)](docs/PROTOCOL.md)
- [Security Architecture & Threat Model](docs/SECURITY.md)

## License

Licensed under the [Apache License, Version 2.0](LICENSE) (`Apache-2.0`).
