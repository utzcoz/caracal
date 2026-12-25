# Caracal App Structure & UI Design

Material 3 Expressive and Adaptive design specification for Caracal's Jetpack Compose Android app shell, first-run setup, APK-update migration overlay, architecture-aware App Store, Settings with independent Debian Software Updates, Open-Source Licenses viewer, Diagnostics, and self-contained from-zero provisioning.

Interactive HTML prototype: [app-ui-prototype.html](app-ui-prototype.html) (standalone preview with zero external dependencies — open directly in any browser to inspect flows, dark/light palettes, and responsive navigation).

## Design Foundation: Material 3 Expressive & Adaptive

Caracal's Android UI is built with Jetpack Compose (`compose-bom:2026.12.00`, `androidx.compose.material3:material3:1.5.0`, `androidx.activity:activity-compose:1.13.1`, and `androidx.compose.material3.adaptive:adaptive:1.3.0`):

- **`MaterialExpressiveTheme`:** Uses Caracal's curated obsidian-terracotta dark and light color schemes by default (`dynamicColor = false`), with an opt-in **Match wallpaper colors** toggle in **Settings → Appearance** (`dynamicDarkColorScheme` / `dynamicLightColorScheme`, persisted via `CaracalPreferences`).
- **`MotionScheme.expressive()`:** Spring-tuned spatial transitions for nav indicator pills, filter chips, dialog presentation, and card state changes, paired with fast, non-bouncy effects transitions for color, alpha, and wavy progress amplitude.
- **Typography Scale:** Clean bold display/headline/title scale in `CaracalExpressiveTheme.kt` for scannable card headers and unmistakable primary actions, reserving `FontFamily.Monospace` for command inputs, package logs, and license text.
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

    CheckReady -->|No| Setup["First-Run Setup (SetupScreen)"]
    Setup --> Download["Download Debian 13 + SHA-256 verify"]
    Download --> Extract["Atomic extract into rootfs/"]
    Extract --> Overlay["Apply guest-overlay + guest-bins/<arch>"]
    Overlay --> Shell

    CheckReady -->|Yes| CheckMig{"SubsystemMigrator up to date?"}
    CheckMig -->|No| Migrating["Updating Linux Environment (MigratingScreen)"]
    Migrating --> Drain["Backup managed files"]
    Drain --> Swap["Atomic rename() + schema migration (v2)"]
    Swap --> Verify["Verify runtime manifest & schema"]
    Verify -->|Pass| Shell
    Verify -->|Fail| Rollback["Restore runtime backup"]

    CheckMig -->|Yes| Shell["Adaptive Shell (NavigationBar / NavigationRail / PermanentDrawerSheet)"]
    Shell --> AppsTab["Apps Tab (AppsScreen)"]
    Shell --> StoreTab["Store Tab (StoreScreen)"]
    Shell --> SettingsTab["Settings Tab (SettingsScreen)"]

    AppsTab --> LaunchApp["Start CaracalHostService + caracal-compositor (uid 1000)"]
    StoreTab --> LaunchApp
    LaunchApp --> Window["Freeform Wayland window (CaracalWindowActivity)"]

    SettingsTab --> SysUpdates["Software Updates (Check / Install via apt)"]
    SettingsTab --> Reset["Reset Environment (AlertDialog)"]
    Reset --> Setup
    SettingsTab --> Licenses["Open-Source Licenses (LicensesActivity)"]
    SettingsTab --> Diag["Diagnostics & Shell (DiagnosticsActivity)"]

    Shortcut["Home-screen shortcut"] --> StoreIntent["AppStoreActivity (EXTRA_LAUNCH_APP_ID)"]
    StoreIntent --> LaunchApp
    Deb["Tap .deb file"] --> DebAct["DebInstallerActivity"]
    Files["Android Files app"] --> DocProv["CaracalDocumentsProvider (/home/caracal)"]
```

## Expressive Color System

Caracal defines a tonal **obsidian-terracotta** palette grounded in the brand icon (`#E87435` warm terracotta + `#141A24` obsidian slate), with full tonal surface container elevation so cards separate cleanly without heavy drop shadows or harsh borders.

