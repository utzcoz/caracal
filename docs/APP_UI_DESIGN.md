# Caracal App Structure & UI Design

Design specification for Caracal's consumer Android app shell, first-run initialization flow, architecture-aware App Store, Settings, Developer Diagnostics, and self-contained from-zero provisioning.

Interactive HTML prototype: [app-ui-prototype.html](app-ui-prototype.html) (standalone, open directly in any browser to preview all screens across Phone/Tablet and `arm64`/`x86_64`).

## Product Goals

- **Normal consumer experience:** Opening Caracal for the first time presents a clean **Setup / Initialization** screen — not a developer test console.
- **Native multi-window launcher:** Once initialized, Caracal opens directly into a 3-tab shell (**Apps**, **Store**, **Settings**) tailored for phones, tablets, Android Desktop Mode, and external displays.
- **Self-contained from zero:** Installing the APK on a blank device requires zero ADB pushes — initialization downloads the SHA-256-pinned Debian 13 (`trixie/slim`) rootfs, extracts it, installs `guest-overlay/` (including DNS fallback), and unpacks the bundled Wayland compositor and shim binaries from APK assets.
- **Diagnostics tucked away:** All developer self-tests, showcase runners, and the raw PTY shell live inside `DiagnosticsActivity`, keeping the consumer shell uncluttered while preserving `autostart_*` automation intents.

## Navigation & User Journey

```mermaid
flowchart TD
    Launch["App launch (MainActivity)"] --> CheckAuto{"Has autostart_* intent?"}
    CheckAuto -->|Yes| AutoRun["Headless runner + dark log view"]
    CheckAuto -->|No| CheckReady{"rootfsReady && guestRuntimePresent?"}

    CheckReady -->|No| Setup["First-Run Setup (SetupViewController)"]
    Setup --> Download["Download Debian 13 + SHA-256 verify"]
    Download --> Extract["Extract tar.gz rootfs"]
    Extract --> Overlay["Apply guest-overlay + assets/guest-bins/<arch>"]
    Overlay --> Shell

    CheckReady -->|Yes| Shell["Main Shell (3-Tab Bottom Navigation)"]
    Shell --> AppsTab["Apps Tab (HomeAppsTabView)"]
    Shell --> StoreTab["Store Tab (StoreTabController)"]
    Shell --> SettingsTab["Settings Tab (SettingsTabView)"]

    AppsTab --> LaunchApp["Start CaracalHostService + caracal-compositor"]
    StoreTab --> LaunchApp
    LaunchApp --> Window["Freeform Wayland window (CaracalWindowActivity)"]

    SettingsTab --> Reset["Reset Environment (AlertDialog)"]
    Reset --> Setup
    SettingsTab --> Diag["DiagnosticsActivity"]

    Shortcut["Home-screen shortcut"] --> StoreIntent["AppStoreActivity (EXTRA_LAUNCH_APP_ID)"]
    StoreIntent --> LaunchApp
    Deb["Tap .deb file"] --> DebAct["DebInstallerActivity"]
    Files["Android Files app"] --> DocProv["CaracalDocumentsProvider"]
```

## Screen-by-Screen Specification

### 1. First-Run Setup (`SetupViewController`)
Shown automatically whenever `etc/debian_version` or `usr/local/bin/caracal-compositor` is missing.

- **Hero header:** Caracal launcher icon (`R.mipmap.ic_launcher`), **Welcome to Caracal** title, and concise tagline.
- **Device Readiness card:** Displays pill chips for detected architecture (`arm64` / `x86_64`), runtime backend (`Tracebox · untrusted_app`), and pinned Debian 13 rootfs download size (MB).
- **Phantom Process warning card (conditional):** Shown only when `PhantomProcessDetector.check(context).monitoringEnabled` is true, with an **Open Dev Options** button.
- **Initialization controls:** Horizontal `ProgressBar` (`0–100%`), live step/progress text (`Downloading... X / Y MB`, `Extracting Debian 13...`, `Installing runtime overlay...`), inline error message on failure, and primary **Initialize Linux Environment** (or **Retry Initialization**) button.
- **Completion:** Automatically transitions into the **Main Shell** (`Apps` tab).

### 2. `Apps` Tab (`HomeAppsTabView`)
Default tab once Caracal is initialized.

- **Header:** Caracal icon, **Caracal** title, live status pill (`Debian 13 · <arch>`), and a compact **Refresh** chip.
- **Active operation banner:** Displayed only when an install/uninstall/update/launch action is running.
- **Installed desktop apps:** Renders installed catalog apps using `AppStoreViews.buildAppCard(...)` with **Launch**, **Pin**, and **Uninstall** actions.
- **Empty / starter state:** When no desktop apps are installed yet, shows a **Your Linux desktop is ready** card with curated starter app cards (**Foot Terminal**, **Mousepad**, falling back to the first two compatible apps) for 1-tap install, plus a **Browse All Apps in Store** button that switches straight to the `Store` tab.

### 3. `Store` Tab (`StoreTabController`)
Embedded architecture-aware App Store sharing `AppStoreManager` and busy state with the `Apps` tab.

- **Header & verification:** Reuses `AppStoreViews.buildHeader` with host architecture pill, compatible/hidden app counts, and Ed25519 verification state.
- **Filtering:** Search bar (`AppStoreViews.buildSearchInput`) and horizontal category chips (`All`, `Installed`, `Development`, `Network`, `Office`, `Graphics`, `AudioVideo`, `System`).
- **App cards:** Compatible apps for the host architecture (`arm64` or `x86_64`) with **Install** / **Launch** / **Pin** / **Uninstall** actions.
- **Collapsible activity log:** Hidden by default so app cards fill the screen; a **Details** / **Hide Log** button toggles the live APT/launch output panel (and auto-opens if an operation runs and the user wants to inspect output).

