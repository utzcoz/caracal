# Caracal App Structure & UI Design

Material 3 Expressive design specification for Caracal's consumer Android app shell, first-run initialization, APK-update migration overlay, architecture-aware App Store, Settings with System Updates, Developer Diagnostics, and self-contained from-zero provisioning.

Interactive HTML prototype: [app-ui-prototype.html](app-ui-prototype.html) (100% standalone, zero external dependencies — open directly in any browser to preview all screens, including **Migrating**, adaptive `NavigationRail`/`NavigationBar`, wavy progress indicators, interactive **System Updates**, Dark/Light palettes, and `arm64`/`x86_64`).

## Design Foundation: Material 3 Expressive

Caracal's Android UI adopts **Material 3 Expressive** built on Jetpack Compose (`androidx.compose.material3:material3:1.5.0`):

- **`MaterialExpressiveTheme`:** Uses Caracal's curated obsidian-terracotta tonal dark and light color schemes by default, with an opt-in Android 14+ dynamic color toggle (`dynamicDarkColorScheme` / `dynamicLightColorScheme`) driven by user wallpaper.
- **`MotionScheme.expressive()`:** Spring-tuned spatial transitions (bouncy overshoot for nav indicator pills, filter chips, dialog presentation, and card state changes) paired with fast, non-bouncy effects transitions for color, alpha, and wavy progress amplitude.
- **Emphasized Typography Scale:** Uses M3 Expressive emphasized display/headline/title styles (`displaySmallEmphasized`, `headlineSmallEmphasized`, `titleLargeEmphasized`, `labelLargeEmphasized`) for crisp visual hierarchy, scannable card headers, and unmistakable primary actions while reserving monospace (`FontFamily.Monospace`) for guest commands, package names, and diagnostic logs.
- **Adaptive Layout (`androidx.compose.material3.adaptive:adaptive`):**
  - Compact width (`< 600.dp`, phones): Bottom **`NavigationBar`** with 3 destinations (**Apps**, **Store**, **Settings**), single-column card layouts, Store detail dialogs, and stacked list → pushed detail Open-Source Licenses view.
  - Medium width (`600–839.dp`, foldables & small tablets): Leading **`NavigationRail`** with Caracal emblem header, two-pane Setup hero, responsive `2+` column Apps/Store grids, and canonical List-Detail Open-Source Licenses.
  - Expanded width (`>= 840.dp`, large tablets & Android Desktop Mode): Leading **`PermanentDrawerSheet`** (`248.dp`) with installed-app count and update badges, two-pane Setup hero, adaptive Apps grid, **List-Detail** Store (`weight(0.56f)` list + `weight(0.44f)` persistent detail pane), **Master-Detail** Settings (`272.dp` category rail + right detail pane), two-pane **Open-Source Licenses**, and two-pane **Diagnostics**.
  - Edge-to-edge rendering via `enableEdgeToEdge()` and `WindowInsets.safeDrawing` padding across all screens.

## Product Goals

- **Normal consumer experience:** Opening Caracal for the first time presents a warm, expressive **Setup / Initialization** screen — not a developer test console.
- **Safe APK updates:** When the APK updates (`versionCode`, `schemaVersion`, or runtime digest changes), Caracal surfaces an expressive **Migration overlay** while `SubsystemMigrator` surgically refreshes Caracal-managed binaries and migrates `/root` data to `/home/caracal`.
- **Independent Linux updates:** Users can check for and apply Debian `apt` updates directly in **Settings → System Updates** without waiting for an APK release.
- **Non-root desktop user:** Desktop sessions and Wayland apps run as standard user `caracal (uid 1000)` with `/home/caracal`, isolated from `/etc` and `/usr` via kernel Landlock (`ABI >= 1`).
- **Self-contained from zero:** Installing the APK on a blank device requires zero ADB pushes — initialization downloads the SHA-256-pinned Debian 13 (`trixie/slim`) rootfs, applies `guest-overlay/`, and unpacks bundled `/usr/local/{bin,lib,libexec}` guest binaries.
- **Diagnostics tucked away:** Developer self-tests, showcase runners, and the raw PTY shell live inside `DiagnosticsActivity`, preserving `autostart_*` automation intents without cluttering the consumer shell.

