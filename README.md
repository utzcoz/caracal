<p align="center">
  <img src="docs/assets/caracal-icon.svg" alt="Caracal" width="128" />
</p>

<h1 align="center">Caracal</h1>

<p align="center">
  <strong>Full Linux desktop apps. Native Android windows. Zero root.</strong><br />
  Run GPU-accelerated Debian 13 (<code>trixie</code>) &amp; KDE Plasma 6 apps as native multi-window tasks on Android 14+.
</p>

<p align="center">
  <a href="https://github.com/utzcoz/caracal/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/utzcoz/caracal/actions/workflows/ci.yml/badge.svg" /></a>
  <a href="LICENSE"><img alt="License: Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-blue.svg?style=flat" /></a>
  <img alt="Android 14+" src="https://img.shields.io/badge/Android-14%2B%20(API%2034%2B)-3DDC84.svg?style=flat" />
  <img alt="Architectures" src="https://img.shields.io/badge/arch-arm64--v8a%20%7C%20x86__64-orange.svg?style=flat" />
  <img alt="Pure Rust + Kotlin" src="https://img.shields.io/badge/core-100%25%20Pure%20Rust%20%2B%20Kotlin-E87435.svg?style=flat" />
  <a href="#243-curated-linux-apps"><img alt="Signed Catalog: 243 Curated Apps" src="https://img.shields.io/badge/catalog-243%20Curated%20Apps-6C5CE7.svg?style=flat" /></a>
</p>

<p align="center">
  <a href="#live-demo">Live Demo</a> ·
  <a href="#overview">Overview</a> ·
  <a href="#screenshots">Screenshots</a> ·
  <a href="#243-curated-linux-apps">App Catalog</a> ·
  <a href="#architecture">Architecture</a> ·
  <a href="#quick-start">Quick Start</a> ·
  <a href="#documentation">Documentation</a>
</p>

Caracal is a clean-room, open-source Linux desktop runtime for Android phones, tablets, foldables, Android Desktop Mode, Samsung DeX, and external USB-C/HDMI displays. It installs as a regular `untrusted_app` APK. No root, unlocked bootloader, custom ROM, or OEM SELinux changes are required.

---

## Live Demo

<p align="center">
  <img src="docs/assets/media/caracal-demo.webp" alt="Caracal multi-window Linux desktop demo on Android 17" width="880" />
</p>

<p align="center">
  <sub>App-only recording on Android 17 Desktop (<code>x86_64</code>): adaptive Material 3 UI, 243 signed apps, a 2×2 grid of <strong>Claude Code</strong>, <strong>Gemini CLI</strong>, <strong>OpenAI Codex</strong>, and a local <code>npm start</code> server, plus resizable <strong>LibreOffice</strong>, <strong>KCalc</strong>, and <strong>Claude Code</strong> windows.</sub>
</p>

---

## Overview

### Multi-Window Desktop
- Run Wayland and XWayland apps side by side in isolated `:slot_0..15` processes.
- Supports dynamic resize, freeform/fullscreen modes, `xdg_popup`, server-side decorations, fractional scaling, `wp_viewporter`, cursor shapes, primary selection, pointer constraints, and `xdg_activation_v1`.
- Includes shared session D-Bus with `caracal-xdg-portal`, hardware keyboard/mouse input, CJK IME preedit/delete-surrounding, and native Linux launcher icons.

### Unprivileged Runtime
- Uses a pure-Rust `ptrace` + `seccomp-BPF` + Landlock ABI v1–v5 supervisor (`caracal-tracebox`) with `x86_64`/`aarch64` `SIGSYS` rewriting and `--anon-exec` mmap handling.
- Runs guest apps with zero `LD_PRELOAD` injection. SysV IPC, `SCM_CREDENTIALS`, and the virtual `/dev/video0` V4L2 camera bridge live inside `caracal-tracebox`.
- Redirects guest `execve`/`execveat` calls through a zero-`DT_NEEDED` `#![no_std]` static-PIE ELF loader (`caracal-loader`).

### GPU Acceleration
- **Auto** priority probes Turnip KGSL on verified Snapdragon Adreno 6xx/7xx devices, falls back to isolated `:gpu` MIT-only Mesa `25.0.0` Venus/Zink via `virglrenderer 1.1.1` + Android NDK `AHardwareBuffer` DMA-BUF shim, and drops to `softpipe`/`pixman` if hardware init fails.
- Includes a pure-Rust Vulkan 1.0/1.1 `CR3D` executor (`vk_exec.rs`), a `venus.sock` crash watchdog, offline APK-bundled Mesa packs, and a 3-slot zero-copy `AHardwareBuffer` swapchain with partial damage rects and sync fences.
- Supports optional LiteRT `2.5.0` (`QuickSRNetSmall`) upscaling.