### 4. `Settings` Tab (`SettingsTabView`)
Clean card-based settings covering environment lifecycle, input/display behavior, integrations, and diagnostics.

- **Linux Environment card:**
  - Debian version (read from `etc/debian_version`, default `Debian 13`).
  - Host architecture (`arm64 (arm64-v8a)` or `x86_64 (amd64)`).
  - Runtime backend (`Tracebox · untrusted_app`).
  - Bundled compositor status (`Ready` / `Missing`).
  - **Update Package Index** button (runs `apt-get update`).
  - **Reset Environment** destructive button (shows `AlertDialog` confirmation, stops `CaracalHostService`, deletes `files/rootfs` and `files/rootfs.tar.gz`, and returns to First-Run Setup).
- **Desktop & Input card:**
  - Keyboard (`XKB US-QWERTY`, modifiers, repeat info, IME sync).
  - Mouse (hover enter/leave, left/right/middle/back/forward chords, fixed-256 wheel scrolling).
  - External Display / Desktop Mode overview.
  - Phantom Process Monitor status with **Open Developer Options** button when enabled.
- **Files & Packages card:**
  - Android Files integration (`CaracalDocumentsProvider`).
  - `.deb` file tap-to-install (`DebInstallerActivity`).
- **Advanced card:**
  - **Open Developer Diagnostics** button launching `DiagnosticsActivity`.

### 5. Developer Diagnostics (`DiagnosticsActivity`)
Separate non-exported Activity styled with the same dark slate palette, containing all engineering tools previously placed on `MainActivity`:
- **Run Full Core Showcase**
- **Run Guest Self-Test**
- **Launch Compositor Demo**
- **Run GPU & Slots Test**
- **Run Host Bridges Test**
- **Run Backends & Security Test**
- Guest PTY command input + **Run PTY**
- Scrollable monospace log view

### 6. Native App Window (`CaracalWindowActivity`)
Dedicated multi-window Wayland surface Activity (`documentLaunchMode="always"`, `resizeableActivity="true"`):
- Hosts `CaracalSurfaceView` with pre-IME key forwarding, soft-keyboard backspace, mouse right-click interception (`setOnContextClickListener`), surface-scaled pointer coordinates, and window activation on focus/pointer entry.
- Releases held mouse buttons on focus loss, cancel, or surface destruction.

## Visual Design System

Shared tokens live in `CaracalUiTokens.kt`:

| Token | Value | Usage |
| :--- | :--- | :--- |
| `COLOR_BG` | `#141A24` | Screen background |
| `COLOR_NAV_BG` | `#10161F` | Bottom navigation bar |
| `COLOR_CARD` | `#1E2636` | Cards, inputs, log panel |
| `COLOR_SURFACE` | `#253044` | Neutral chips and secondary buttons |
| `COLOR_DIVIDER` | `#2A3549` | Hairline separators |
| `COLOR_ACCENT` | `#E87435` | Primary buttons, active tab, Caracal terracotta |
| `COLOR_INSTALLED` | `#2E7D32` | Installed / Ready badges |
| `COLOR_WARNING` | `#D97706` | Phantom process / missing runtime banners |
| `COLOR_DANGER` | `#C62828` | Destructive Reset Environment button |
| `COLOR_TEXT_PRIMARY` | `#F3F6FA` | Headings and button text |
| `COLOR_TEXT_SECONDARY` | `#A9B5C9` | Body text and descriptions |
| `COLOR_TEXT_MUTED` | `#7F8EA6` | Metadata and hints |

- **Radii:** Cards `24px`, inputs `16px`, buttons `14px`, pill chips `999px`.
- **Safe areas:** Root views apply `WindowInsets.Type.systemBars()` padding via `CaracalUiTokens.applySystemBarInsets(root)` for edge-to-edge rendering.

## From-Zero Self-Contained Provisioning

```text
APK assets/
├── catalog/
│   ├── catalog.json
│   ├── catalog.sig
│   └── pubkey.ed25519
├── guest-overlay/
│   ├── etc/apt/apt.conf.d/99caracal-rootless
│   ├── etc/dpkg/dpkg.cfg.d/99caracal-rootless
│   ├── etc/pulse/caracal.pa
│   ├── etc/resolv.conf
│   ├── usr/local/bin/{caracal-apt,caracal-notify,caracal-open-url,caracal-print,caracal-secret,sudo}
│   └── usr/sbin/policy-rc.d
└── guest-bins/<arch>/                  # Copied from build/guest/ when present
    ├── usr/local/bin/{caracal-compositor,caracal-audio-fwd,caracal-gpu-probe,test_wl_client,test_shim,test_compat,test_v4l2_bridge}
    └── usr/local/lib/libcaracal_shim.so
```

- `scripts/build-guest-arm64.sh` stages `arm64` guest binaries into `build/guest/arm64/usr/local/{bin,lib}/`.
- `scripts/build-native.sh --host` stages `amd64` guest binaries into `build/guest/amd64/usr/local/{bin,lib}/`.
- Gradle's `copyGuestBins` task copies `build/guest/` into `generated/guestBinAssets/guest-bins` (no-op if absent so CI `android-build` still succeeds without prebuilt guest binaries).
- During initialization (and as a self-heal fallback in `StoreRuntime.ensureBrokerAndCompositor`), `RootfsProvisioner.applyGuestOverlay` installs `guest-overlay/` and `guest-bins/<hostDebianArch>/` with executable permissions (`0755`) on `usr/local/bin/*`, `usr/sbin/*`, and `usr/local/lib/*.so`.
