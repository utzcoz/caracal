<p align="center">
  <img src="docs/assets/caracal-icon.svg" alt="Caracal" width="128" />
</p>

<h1 align="center">Caracal</h1>

<p align="center">
  <strong>Full Linux desktop apps. Native Android windows. Zero root.</strong><br />
  Run GPU-accelerated Debian 13 (<code>trixie</code>) &amp; KDE Plasma 6 desktop apps as native multi-window tasks from Android 14.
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
  <a href="#highlights">Highlights</a> ·
  <a href="#screenshots">Screenshots</a> ·
  <a href="#243-curated-linux-apps">App Catalog</a> ·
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
  <sub>App-only preview on Android 17 Desktop (<code>x86_64</code>): Material 3 adaptive UI, 243 signed Debian 13 apps, simultaneous 2×2 AI coding agents &amp; Node.js/npm demo (<strong>Claude Code</strong>, <strong>Gemini CLI</strong>, <strong>OpenAI Codex</strong>, and a live local <code>npm start</code> server), and multi-window desktop apps (<strong>LibreOffice</strong>, <strong>KCalc</strong>, and <strong>Claude Code</strong>) with live dynamic resizing.</sub>
</p>

---

## Highlights

| | |
| :--- | :--- |
| **True Multi-Window Linux Desktop**<br />Launch multiple Wayland/XWayland apps side by side in isolated `:slot_0..15` processes with dynamic resize, freeform/fullscreen switching, `xdg_popup`, server-side decorations, `wp_viewporter`, fractional scaling, cursor shapes, primary selection, pointer constraints, `xdg_activation_v1`, shared session D-Bus with `caracal-xdg-portal`, hardware keyboard/mouse &amp; full CJK IME preedit/delete-surrounding input, and native Linux launcher icons. | **Zero Root, Pure `untrusted_app`**<br />Runs unprivileged on stock Android via a 100% pure-Rust `ptrace` + `seccomp-BPF` + Landlock ABI v4/v5 (`--ro-bind`/`:ro`, `--no-net`) + `x86_64`/`aarch64` `SIGSYS` rewriting + `--anon-exec` supervisor (`caracal-tracebox` with per-PID `cwd` caching and zero-alloc `fstat`), zero `LD_PRELOAD` injection (in-tracer SysV IPC, `SCM_CREDENTIALS`, and virtual `/dev/video0` V4L2 camera bridge), and a zero-`DT_NEEDED` `#![no_std]` static-PIE ELF loader (`caracal-loader`). |
| **GPU Hardware Acceleration &amp; Zero-Copy Presentation**<br />Performance-first GPU stack (**Auto**: Turnip KGSL on verified Snapdragon Adreno 6xx/7xx → isolated `:gpu` MIT-only Mesa `25.0.0` Venus/Zink via `virglrenderer 1.1.1` + Android NDK `AHardwareBuffer` DMA-BUF shim → `softpipe`/`pixman` fallback), cached pure-Rust dynamic Vulkan 1.0/1.1 `CR3D` executor (`vk_exec.rs`: `execbuffer=vk_3d+ahb_sync`), crash-watchdog `venus.sock` supervisor, offline APK-bundled Mesa packs, zero-copy `AHardwareBuffer` swapchain (`ASurfaceControl`/`EGLImageKHR`, `zwp_linux_dmabuf_v1`, 16-opcode `CRGS`, partial damage rects, native sync fences), and optional LiteRT 2.5.0 (`QuickSRNetSmall`) upscaling. | **243 Signed Debian 13, AI &amp; JetBrains Apps**<br />Ed25519-verified (key-ID rotation, revocation &amp; anti-rollback), ABI-aware App Store (`242` apps on `arm64`, `242` on `x86_64`) with real `dpkg`/npm/archive status, HTTPS-only `.deb` &amp; `#apt:` vendor APT index resolution (with optional `debSha256`), first-class `npmPackage` global installs (`--foreground-scripts`) &amp; `archiveUrl`/`#jb:` JetBrains release resolution, remote signed catalog &amp; APK updater hooks, configurable HTTPS-upgraded Debian APT &amp; rootfs mirrors, side-by-side OS slots, disk preflight, subsystem repair &amp; battery guidance, and independent **Software Updates**. |
| **Material 3 Adaptive &amp; Expressive UI**<br />Built with Jetpack Compose, Material 3 Expressive, and Material 3 Adaptive (`targetSdk 37`, Kotlin `2.4.21`, R8-shrunk `arm64-v8a`, `x86_64` &amp; `universal` APKs) with system/light/dark themes, `<plurals>`-aware 5-locale UI (`en`, `zh`, `zh-CN`, `zh-HK`, `zh-TW`), `NavigationBar`/`NavigationRail`/`PermanentDrawerSheet`, two-pane flows, compact touch quick-keys (`Esc`/`Tab`/`Ctrl`/`Alt`), locale-derived `CARACAL_XKB_LAYOUT` keyboard maps, Settings for Permissions, Shared Folders, Mirrors, Backend (labeling `AVF`/`Root` as experimental Diagnostics tiers) &amp; Licenses, and Enterprise MDM (`AppRestrictions`). | **Defense-in-Depth Security &amp; Host Bridges**<br />Standard `caracal` user (`uid 1000`), debug-gated automation intents, `network_security_config.xml` HTTPS-only transport, hardened `DebInstallerActivity` (`--landlock-profile admin`, MDM block, 512 MiB cap, `apt-get -y -f install`), 16 KB `PT_LOAD` overlap-safe `caracal-loader`, per-app single-socket capability binds (`gpu.sock`, `portal.sock`, opt-in `camera.sock`/`usb.sock`, `elevate.sock` PTY `sudo` broker), `:ro` binds &amp; `--no-net`, Camera2 V4L2, `PrintManager` PDF printing, USB transfers, SAF portals, scoped **Caracal Files**, AAudio, clipboard sync, `ProcessExitDiagnostics` recovery card, live `/proc` telemetry, and KeyStore AES-256-GCM secrets. |