| Material 3 Role | Dark Theme (Default) | Light Theme | Usage |
| :--- | :--- | :--- | :--- |
| `primary` | `#E87435` | `#C85A1E` | Active highlights, wavy progress stroke, focus borders |
| `onPrimary` | `#1F0E05` | `#FFFFFF` | Text/icons inside solid `primary` CTAs |
| `primaryContainer` | `#5A2A10` | `#FFDBC9` | Active chips, selected list panes, capability icons |
| `onPrimaryContainer` | `#FFDBC9` | `#3A1604` | Text/icons inside `primaryContainer` |
| `secondary` | `#F0B48A` | `#775743` | Supporting controls and neutral highlights |
| `secondaryContainer` | `#3A291C` | `#FFDCC4` | Tonal metadata pills and warning callout cards |
| `tertiary` | `#66BB6A` | `#2E7D32` | Positive status accents |
| `tertiaryContainer` | `#2E7D32` | `#C8E6C9` | Ready, Installed, Up to date, Verified Catalog badges |
| `error` / `errorContainer` | `#FFB4AB` / `#93000A` | `#BA1A1A` / `#FFDAD6` | Destructive **Reset** / **Uninstall** actions & errors |
| `background` / `surface` | `#141A24` | `#F8F9FC` | Screen canvas background |
| `surfaceContainerLowest` | `#10161F` | `#FFFFFF` | Monospace activity log, license text, and console |
| `surfaceContainerLow` | `#18202D` | `#F2F5FA` | `NavigationBar`, `NavigationRail`, `PermanentDrawerSheet` |
| `surfaceContainer` | `#1E2636` | `#ECEFF6` | Standard tonal cards |
| `surfaceContainerHigh` | `#253044` | `#E5EAF2` | Hero containers, detail panes, search inputs |
| `surfaceContainerHighest` | `#2F3C53` | `#DDE3EE` | Inactive wavy progress track, neutral pills |
| `outlineVariant` | `#2A3549` | `#C9D2E1` | Hairline row separators inside grouped cards |
| `onSurface` | `#F3F6FA` | `#141A24` | Primary headings and body copy |
| `onSurfaceVariant` | `#A9B5C9` | `#4A566B` | Descriptions, metadata, secondary labels |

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

### 1. First-Run Setup (`SetupScreen.kt`)
Shown automatically whenever `etc/debian_version` or `usr/local/bin/caracal-compositor` is missing. Single-column on Compact (`< 600.dp`) and centered two-pane showcase on Medium/Expanded (`>= 600.dp`):

- **Brand showcase:** Elevated `28.dp` Caracal launcher icon, **Welcome to Caracal**, concise tagline, and 3 capability highlights (**Native Wayland Windows**, **Hardware-Accelerated Graphics**, **Isolated Standard Workspace**) on wider screens.
- **System Requirements card (`24.dp`):** Pills for detected architecture (`ARM64` / `x86_64`), **Isolated Runtime**, and pinned Debian 13 image size (`~30 MB`).
- **Background Process Limit card (conditional):** Shown **only** when `PhantomProcessDetector.check(context).monitoringEnabled` is `true` (active or default `null`), refreshing automatically on `Lifecycle.Event.ON_RESUME` via `rememberPhantomProcessStatus()`. Unreadable or unknown values never trigger a false-positive warning.
- **Initialization progress card (`24.dp`):** `LinearWavyProgressIndicator`, step message (`Preparing download…`, `Downloading Debian 13…`, `Verifying integrity and extracting system image…`, `Configuring display and runtime services…`, `Completing workspace setup…`), inline error container on failure, and **Set Up Linux Environment** (or **Try Again**) pill CTA.

### 2. APK-Update Migration Screen (`MigratingScreen` in `SetupScreen.kt`)
Shown automatically on cold launch whenever `SubsystemMigrator` needs to refresh the managed runtime layer or run schema migrations (see [LINUX_SUBSYSTEM_UPDATE_AND_USERS.md](LINUX_SUBSYSTEM_UPDATE_AND_USERS.md)).

- **Heading & progress:** Caracal emblem, **Updating Linux Environment**, indeterminate `LinearWavyProgressIndicator`, live step caption, and reassurance line (*"Your personal files and installed apps are preserved."*).
- **Rollback safety:** If updating fails, `SubsystemMigrator` restores `files/runtime-backup/` automatically.