## Navigation & User Journey

```mermaid
flowchart TD
    Launch["App launch (MainActivity)"] --> CheckAuto{"Has autostart_* intent?"}
    CheckAuto -->|Yes| AutoRun["Headless runner + dark log view"]
    CheckAuto -->|No| CheckReady{"rootfsReady (etc/debian_version)?"}

    CheckReady -->|No| Setup["First-Run Setup (SetupViewController)"]
    Setup --> Download["Download Debian 13 + SHA-256 verify"]
    Download --> Extract["Atomic extract into rootfs-slots/"]
    Extract --> Overlay["Apply guest-overlay + guest-bins/<arch>"]
    Overlay --> Shell

    CheckReady -->|Yes| CheckMig{"SubsystemMigrator up to date?"}
    CheckMig -->|No| Migrating["Migration Overlay (SubsystemMigrator)"]
    Migrating --> Drain["Drain session + backup managed files"]
    Drain --> Swap["Atomic rename() + schema migration (v2)"]
    Swap --> Verify["Verify protoVersion + compositor + shim"]
    Verify -->|Pass| Shell
    Verify -->|Fail| Rollback["Restore backup + Recovery banner"]

    CheckMig -->|Yes| Shell["Main Shell (NavigationBar <600dp / NavigationRail >=600dp)"]
    Shell --> AppsTab["Apps Tab (HomeAppsTabView)"]
    Shell --> StoreTab["Store Tab (StoreTabController)"]
    Shell --> SettingsTab["Settings Tab (SettingsTabView)"]

    AppsTab --> LaunchApp["Start CaracalHostService + caracal-compositor (uid 1000)"]
    StoreTab --> LaunchApp
    LaunchApp --> Window["Freeform Wayland window (CaracalWindowActivity)"]

    SettingsTab --> SysUpdates["System Updates (Check / Upgrade via apt)"]
    SettingsTab --> Reset["Reset Environment (Expressive AlertDialog)"]
    Reset --> Setup
    SettingsTab --> Diag["DiagnosticsActivity"]

    Shortcut["Home-screen shortcut"] --> StoreIntent["AppStoreActivity (EXTRA_LAUNCH_APP_ID)"]
    StoreIntent --> LaunchApp
    Deb["Tap .deb file"] --> DebAct["DebInstallerActivity"]
    Files["Android Files app"] --> DocProv["CaracalDocumentsProvider (/home/caracal)"]
```

## Expressive Color System

Caracal defines a tonal **obsidian-terracotta** palette grounded in the brand icon (`#E87435` warm terracotta + `#141A24` obsidian slate), with full tonal surface container elevation so cards separate cleanly without heavy drop shadows or harsh borders.