### 243 Signed Apps
- Ships an Ed25519-signed catalog with key-ID rotation, revocation, and anti-rollback (`242` apps on `arm64`, `242` on `x86_64`).
- Tracks real install state across Debian APT packages, HTTPS-only `.deb` / `#apt:` vendor APT indexes (with optional `debSha256`), global `npmPackage` installs (`--foreground-scripts`), and `archiveUrl` / `#jb:` JetBrains releases.
- Adds remote signed catalog and APK updater hooks, configurable HTTPS Debian mirrors, side-by-side OS slots, disk preflight, subsystem repair, and battery guidance.

### Android UI & Enterprise Policy
- Built with Jetpack Compose, Material 3 Expressive, and Material 3 Adaptive (`targetSdk 37`, Kotlin `2.4.21`, R8-shrunk `arm64-v8a`, `x86_64`, and `universal` APKs).
- Supports system/light/dark themes, 5 locales (`en`, `zh`, `zh-CN`, `zh-HK`, `zh-TW`), `NavigationBar`/`NavigationRail`/`PermanentDrawerSheet`, two-pane layouts, touch quick-keys (`Esc`/`Tab`/`Ctrl`/`Alt`), and locale-derived `CARACAL_XKB_LAYOUT`.
- Settings expose Permissions, Shared Folders, Mirrors, Backend selection (`AVF`/`Root` labeled as experimental Diagnostics tiers), Licenses, and Enterprise MDM (`AppRestrictions`).

### Security & Host Bridges
- Runs desktop apps as standard user `caracal` (`uid 1000`), gates automation intents on `BuildConfig.DEBUG`, and enforces HTTPS-only transport via `network_security_config.xml`.
- Hardens `DebInstallerActivity` with `--landlock-profile admin`, MDM block, a 512 MiB cap, and `apt-get -y -f install` recovery.
- Partitions IPC sockets into `session/` and per-app `caps/` (`gpu.sock`, `portal.sock`, opt-in `camera.sock`/`usb.sock`, `elevate.sock` PTY `sudo` broker), backed by Camera2 V4L2, `PrintManager`, USB RPC, SAF portals, **Caracal Files**, AAudio, clipboard sync, `ProcessExitDiagnostics`, `/proc` telemetry, and `AndroidKeyStore` AES-256-GCM secrets.

---

## Screenshots

| Foot Terminal (Native Wayland) | LibreOffice (Native Wayland) |
| :---: | :---: |
| <img src="docs/assets/media/linux-terminal.webp" alt="Foot Terminal screenshot" width="420" /> | <img src="docs/assets/media/linux-gui-app.webp" alt="LibreOffice Wayland screenshot" width="420" /> |
| Native Wayland + `wl_subcompositor` | Qt6/Wayland suite on Pixel 8 `arm64` |

| Claude Code (Wayland Terminal) | Gemini CLI (Wayland Terminal) |
| :---: | :---: |
| <img src="docs/assets/media/ai-claude-code.webp" alt="Claude Code CLI screenshot" width="420" /> | <img src="docs/assets/media/ai-gemini-cli.webp" alt="Gemini CLI screenshot" width="420" /> |
| Installed via `npmPackage` (`npm Registry`) | Google coding agent in Foot Terminal |

| OpenAI Codex CLI (Wayland Terminal) | Node.js &amp; npm Live App (`npm start`) |
| :---: | :---: |
| <img src="docs/assets/media/ai-codex-cli.webp" alt="OpenAI Codex CLI screenshot" width="420" /> | <img src="docs/assets/media/npm-app-demo.webp" alt="Node.js and npm live HTTP server demo screenshot" width="420" /> |
| OpenAI terminal coding agent | `npm ls -g`, local `node:http` server &amp; `HTTP 200 OK` |

| Apps Workspace — Adaptive Desktop | App Store — 243 Signed Apps |
| :---: | :---: |
| <img src="docs/assets/media/caracal-apps-desktop.webp" alt="Caracal Apps adaptive desktop screenshot" width="420" /> | <img src="docs/assets/media/caracal-app-store.webp" alt="Caracal App Store adaptive screenshot" width="420" /> |
| 8 installed apps incl. `Claude Code` &amp; `Gemini CLI` | ABI-aware catalog (`242` on `x86_64`) &amp; Ed25519 check |