---

## Screenshots

| Foot Terminal (Native Wayland) | LibreOffice (Native Wayland) |
| :---: | :---: |
| <img src="docs/assets/media/linux-terminal.webp" alt="Foot Terminal screenshot" width="420" /> | <img src="docs/assets/media/linux-gui-app.webp" alt="LibreOffice Wayland screenshot" width="420" /> |
| Native Wayland + `wl_subcompositor` | Qt6/Wayland desktop suite on Pixel 8 `arm64` |

| Claude Code (Wayland Terminal) | Gemini CLI (Wayland Terminal) |
| :---: | :---: |
| <img src="docs/assets/media/ai-claude-code.webp" alt="Claude Code CLI screenshot" width="420" /> | <img src="docs/assets/media/ai-gemini-cli.webp" alt="Gemini CLI screenshot" width="420" /> |
| Installed via `npmPackage` (`npm Registry`) | Official Google coding agent in Foot Terminal |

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

Caracal ships an Ed25519-signed v2 catalog ([catalog/catalog.json](catalog/catalog.json)) featuring **241 cross-architecture apps** (`arm64` and `x86_64`), plus `Box64` (`arm64`) and `Wine` (`x86_64`). The App Store automatically detects the host ABI, verifies signatures, resolves Debian APT packages, vendor `#apt:` `.deb` indexes, global `npmPackage` tools, and `#jb:` JetBrains `archiveUrl` releases, and hides incompatible entries.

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