| Material 3 Role | Dark Theme (Default) | Light Theme | Usage |
| :--- | :--- | :--- | :--- |
| `primary` | `#FFB68E` | `#A1420D` | Active nav labels, wavy progress active stroke, focus rings |
| `onPrimary` | `#4D1D00` | `#FFFFFF` | Text/icons inside solid `primary` CTAs |
| `primaryContainer` | `#6E2C07` | `#FFDBCB` | Active `FilterChip`, nav indicator pill, hero badge tint |
| `onPrimaryContainer` | `#FFDBCB` | `#361100` | Text/icons inside `primaryContainer` |
| `brandAccent` | `#E87435` | `#D96228` | Caracal emblem accent and hero ambient glow |
| `secondary` | `#D6C3B7` | `#72594C` | Supporting controls and neutral highlights |
| `secondaryContainer` | `#493B33` | `#FDE1D2` | Tonal action pills and subtle metadata chips |
| `tertiary` | `#8FD4A0` | `#2E6A3E` | Ready, Installed, Up to date, Ed25519 Verified badges |
| `tertiaryContainer` | `#1E4D2B` | `#B0F0BC` | Positive status chip background |
| `warning` | `#FBBF24` | `#9A5B00` | Phantom Process Monitor / update-available indicators |
| `warningContainer` | `#4A3306` | `#FFE3B3` | Warning callout card and upgradable-count badge |
| `error` / `errorContainer` | `#FFB4AB` / `#8C1D18` | `#BA1A1A` / `#FFDAD6` | Destructive **Reset Environment** button & error states |
| `surface` | `#0F131A` | `#FFF8F5` | Screen canvas background |
| `surfaceContainerLowest` | `#0A0D12` | `#FFFFFF` | Monospace log panel, code/terminal surfaces |
| `surfaceContainerLow` | `#151A24` | `#FAF1EC` | Navigation bar / rail background |
| `surfaceContainer` | `#1A212E` | `#F4EAE4` | Standard tonal cards |
| `surfaceContainerHigh` | `#222B3B` | `#EEE4DD` | Interactive pills, search field, dialogs |
| `surfaceContainerHighest` | `#2C3649` | `#E7DCD5` | Inactive wavy progress track, pressed chip states |
| `outlineVariant` | `#343F52` | `#D6C3B9` | Hairline row separators inside grouped cards |
| `onSurface` | `#E8ECF3` | `#211A16` | Primary headings and body copy |
| `onSurfaceVariant` | `#B4BCCE` | `#52443C` | Descriptions, metadata, secondary labels |