<div align="center">

| Apps Home — Compact Phone |
| :---: |
| <img src="docs/assets/media/caracal-apps-home.webp" alt="Caracal Apps home phone screenshot" width="260" /> |
| Bottom navigation bar + starter apps |

</div>

---

## 243 Curated Linux Apps

The Ed25519-signed catalog ([catalog/catalog.json](catalog/catalog.json)) includes **241 cross-architecture apps** (`arm64` and `x86_64`), plus `Box64` (`arm64`) and `Wine` (`x86_64`). The App Store detects the host ABI, verifies signatures, resolves Debian APT packages, vendor `#apt:` indexes, `npmPackage` tools, and `#jb:` JetBrains releases, and hides incompatible entries.

| Category | Featured Apps |
| :--- | :--- |
| **AI Desktop Apps & Coding CLIs** | Claude Desktop, Cursor, Claude Code, Gemini CLI, OpenAI Codex, Grok Build, OpenCode |
| **JetBrains IDEs & Toolbox** | JetBrains Toolbox, IntelliJ IDEA, PyCharm, WebStorm, GoLand, CLion, RustRover, Rider, PhpStorm, DataGrip, RubyMine |
| **Containers, Cloud & DevOps CLIs** | Docker CLI, Podman, Buildah, Skopeo, kubectl, Ansible, AWS CLI, GitLab CLI (`glab`), rclone, OpenSSH Client, PostgreSQL Client, Redis Tools, Caddy, Nginx, Node.js, pip (`python3-pip`), just, ShellCheck, age, Pandoc |
| **KDE Plasma 6 & Desktop** | KDE Plasma 6 Desktop, Konsole, Dolphin, Kate, Okular, KCalc, Gwenview, Ark, Filelight, PCManFM-Qt, Double Commander, Kleopatra, KTorrent |
| **Office, Communication & Productivity** | LibreOffice, Thunderbird, Lark, WeChat, QQ, Calligra Words, calibre, KeePassXC, QtPass, Skrooge, FeatherNotes, Qalculate!, Quassel IRC, WeeChat |
| **Development, Editors & IDEs** | Visual Studio Code, Spyder, Thonny, Qt Creator, KDevelop, Neovim, Vim, GNU Emacs, Kakoune, Lazygit, ripgrep, fd, fzf, bat, Rust, Go, Clang, IPython, SQLite CLI, xxdiff, Valgrind, strace, Wireshark, Git |
| **Graphics, CAD, Science & 3D** | Krita, digiKam, Scribus, KolourPaint, Karbon, Blender, FreeCAD, LibreCAD, OpenSCAD, QGIS, MeshLab, KStars, Avogadro, Fritzing, R, Octave |
| **Audio, Video & Web** | Kdenlive, OBS Studio, VLC, mpv, SMPlayer, Clementine, Dragon Player, MuseScore 3, Hydrogen, Qtractor, Ardour, Shotcut, FFmpeg, Firefox ESR, Chromium, Falkon |
| **Terminals, System & Games** | Foot, Alacritty, Kitty, QTerminal, XTerm, urxvt, Zsh, GNU Screen, Byobu, btop++, ranger, lf, nnn, OpenTTD, SuperTux, Neverball, Hedgewars, mGBA, DOSBox, KPatience, KReversi, Box64 (`arm64`), Wine (`x86_64`) |

---

## Architecture

