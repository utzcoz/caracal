<p align="center">
  <img src="docs/assets/caracal-icon.svg" alt="Caracal" width="128" />
</p>

<h1 align="center">Caracal</h1>

<p align="center">
  <strong>Full Linux desktop apps. Native Android windows. Zero root.</strong><br />
  Run GPU-accelerated Debian 13 (<code>trixie</code>) &amp; KDE Plasma 6 desktop apps as native multi-window tasks on unmodified Android 14–17.
</p>

<p align="center">
  <a href="https://github.com/utzcoz/caracal/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/utzcoz/caracal/actions/workflows/ci.yml/badge.svg" /></a>
  <a href="LICENSE"><img alt="License: Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-blue.svg?style=flat" /></a>
  <img alt="Android 14–17" src="https://img.shields.io/badge/Android-14--17%20(API%2034--37)-3DDC84.svg?style=flat" />
  <img alt="Architectures" src="https://img.shields.io/badge/arch-arm64--v8a%20%7C%20x86__64-orange.svg?style=flat" />
  <img alt="Pure Rust + Kotlin" src="https://img.shields.io/badge/core-100%25%20Pure%20Rust%20%2B%20Kotlin-E87435.svg?style=flat" />
  <a href="#102-curated-linux-apps"><img alt="Signed Catalog: 102 Verified Apps" src="https://img.shields.io/badge/catalog-102%20Verified%20Apps-6C5CE7.svg?style=flat" /></a>
</p>

<p align="center">
  <a href="#live-demo">Live Demo</a> ·
  <a href="#highlights">Highlights</a> ·
  <a href="#screenshots">Screenshots</a> ·
  <a href="#102-curated-linux-apps">App Catalog</a> ·
  <a href="#architecture">Architecture</a> ·
  <a href="#quick-start">Quick Start</a> ·
  <a href="#documentation">Documentation</a>
</p>

Caracal is a clean-room, open-source Linux desktop runtime for Android phones, tablets, foldables, Android Desktop Mode, Samsung DeX, and external USB-C/HDMI displays. It installs as an unprivileged `untrusted_app` APK—no root, unlocked bootloader, custom ROM, or OEM SELinux changes required.

---

## Live Demo

<p align="center">
  <img src="docs/assets/media/caracal-demo.webp" alt="Caracal multi-window Linux desktop demo on Android 17" width="880" />
</p>

<p align="center">
  <sub>App-only preview on Android 17 Desktop (<code>x86_64</code>): Material 3 adaptive UI, 102 signed Debian 13 apps, native Linux launcher icons, simultaneous multi-window <strong>LibreOffice</strong>, <strong>KCalc</strong>, and <strong>Mousepad</strong>, live dynamic window resizing, and freeform/fullscreen switching.</sub>
</p>

---

## Highlights

| | |
| :--- | :--- |
| **True Multi-Window Linux Desktop**<br />Launch multiple Wayland/XWayland apps side by side with dynamic resize, freeform/fullscreen switching, aspect-preserving `ANativeWindow` blits, hardware keyboard/mouse & IME input, and native Linux launcher icons resolved from freedesktop icon themes. | **Zero Root, Pure `untrusted_app`**<br />Runs unprivileged on stock Android via a 100% pure-Rust `ptrace` + `seccomp-BPF` + Landlock + `--anon-exec` supervisor (`caracal-tracebox`) and a zero-`DT_NEEDED` `#![no_std]` static-PIE ELF loader (`caracal-loader`). |
| **Isolated GPU & On-Device AI Upscaling**<br />Dedicated `:gpu` process (`caracal-gpu`) runs Vulkan `gfxstream`/Venus and `AHardwareBuffer` with automatic crash recovery, paired with optional LiteRT (`QuickSRNetSmall`) on-device neural window upscaling in Settings. | **102 Signed Debian 13 & KDE Plasma 6 Apps**<br />Ed25519-verified, ABI-aware App Store (`101` apps on `arm64`, `101` on `x86_64`) with real `dpkg` status, `.deb` intent support, KDE Plasma 6 integration, and independent Debian **Software Updates** without APK upgrades. |
| **Material 3 Adaptive & Expressive UI**<br />Built in Jetpack Compose (`compose-bom:2026.12.00`, `material3:1.5.0`, `material3.adaptive:1.3.0`) with automatic `NavigationBar` (`< 600dp`), `NavigationRail` (`600–839dp`), and `PermanentDrawerSheet` (`>= 840dp`), two-pane flows, and a built-in Open-Source Licenses viewer. | **Defense-in-Depth Security & Host Bridges**<br />Standard `caracal` user (`uid 1000`), kernel Landlock profiles, `0700`/`0600` `SO_PEERCRED`-verified UNIX sockets, scoped `DocumentsProvider` (**Caracal Files**), live `CRLB` late-bind mounts, V4L2 camera, AAudio (`caracal-audio-fwd`), clipboard sync, and Android KeyStore AES-GCM secrets. |

---

## Screenshots