### Dynamic Color Option (Android 14+)
In **Settings → Appearance**, users can toggle **Match wallpaper colors** (off by default so Caracal's obsidian-terracotta identity leads first launch) to adopt Android 14+ dynamic tonal palettes while keeping Caracal's terracotta launcher icon and semantic status hues intact.

## Expressive Shape & Component System

### Shape Tokens
- **Expressive Hero Container (`28.dp`):** `RoundedCornerShape(28.dp)` for the First-Run Setup emblem stage, APK-update Migration hero card, and expressive `AlertDialog` surfaces.
- **Tonal Cards (`24.dp`):** `RoundedCornerShape(24.dp)` for app cards, Starter Apps welcome card, System Updates card, Device Readiness card, and grouped Settings sections.
- **Embedded Panels (`16.dp`):** `RoundedCornerShape(16.dp)` for collapsible APT/launch output logs and the Diagnostics PTY console.
- **Full-Pill Controls (`999.dp`):** `CircleShape` for primary/tonal CTAs, the Store search bar, `FilterChip` category strip, status badges, and `NavigationBar` / `NavigationRail` active indicator pills.

### Material 3 Expressive Components
| Component | Usage in Caracal |
| :--- | :--- |
| **`LinearWavyProgressIndicator`** | Animated wavy track for First-Run Setup download/extract, `SubsystemMigrator` overlay progress, and `Settings → System Updates` package upgrades. Displays a rounded gap and stop dot on the inactive track. |
| **`LoadingIndicator`** | Compact morphing-shape expressive spinner for transient checks (checking upgradable `apt` packages, Ed25519 manifest check, pre-flight compositor version probe). |
| **`FilterChip`** | Scrollable Store category strip (`All`, `Installed`, `Development`, `Network`, `Office`, `Graphics`, `AudioVideo`, `System`) with spring-selected `primaryContainer` fill and check icon. |
| **`NavigationBar` / `NavigationRail`** | Adaptive 3-destination navigation switching automatically at the `600.dp` window size breakpoint. |
| **Expressive `AlertDialog`** | `28.dp`-rounded confirmation dialog for **Reset Environment**, migration rollback recovery prompts, and optional non-APT `sudo` approval. |
| **Grouped Tonal Lists** | Key-value status rows inside `24.dp` tonal cards with crisp `outlineVariant` hairlines and inline status chips (`Ready`, `ABI 11`, `Up to date`, `4 updates available`). |

## Screen-by-Screen Specification

### 1. First-Run Setup (`SetupViewController`)
Shown automatically whenever `etc/debian_version` or `usr/local/bin/caracal-compositor` is missing.

- **Expressive hero container (`28.dp`):** Caracal launcher icon (`R.mipmap.ic_launcher`) in a softly glowing terracotta-tinted frame, **Welcome to Caracal** (`headlineSmallEmphasized`), and concise tagline.
- **Device Readiness card (`24.dp`):** Status chips for detected architecture (`arm64` / `x86_64`), runtime backend (`Tracebox · untrusted_app`), standard user (`caracal · uid 1000`), and pinned Debian 13 rootfs download size (`~30 MB`).
- **Phantom Process warning card (conditional):** Displayed when `PhantomProcessDetector.check(context).monitoringEnabled` is true, with a pill **Open Dev Options** button.
- **Initialization progress card (`24.dp`):** Expressive **`LinearWavyProgressIndicator`** (`0–100%`), live step caption (`Downloading Debian 13... X / Y MB`, `Verifying SHA-256 & extracting...`, `Applying guest-overlay & runtime layer...`), inline error message on failure, and full-pill **Initialize Linux Environment** (or **Retry Initialization**) CTA.
- **Completion:** Transitions smoothly via `MotionScheme.expressive()` into the **Main Shell** (`Apps` tab).

### 2. APK-Update Migration Overlay (`SubsystemMigrator`)
Shown automatically over the shell on cold launch whenever an already-initialized rootfs needs updating (`BuildConfig.VERSION_CODE != runtimeManifest.apkVersionCode`, `schemaVersion` mismatch, or `runtimeDigest` change — see [LINUX_SUBSYSTEM_UPDATE_AND_USERS.md](LINUX_SUBSYSTEM_UPDATE_AND_USERS.md)).

- **Hero header (`28.dp`):** Caracal icon paired with an expressive **`LoadingIndicator`** badge and **Updating Linux Runtime** title.
- **Version delta pills:** Shows previous → target state (e.g., `Schema v1 → v2`, `Debian 13.7`, `caracal (uid 1000)`).
- **Wavy progress & live step checklist:** **`LinearWavyProgressIndicator`** above a compact tonal step list:
  1. Draining active Wayland windows & acquiring `.migration.lock`
  2. Backing up Caracal-managed files under `/usr/local/`
  3. Atomically swapping guest runtime & overlay (`rename()`)
  4. Running idempotent schema migration (`/root` → `/home/caracal`, `schema-version = 2`)
  5. Verifying `protoVersion`, `caracal-compositor`, & `libcaracal_shim.so`
- **Reassurance note:** Explicitly tells the user that `/home/caracal` files and installed Debian packages remain untouched.
- **Rollback safety:** If verification fails, restores `files/runtime-backup/<prevVersionCode>/` automatically and shows an expressive recovery `AlertDialog` with **Retry** and **Open Diagnostics**.

### 3. `Apps` Tab (`HomeAppsTabView`)
Default tab once Caracal is initialized and up to date.

- **Header:** Caracal icon, **Caracal** title, live status pills (`Debian 13.7 · <arch>`, `caracal · uid 1000`), and a compact pill **Refresh** chip.
- **Active operation banner:** Displays an expressive `LinearWavyProgressIndicator` only when an install, uninstall, update, or launch action is running.
- **Installed desktop apps:** Responsive grid (`1` column phone, `2+` columns tablet/desktop) of `24.dp` tonal app cards with **Launch**, **Pin**, and **Uninstall** pill actions.
- **Empty / starter state:** Displays a **Your Linux desktop is ready** tonal card with **Browse All Apps in Store** pill CTA and curated starter cards (**Foot Terminal**, **Mousepad**).

### 4. `Store` Tab (`StoreTabController`)
Embedded architecture-aware App Store sharing `AppStoreManager` and busy state with the `Apps` tab.

- **Header & verification:** Host architecture pill, compatible/hidden app counts, and `tertiaryContainer` **Ed25519 Verified** badge.
- **Full-pill search & `FilterChip` strip:** Rounded search bar (`CircleShape`) and horizontal scrollable **`FilterChip`** category row (`All`, `Installed`, `Development`, `Network`, `Office`, `Graphics`, `AudioVideo`, `System`).
- **App cards:** `24.dp` tonal cards showing architecture tag, `Installed` / `Available` badge, package source (`apt (arm64)` / `deb`), and pill actions (**Install** / **Launch** / **Pin** / **Uninstall**).
- **Collapsible activity log:** Hidden by default; a **Details** / **Hide Log** pill chip toggles the `16.dp` `surfaceContainerLowest` monospace APT/launch output panel.

### 5. `Settings` Tab (`SettingsTabView`)
Grouped `24.dp` tonal cards surfacing runtime lifecycle, independent APT updates, standard user identity, security isolation, and desktop input status.

- **System Updates card (independent of APK updates):**
  - Displays current update status chip (`Up to date`, `Checking...` with **`LoadingIndicator`**, or `<N> updates available` in `warningContainer`).
  - Shows **Last checked** timestamp and concise note confirming Debian packages update via `apt` without updating the Caracal APK.
  - Primary pill actions: **Check Updates** (`apt-get update` + upgradable count check) and **Upgrade Packages** (runs foreground `apt upgrade` with animated **`LinearWavyProgressIndicator`**, keeping `LD_PRELOAD` stripped and `DPkg::Lock::Timeout "120"` active).
- **Linux Environment card:**
  - **Distribution:** `Debian 13.7 (trixie/slim)` · **Schema** `v2`
  - **Architecture:** `arm64 (arm64-v8a)` or `x86_64 (amd64)`
  - **Standard User:** `caracal · uid 1000` (`/home/caracal`, `XDG_RUNTIME_DIR=/run/user/1000`)
  - **Runtime Backend:** `Tracebox · untrusted_app`
  - **Wayland Compositor:** `Ready` (`tertiaryContainer` badge)
  - **Dynamic DNS:** Live `ConnectivityManager` sync (e.g., `8.8.8.8, 1.1.1.1` with fallback notice and `/etc/caracal/resolv.conf.manual` override)
  - **Kernel Landlock:** `ABI 11 · user/admin` (or graceful fallback indicator if `landlock_abi == 0`)
  - **Reset Environment** destructive pill button (opens expressive `28.dp` `AlertDialog` confirmation, stops `CaracalHostService`, removes `files/rootfs`, and returns to First-Run Setup).
- **Desktop Mode & Input card:**
  - **Keyboard:** `XKB US-QWERTY + IME` (modifiers, repeat info, soft-keyboard sync).
  - **Mouse:** Hover enter/leave, left/right/middle/back/forward chords, fixed-256 wheel scrolling.
  - **External Display:** Freeform multi-window Android Desktop Mode status.
  - **Phantom Process Monitor:** Live status with **Open Dev Options** pill button when monitoring is enabled.
- **Files & Packages card:**
  - **Android Files integration:** `CaracalDocumentsProvider` exposing `files/rootfs/home/caracal` (never `/root` or system dirs) as **Caracal Files**.
  - **`.deb` installer:** Tap-to-install via `DebInstallerActivity` running under `--uid 0 --landlock-profile=admin`.
- **About & Legal card:**
  - Displays Caracal version, **Caracal License (Apache License 2.0)** shortcut, and **Open-Source Licenses** entry launching `LicensesActivity` (bundled `LICENSE` asset + AndroidX/Compose, Rust crates, Debian 13, Mesa 3D, Wayland/XWayland, and PulseAudio notices).
- **Developer Tools card:**
  - **Diagnostics & Shell** pill button launching `DiagnosticsActivity` (two-pane layout on Expanded windows).

### 6. Open-Source Licenses (`LicensesActivity`)
Dedicated non-exported Activity launched from **Settings → About & Legal**:
- Search bar and category `FilterChip` strip (`All`, `Caracal`, `Android & Jetpack`, `Native Runtime`, `Linux & Graphics`).
- **Compact (`< 600.dp`):** Selectable list → pushed full-screen detail view with `BackHandler`.
- **Medium / Expanded (`>= 600.dp`):** Canonical two-pane List-Detail view with SPDX/category badges, copyright notice, upstream URL, and scrollable selectable license text (bundles repository `LICENSE` as `assets/licenses/APACHE-2.0.txt`).

### 7. Diagnostics (`DiagnosticsActivity`)
Separate non-exported Activity styled with the active Caracal theme (adaptive two-pane controls + console on Expanded windows):
- **Full Runtime Verification**
- **Guest Self-Test**
- **Display Compositor**
- **GPU Isolation**
- **Host Bridges**
- **Security & Backends**
- Guest command pill input + **Run**
- Scrollable `20.dp` `surfaceContainerLowest` monospace console

### 8. Native App Window (`CaracalWindowActivity`)
Dedicated multi-window Wayland surface Activity (`documentLaunchMode="always"`, `resizeableActivity="true"`):
- Hosts `CaracalSurfaceView` with pre-IME key forwarding, soft-keyboard backspace, mouse right-click interception (`setOnContextClickListener`), surface-scaled pointer coordinates, and window activation on focus/pointer entry.
- Displays guest session shell prompt as standard user `caracal@caracal:~$` (`uid=1000`, `/home/caracal`) instead of `root`.
- Releases held mouse buttons on focus loss, cancel, or surface destruction.

## From-Zero Self-Contained Provisioning

All Caracal-managed guest artifacts install strictly under `/usr/local/{bin,lib,libexec}` and `/etc/caracal/` so upstream Debian `apt upgrade` never overwrites them and `SubsystemMigrator` can update them atomically:

```text
APK assets/
├── catalog/
│   ├── catalog.json
│   ├── catalog.sig
│   └── pubkey.ed25519
├── guest-overlay/
│   ├── etc/apt/apt.conf.d/{99caracal-rootless,99caracal-post-hooks}
│   ├── etc/apt/preferences.d/99caracal-pins
│   ├── etc/dpkg/dpkg.cfg.d/99caracal-rootless
│   ├── etc/pulse/caracal.pa
│   ├── etc/resolv.conf
│   ├── usr/local/bin/{caracal-apt,caracal-notify,caracal-open-url,caracal-print,caracal-secret,sudo}
│   ├── usr/local/libexec/caracal-post-dpkg
│   └── usr/sbin/policy-rc.d
└── guest-bins/<arch>/                  # Copied from build/guest/ when present
    ├── usr/local/bin/{caracal-compositor,caracal-audio-fwd,caracal-gpu-probe,test_wl_client,test_shim,test_compat,test_v4l2_bridge}
    └── usr/local/lib/libcaracal_shim.so
```

- `scripts/build-guest-arm64.sh` stages `arm64` guest binaries into `build/guest/arm64/usr/local/{bin,lib}/`.
- `scripts/build-native.sh --host` stages `amd64` guest binaries into `build/guest/amd64/usr/local/{bin,lib}/`.
- Gradle's `copyGuestBins` task copies `build/guest/` into `generated/guestBinAssets/guest-bins` (no-op if absent so CI `android-build` still succeeds without prebuilt guest binaries).
- During initialization and APK-update migration, `RootfsProvisioner` / `SubsystemMigrator` installs `guest-overlay/` and `guest-bins/<hostDebianArch>/` with atomic `rename()`, `0755` executable permissions on `usr/local/bin/*`, `usr/local/libexec/*`, `usr/sbin/*`, and `usr/local/lib/*.so`, and stamps `/etc/caracal/runtime-manifest.json` and `/etc/caracal/schema-version`.