```mermaid
flowchart TD
    subgraph Host["Android Host (untrusted_app)"]
        UI[":app (Material 3 Adaptive UI)"]
        Slots[":slot_0..15 (Wayland Windows)"]
        Upscale["LiteRT Upscaler (QuickSRNetSmall)"]
        Bridges["Host Bridges (Camera2, Print, USB, Files, Audio, KeyStore)"]
    end

    subgraph Runtime["Pure-Rust Runtime Core"]
        Comp["caracal-compositor (Wayland, XWayland, Audio, Input)"]
        Trace["caracal-tracebox (ptrace, seccomp, Landlock)"]
        Loader["caracal-loader (no_std static-PIE)"]
    end

    subgraph GPU["Isolated :gpu Process"]
        GpuSrv["caracal-gpu (Vulkan CR3D / Venus AHB / Turnip probe)"]
    end

    subgraph Guest["Debian 13 Guest (trixie/slim)"]
        Apps["KDE Plasma 6 & 243 Apps (caracal uid 1000)"]
    end

    UI --> Slots
    Slots --> Upscale
    Slots --> Comp
    Slots --> GpuSrv
    Bridges <--> Comp
    Comp --> Trace
    Trace --> Loader
    Loader --> Apps
    GpuSrv <--> Apps

    classDef host fill:#1E3A5F,stroke:#60A5FA,stroke-width:1.5px,color:#F8FAFC
    classDef rust fill:#7C2D12,stroke:#FB923C,stroke-width:1.5px,color:#FFF7ED
    classDef gpu fill:#4C1D95,stroke:#C084FC,stroke-width:1.5px,color:#FAF5FF
    classDef guest fill:#115E59,stroke:#2DD4BF,stroke-width:1.5px,color:#F0FDFA
    classDef accent fill:#78350F,stroke:#FBBF24,stroke-width:1.5px,color:#FFFBEB

    class UI,Slots,Bridges host
    class Upscale accent
    class Comp,Trace,Loader rust
    class GpuSrv gpu
    class Apps guest

    style Host fill:#172554,stroke:#60A5FA,stroke-width:2px,color:#DBEAFE
    style Runtime fill:#431407,stroke:#E87435,stroke-width:2px,color:#FFEDD5
    style GPU fill:#2E1065,stroke:#A855F7,stroke-width:2px,color:#F3E8FF
    style Guest fill:#042F2E,stroke:#14B8A6,stroke-width:2px,color:#CCFBF1
```

### Pluggable Backends

| Tier | Module | Privilege | Notes |
| :---: | :--- | :--- | :--- |
| **0** | `backend-tracebox` | Unprivileged (`untrusted_app`) | Default runtime: `ptrace` + `seccomp-BPF` + Landlock + `--anon-exec` |
| **1** | `backend-shizuku` | Optional Shizuku / Wireless ADB | Extended host integration when Shizuku is granted |
| **2** | `backend-avf` | Optional Android Virtualization Framework | Linux Terminal `vsock` backend for VM workloads |
| **3** | `backend-root` | Optional root | Direct `clone` namespace backend on rooted devices |

---

## Verified Quality & Test Suite

### Linux Host (`x86_64`)
- `cargo fmt`, `clippy -D warnings` (all targets + `#![no_std]` release), and unit tests across all crates (including `caracal-avf-agent` and `CARACAL_XKB_LAYOUT`).
- 15-second 25-mode proto fuzzer, zero-`LD_PRELOAD` tracebox SysV IPC & `SCM_CREDENTIALS`, compositor/audio, GPU `CRGS`/`CR3D` & Venus vtest, and V4L2 bridge tests.
- `check-licenses.sh --rust --elf --android-elf`, Ed25519 catalog check, and signed rootfs manifest verification.

### Android Static & Unit
- Spotless (`ktfmt` 110-col), zero-baseline Detekt, `checkNoFullyQualifiedNames`, and `:app:checkReleaseLicenses`.
- All 7 module unit test suites plus Robolectric UI/MDM/security/storage tests.
- Zero Kotlin compiler warnings and zero Android Lint warnings (`lintDebug`, `lintVitalRelease`) with R8-shrunk `arm64-v8a`, `x86_64`, and `universal` APKs.

### Real Hardware & Desktop Emulator
- **Pixel 8 (`arm64-v8a`, Android 17, `Mali-G715 MC7`, SELinux `Enforcing`):** `6/6` final-APK showcase stages, `OK (22 tests)` instrumentation suite, zero-copy `AHardwareBuffer` showcase, LiteRT upscaler, pressure, and performance suites.
- **R8 `v0.5.0` release APK on Pixel 8:** `versionCode=50099`, `167 ms` cold launch, zero crashes, ANRs, or reflection errors.
- **Venus/Zink on Pixel 8 (`test-gpu-venus-device.sh`):** `venus_vtest=ready`, `execbuffer=vk_3d+ahb_sync`, `selinux_avc_caracal=clean`; guest `Virtio-GPU Venus (Mali-G715 MC7)` (`Mesa 25.0.0`, Vulkan 1.3) and Zink OpenGL 3.2 / GLES 2.0 over `venus.sock`.
- **Desktop emulator catalog (`test-catalog-render.sh`):** `232/242` `x86_64` apps verified live across shards (204 prior + 28 new: 20 DevOps CLIs, 5 AI coding CLIs, `Claude Desktop`, `Cursor`, `JetBrains Toolbox`); zero crashes or SELinux denials. `22/22` JetBrains endpoints (`arm64` + `x86_64`) verified via HTTP `HEAD` + `.sha256`.