| Foot Terminal (`1.21.0`) | Mousepad (`0.6.3`) |
| :---: | :---: |
| <img src="docs/assets/media/linux-terminal.webp" alt="Foot Terminal screenshot" width="420" /> | <img src="docs/assets/media/linux-gui-app.webp" alt="Mousepad GTK3 screenshot" width="420" /> |
| Native Wayland + `wl_subcompositor` | Real GTK3 fonts, menus, and CSD |

| App Store — Adaptive Two-Pane | Settings — Adaptive Two-Pane |
| :---: | :---: |
| <img src="docs/assets/media/caracal-app-store.webp" alt="Caracal App Store adaptive screenshot" width="420" /> | <img src="docs/assets/media/caracal-settings-adaptive.webp" alt="Caracal Settings adaptive screenshot" width="420" /> |
| Detects `arm64` / `x86_64`, verifies Ed25519 | Debian updates, `caracal` user, AI upscaler |

| Apps Home — Compact Phone | Open-Source Licenses — Two-Pane |
| :---: | :---: |
| <img src="docs/assets/media/caracal-apps-home.webp" alt="Caracal Apps home phone screenshot" width="230" /> | <img src="docs/assets/media/caracal-licenses.webp" alt="Caracal Open-Source Licenses screenshot" width="420" /> |
| Bottom navigation bar + starter apps | Bundled Apache-2.0 and dependency notices |

---

## 102 Curated Linux Apps

Caracal ships an Ed25519-signed v2 catalog ([catalog/catalog.json](catalog/catalog.json)) featuring **100 cross-architecture apps** (`arm64` and `x86_64`), plus `Box64` (`arm64`) and `Wine` (`x86_64`). The App Store automatically detects the host ABI, verifies signatures, resolves per-architecture `.deb` packages, and hides incompatible entries.

| Category | Featured Apps |
| :--- | :--- |
| **KDE Plasma 6 & Desktop** | KDE Plasma 6 Desktop, Konsole, Dolphin, Kate, Okular, KCalc, Gwenview, Ark, Filelight |
| **Office & Productivity** | LibreOffice, Thunderbird, Evince, Xournal++, Calibre, GnuCash, KeePassXC, Zim |
| **Development & IDEs** | Visual Studio Code, Neovim, GNU Emacs, Qt Creator, KDevelop, Geany, GDB, Wireshark, Git |
| **Graphics, CAD & 3D** | GIMP, Krita, Inkscape, Blender, FreeCAD, KiCad, Darktable, RawTherapee, OpenSCAD |
| **Audio, Video & Web** | Kdenlive, OBS Studio, VLC Media Player, Audacity, Ardour, Shotcut, Firefox ESR, Chromium |
| **Terminals & Compatibility** | Foot Terminal, Mousepad, Yakuake, Fish, tmux, Box64 (`arm64`), Wine (`x86_64`) |

---

## Architecture

```mermaid
flowchart LR
    subgraph Host["Android Host (untrusted_app)"]
        UI[":app (Material 3 Adaptive UI)"]
        Slots[":slot_0..15 (Wayland Windows)"]
        Upscale["LiteRT Upscaler (QuickSRNetSmall)"]
        Bridges["Host Bridges (Files, Audio, V4L2, KeyStore)"]
    end

    subgraph GPU["Isolated :gpu Process"]
        GpuSrv["caracal-gpu (Vulkan / Venus / AHardwareBuffer)"]
    end

    subgraph Runtime["Pure-Rust Runtime Core"]
        Comp["caracal-compositor (Wayland, Audio, Input)"]
        Trace["caracal-tracebox (ptrace, seccomp, Landlock)"]
        Loader["caracal-loader (no_std static-PIE)"]
    end

    subgraph Guest["Debian 13 Guest (trixie/slim)"]
        Apps["KDE Plasma 6 & 102 Apps (caracal uid 1000)"]
    end

    UI --> Slots
    Slots --> Upscale
    Slots --> Comp
    Slots --> GpuSrv
    Comp --> Bridges
    Comp --> Trace
    Trace --> Loader
    Loader --> Apps
    Apps --> GpuSrv
```

### Pluggable Backends

| Tier | Module | Privilege | Notes |
| :---: | :--- | :--- | :--- |
| **0** | `backend-tracebox` | Unprivileged (`untrusted_app`) | Default runtime: `ptrace` + `seccomp-BPF` + Landlock + `--anon-exec` |
| **1** | `backend-shizuku` | Optional Shizuku / Wireless ADB | Extended host integration when Shizuku is granted |
| **2** | `backend-avf` | Optional Android Virtualization Framework | Linux Terminal `vsock` backend for VM workloads |
| **3** | `backend-root` | Optional root | Direct `clone` namespace backend on rooted devices |