### 3. `Apps` Tab (`AppsScreen.kt`)
Default tab once initialized:

- **Header:** Caracal icon, **Apps**, live status pill (`Debian 13 · ARM64` / `x86_64`), and **Refresh apps** icon button.
- **Responsive grid:** `1` column on Compact; `GridCells.Adaptive(minSize = 300.dp)` on Medium/Expanded.
- **Empty & starter state:** **Your workspace is ready** tonal card with **Open Store** CTA and **Recommended Apps** (**Foot Terminal**, **Mousepad**).
- **Uninstall confirmation:** Clicking **Uninstall** opens `UninstallConfirmationDialog` explaining that personal files in the home folder are preserved.

### 4. `Store` Tab (`StoreScreen.kt`)
Architecture-aware App Store sharing `AppStoreManager` and busy state with `Apps`:

- **Header & verification:** Host architecture pill, compatible/unavailable count summary, and **Verified Catalog** badge.
- **Search & category strip:** Rounded search bar (**Search apps**) and scrollable `FilterChip` row (`All`, `Installed`, `Development`, `Network`, `Office`, `Graphics`, `Audio & Video`, `System`).
- **Adaptive layouts:** Single-column list (Compact) or 2-column grid (Medium) with detail `AlertDialog`; canonical **List-Detail two-pane** (`weight(0.56f)` selectable list + `weight(0.44f)` persistent detail pane with compatibility table and actions) on Expanded (`>= 840.dp`).
- **Collapsible Activity Log:** Hidden by default; toggled via **Activity Log** / **Hide Log** pill chip.

### 5. `Settings` Tab (`SettingsScreen.kt`)
Adaptive single-column cards on Compact/Medium (`widthIn(max = 720.dp)`) and canonical **Master-Detail two-pane** on Expanded (`272.dp` category rail + right detail pane):

- **General & Updates:** **Software Updates** card (**Check for Updates**, **Install Updates**, update count badge) plus **Linux Environment** card (**Operating System**, **Account**, **Architecture**, **Display Service**, **Environment Schema**, and destructive **Reset Environment** dialog).
- **Input & Security:** Keyboard (`Hardware keyboard & IME`), Pointer & Scroll (`Buttons, hover & wheel`), **Network DNS** (live `ConnectivityManager` sync), **Workspace Isolation** (`Kernel Landlock (ABI N)` or `Standard sandbox`), and conditional **Background Process Limit** card (live `ON_RESUME` refresh).
- **Storage & Appearance:** **Match wallpaper colors** `Switch` toggle (`CaracalPreferences`) and **Files & Packages** summary (**Caracal Files** + `.deb` installer).
- **About & Legal:** Caracal version, **Caracal License (Apache License 2.0)** shortcut, **Open-Source Licenses** link (`LicensesActivity`), and **Developer Tools → Diagnostics & Shell** (`DiagnosticsActivity`).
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
├── licenses/
│   └── APACHE-2.0.txt                  # Copied from repository LICENSE by Gradle copyLicenseAsset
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

## UI & Logic Testing (Robolectric)

`:app` enables `unitTests.isIncludeAndroidResources = true` and runs Robolectric `4.18.1` (`@Config(sdk = [35])`) JVM tests with zero emulator overhead:
- `CaracalLogicRobolectricTest` — verifies `PhantomProcessDetector` against real `Settings.Global` values, `CaracalPreferences` persistence, bundled Ed25519 catalog loading, bundled `Apache-2.0` license asset loading, and `DebInstallerActivity` confirmation dialog creation.
- `CaracalScreensRobolectricTest` — renders `SetupScreen` (including conditional Background Process Limit visibility and expanded two-pane layout), `AppsScreen` (uninstall confirmation dialog), `StoreScreen` (expanded List-Detail + category filtering), `SettingsScreen` (license navigation & hidden disabled hint), and `LicensesScreen` (compact push-detail & medium two-pane search).
- `AdaptiveLayoutAndLicenseTest` — unit-tests width breakpoints, label formatters, and license catalog completeness/filtering.