---

## Quick Start

### 1. Build Native Rust Libraries & Run Local Tests

Works on **Linux** and **macOS** (Apple Silicon & Intel). On macOS, Android builds run natively once the Android targets (`rustup target add aarch64-linux-android x86_64-linux-android`) and NDK are installed; Linux host builds and `ptrace` tests run via Docker when available.

```bash
./scripts/build-native.sh --android   # Builds x86_64 + arm64-v8a jniLibs (Linux & macOS)
./scripts/build-native.sh --host      # Native on Linux; Docker-backed on macOS
./scripts/test-local.sh               # Full suite on Linux; cross-platform + Docker on macOS
```

### 2. Build & Verify Android APKs

```bash
cd android
gradle spotlessCheck detekt \
  :core-protocol:testDebugUnitTest :backend-tracebox:testDebugUnitTest \
  :bridge-template:testDebugUnitTest :backend-shizuku:testDebugUnitTest \
  :backend-avf:testDebugUnitTest :backend-root:testDebugUnitTest \
  :app:testDebugUnitTest \
  :app:lintDebug :app:lintVitalRelease \
  :app:assembleDebug :app:assembleDebugAndroidTest --no-daemon
```

<details>
<summary><strong>Cross-compiling arm64 guest rootfs &amp; running real-device test suites</strong></summary>

```bash
# Cross-compile guest binaries and Debian 13 arm64 bundle via Docker (Linux & macOS)
./scripts/build-guest-arm64.sh

# Build & stage MIT-only virglrenderer + Mesa 25.0.0 packs for APK bundling
./prebuilts/stage-apk-gpu-packs.sh

# All-in-one showcase using the normal final APK (app-only VirtualDisplay PNG)
./scripts/run-showcase.sh --reuse-rootfs <adb-serial>

# Full device verification: showcase + instrumentation/E2E suite
./scripts/test-device.sh --reuse-rootfs <adb-serial>

# Isolated :gpu Vulkan/Venus, bundled Mesa, page-size, and SELinux AVC check
./scripts/test-gpu-venus-device.sh --skip-install <adb-serial>

# Catalog app launch and render verification (app-only SurfaceView capture)
./scripts/test-catalog-render.sh --serial <adb-serial>

# Linux operation pressure tests and on-device performance benchmarks
./scripts/test-pressure-pixel.sh --serial <adb-serial>
./scripts/bench-perf-pixel.sh --serial <adb-serial>
```

</details>

---

## Documentation

| Document | Description |
| :--- | :--- |
| [Interactive UI Prototype](docs/app-ui-prototype.html) | Standalone HTML visual prototype of Material 3 adaptive screens and themes |
| [Linux Subsystem Update & User Architecture](docs/linux-subsystem-update-and-users.md) | Rootfs packaging, safe migrations, `apt` updates, and `caracal` user design |
| [Architecture Design](docs/architecture.md) | Runtime architecture, compositor, GPU isolation, and backend tiers |
| [Wire Protocol Specification (`v1`)](docs/protocol.md) | Shared binary protocol, `SCM_RIGHTS`, and late-bind (`CRLB`) framing |
| [Security Architecture & Threat Model](docs/security.md) | Sandboxing, Landlock profiles, socket permissions, and threat boundaries |
| [Commercial Readiness Guide](docs/commercial-readiness.md) | Implemented hardening, MDM schema, legal templates, and external launch checklist |
| [Contributor & Agent Guide](AGENTS.md) | Code conventions, pre-commit CI gate, and commit message rules |

## Non-Goals

- Bundling 32-bit x86 CPU emulation on ARM64 in the base runtime.
- Docker, Podman, or KVM inside the unprivileged Tier 0 runner (use optional Tier 2 `backend-avf`).
- Reusing any proprietary APKs, certificates, icons, or decompiled code.

## License

Licensed under the [Apache License, Version 2.0](LICENSE) (`Apache-2.0`; `crates/caracal-shim` is dual-licensed `MIT OR Apache-2.0`). See [NOTICE](NOTICE) for third-party attributions.