<details>
<summary><strong>Repository Layout</strong></summary>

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
├── catalog/         # Ed25519-signed v2 catalog (102 apps, arm64/x86_64), schema, verify-catalog.sh
├── prebuilts/       # Reproducible build scripts for Mesa Zink/Venus, guest bins, and rootfs
├── guest-overlay/   # Debian 13 runtime scripts, PulseAudio config, apt/dpkg/sudo/portal wrappers
├── scripts/         # build-native.sh, build-guest-arm64.sh, test-local.sh, test-device.sh,
│                    # run-showcase.sh, test-catalog-pixel.sh, test-pressure-pixel.sh,
│                    # bench-perf-pixel.sh, check-commit-msg.sh
└── docs/            # APP_UI_DESIGN.md, LINUX_SUBSYSTEM_UPDATE_AND_USERS.md, ARCHITECTURE.md,
                     # PROTOCOL.md, SECURITY.md, caracal-icon.svg, media/
```

</details>

---

## Verified Quality & Test Suite

| Target | Environment | Checks & Results |
| :--- | :--- | :--- |
| **Linux Host (`x86_64`)** | Pure-Rust workspace + prebuilt scripts | `cargo fmt`, `clippy -D warnings` (all targets & `#![no_std]` release), Rust unit tests, 15s proto fuzzer, SysV IPC, compositor/audio, GPU 14-opcode, V4L2, Ed25519 catalog verification |
| **Android Static & Unit** | Gradle `9.4.1`, AGP `9.1.1`, `compileSdk 37`, Compose BOM `2026.12.00` / Material 3 `1.5.0`, NDK `28.2.13676358` | Spotless (`ktfmt` 110-col), zero-baseline Detekt, `checkNoFullyQualifiedNames`, all 7 module unit test suites + Robolectric `4.18.1` UI & logic tests, `play` & `foss` APKs |
| **Real Android Hardware** | **Pixel 8** (`arm64-v8a`), Android 17 (`DP21.261204.009`), kernel `6.1.176`, `Mali-G715 MC7` (Vulkan `1.4.349`, `AHardwareBuffer=true`), SELinux `Enforcing` | **6/6** final-APK showcase stages, multi-app concurrent launch & aspect-ratio render verification, LiteRT upscaler test, pressure & performance suites (`test-pressure-pixel.sh`, `bench-perf-pixel.sh`), `foss` smoke test |

---

## Quick Start

### 1. Build Native Rust Libraries & Run Local Tests

```bash
./scripts/build-native.sh --host
./scripts/build-native.sh --android   # Builds x86_64 + arm64-v8a jniLibs
./scripts/test-local.sh
```

### 2. Build & Verify Android APKs

```bash
cd android
gradle spotlessCheck detekt \
  :core-protocol:testDebugUnitTest :backend-tracebox:testDebugUnitTest \
  :bridge-template:testDebugUnitTest :backend-shizuku:testDebugUnitTest \
  :backend-avf:testDebugUnitTest :backend-root:testDebugUnitTest \
  :app:testPlayDebugUnitTest \
  :app:assemblePlayDebug :app:assembleFossDebug :app:assemblePlayDebugAndroidTest --no-daemon
```

<details>
<summary><strong>Cross-compiling arm64 guest rootfs &amp; running real-device test suites</strong></summary>

```bash
# Cross-compile guest binaries and Debian 13 arm64 bundle via Docker
./scripts/build-guest-arm64.sh

# All-in-one showcase using the normal final APK (app-only VirtualDisplay PNG)
./scripts/run-showcase.sh --flavor play --reuse-rootfs <adb-serial>

# Full device verification: showcase + instrumentation/E2E suite + foss smoke test
./scripts/test-device.sh --reuse-rootfs <adb-serial>

# Linux operation pressure tests and on-device performance benchmarks
./scripts/test-pressure-pixel.sh --reuse-rootfs <adb-serial>
./scripts/bench-perf-pixel.sh --reuse-rootfs <adb-serial>
```

</details>

---

## Documentation

| Document | Description |
| :--- | :--- |
| [App Structure & UI Design](docs/APP_UI_DESIGN.md) | Material 3 adaptive screens, navigation, and user flows |
| [Linux Subsystem Update & User Architecture](docs/LINUX_SUBSYSTEM_UPDATE_AND_USERS.md) | Rootfs packaging, safe migrations, `apt` updates, and `caracal` user design |
| [Architecture Design](docs/ARCHITECTURE.md) | Runtime architecture, compositor, GPU isolation, and backend tiers |
| [Wire Protocol Specification (`v1`)](docs/PROTOCOL.md) | Shared binary protocol, `SCM_RIGHTS`, and late-bind (`CRLB`) framing |
| [Security Architecture & Threat Model](docs/SECURITY.md) | Sandboxing, Landlock profiles, socket permissions, and threat boundaries |
| [Contributor & Agent Guide](AGENTS.md) | Code conventions, pre-commit CI gate, and commit message rules |

## Non-Goals

- Bundling 32-bit x86 CPU emulation on ARM64 in the base runtime.
- Docker, Podman, or KVM inside the unprivileged Tier 0 runner (use optional Tier 2 `backend-avf`).
- Reusing any proprietary APKs, certificates, icons, or decompiled code.

## License

Licensed under the [Apache License, Version 2.0](LICENSE) (`Apache-2.0`).