| Target | Environment | Checks & Results |
| :--- | :--- | :--- |
| **Linux Host (`x86_64`)** | Pure-Rust workspace + prebuilt scripts | `cargo fmt`, `clippy -D warnings` (all targets & `#![no_std]` release), Rust unit tests (incl. `caracal-avf-agent` & `CARACAL_XKB_LAYOUT`), 15s 25-mode proto fuzzer, zero-`LD_PRELOAD` tracebox SysV IPC &amp; `SCM_CREDENTIALS`, compositor/audio, GPU `CRGS`/`CR3D` Vulkan 3D &amp; Venus vtest, V4L2, `check-licenses.sh --rust --elf --android-elf` (permissive crates, `NOTICE` sync, ELF deps &amp; 16 KB `PT_LOAD` alignment), Ed25519 catalog &amp; signed rootfs manifest verification |
| **Android Static & Unit** | Gradle, Android Gradle Plugin, Jetpack Compose, Material 3, Android NDK (`targetSdk 37`) | Spotless (`ktfmt` 110-col), zero-baseline Detekt, `checkNoFullyQualifiedNames`, `:app:checkReleaseLicenses` (permissive license gate), all 7 module unit test suites + Robolectric UI/MDM/security/storage tests, zero Kotlin compiler warnings, zero Android Lint warnings (`lintDebug`, `lintVitalRelease`), R8-shrunk `arm64-v8a`, `x86_64` &amp; `universal` APKs |
| **Real Hardware & Desktop Emulator** | **Pixel 8** (`arm64-v8a`, Android 17, `Mali-G715 MC7`, SELinux `Enforcing`) &amp; `x86_64` Android Desktop emulator | **6/6** final-APK showcase stages, **`OK (22 tests)`** instrumentation suite, **R8 `v0.5.0` release APK** smoke test (`versionCode=50099`, `167 ms` cold launch, zero crashes/ANRs/reflection errors), live guest **Venus Vulkan 1.3** (`Virtio-GPU Venus (Mali-G715 MC7)`, `Mesa 25.0.0`) &amp; **Zink OpenGL 3.2 / GLES 2.0** over `venus.sock` (`test-gpu-venus-device.sh`: `venus_vtest=ready`, `execbuffer=vk_3d+ahb_sync`, `selinux_avc_caracal=clean`), **232/242 `x86_64` catalog apps** verified live on `Desktop_Preview` emulator shards via `scripts/test-catalog-render.sh` (204 prior + 28 newly added AI/DevOps/Toolbox apps: 20 DevOps CLIs, 5 AI coding CLIs, `Claude Desktop`, `Cursor`, `JetBrains Toolbox`; zero crashes, zero SELinux denials; `Claude Desktop` &amp; `Cursor` verified to initial Electron window/splash), **22/22** JetBrains release/checksum endpoints (`arm64` + `x86_64`) verified live via HTTP `HEAD` + `.sha256`, zero-copy `AHardwareBuffer` showcase, LiteRT upscaler, pressure &amp; performance suites |

---

## Quick Start

### 1. Build Native Rust Libraries & Run Local Tests

Works on both **Linux** and **macOS** (Apple Silicon & Intel). On macOS, Android native builds run directly after adding the Rust Android targets (`rustup target add aarch64-linux-android x86_64-linux-android`) with the Android NDK installed; Linux host builds and `ptrace` / host runtime tests automatically run via Docker when available.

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
| [Commercial Readiness Guide](docs/commercial-readiness.md) | Implemented commercial hardening, MDM schema, legal templates, and external launch checklist |
| [Contributor & Agent Guide](AGENTS.md) | Code conventions, pre-commit CI gate, and commit message rules |

## Non-Goals

- Bundling 32-bit x86 CPU emulation on ARM64 in the base runtime.
- Docker, Podman, or KVM inside the unprivileged Tier 0 runner (use optional Tier 2 `backend-avf`).
- Reusing any proprietary APKs, certificates, icons, or decompiled code.

## License

Licensed under the [Apache License, Version 2.0](LICENSE) (`Apache-2.0`; `crates/caracal-shim` is dual-licensed `MIT OR Apache-2.0`). See [NOTICE](NOTICE) for third-party attributions.
