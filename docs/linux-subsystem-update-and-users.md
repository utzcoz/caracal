# Caracal Linux Subsystem Update & User Architecture

This document defines how Caracal packages, updates, isolates, and runs its Debian userspace across APK upgrades, independent `apt` updates, major Debian releases, and non-root `caracal` (`uid=1000`) sessions under `caracal-tracebox`. It builds on [architecture.md](architecture.md) and [security.md](security.md).

---

## 1. Rootfs Packaging Strategy

### 1.1 Three-Layer Ownership Model

Separating the filesystem into three layers keeps APK updates, Debian APT upgrades, and user data from overwriting each other.

```mermaid
flowchart TD
    subgraph Layer1["Layer 1: Immutable Base OS Image (On-Demand Signed Pack)"]
        Base["debian-13-trixie-slim (amd64 / arm64, SHA-256 + Ed25519 manifest)"]
    end

    subgraph Layer2["Layer 2: Caracal Runtime Layer (APK-Bundled + Optional Packs)"]
        CoreBins["Core Guest Binaries: /usr/local/bin/caracal-* (incl. caracal-sudo)"]
        Overlay["Caracal Overlay Configs: 99caracal-rootless, policy-rc.d, caracal.pa, session-local.conf, sudo -> caracal-sudo, caracal-apt"]
        MesaPack["Bundled MIT Mesa 25.0.0 Pack: /usr/local/lib/caracal/mesa/* (auto-synced offline)"]
    end

    subgraph Layer3["Layer 3: Mutable User Data & APT State (Device-Local)"]
        UserHome["User Data: /home/caracal/** (exposed via CaracalDocumentsProvider)"]
        AptState["Debian Package State: /var/lib/dpkg, /var/lib/apt, /usr/bin, /usr/lib"]
        UserEtc["User-Modified System Configs & Caches: /var/cache, /etc/*"]
    end

    Base -->|"Initial extraction (first-run or base slot upgrade)"| AptState
    CoreBins -->|"Updated atomically on APK upgrade"| Layer3
    Overlay -->|"Updated atomically on APK upgrade"| Layer3
    MesaPack -->|"Updated on GPU pack revision"| Layer3

    classDef host fill:#1E3A5F,stroke:#60A5FA,stroke-width:1.5px,color:#F8FAFC
    classDef rust fill:#7C2D12,stroke:#FB923C,stroke-width:1.5px,color:#FFF7ED
    classDef gpu fill:#4C1D95,stroke:#C084FC,stroke-width:1.5px,color:#FAF5FF
    classDef guest fill:#115E59,stroke:#2DD4BF,stroke-width:1.5px,color:#F0FDFA

    class Base host
    class CoreBins,Overlay rust
    class MesaPack gpu
    class UserHome,AptState,UserEtc guest

    style Layer1 fill:#172554,stroke:#60A5FA,stroke-width:2px,color:#DBEAFE
    style Layer2 fill:#431407,stroke:#E87435,stroke-width:2px,color:#FFEDD5
    style Layer3 fill:#042F2E,stroke:#14B8A6,stroke-width:2px,color:#CCFBF1
```

| Layer | Path Scope | Source of Truth | Mutated By |
| --- | --- | --- | --- |
| **Base OS Image** | Initial Debian 13 (`trixie/slim`) tree (`/usr`, `/bin`, `/lib*`, `/etc`, `/var/lib/dpkg`) | Signed remote `rootfs-manifest.json` | Extracted once on first-run or OS slot upgrade; owned by `dpkg`/`apt` thereafter. |
| **Caracal Runtime Layer** | `/usr/local/bin/caracal-*`, `{apt,apt-get,dpkg,apt-cache,sudo}`, `/usr/local/lib/caracal/mesa/*`, `/usr/local/libexec/caracal-*`, `/etc/apt/apt.conf.d/99caracal-*`, `/etc/dpkg/dpkg.cfg.d/99caracal-*`, `/etc/dbus-1/session-local.conf`, `/etc/pulse/caracal.pa`, `/usr/sbin/policy-rc.d`, `/etc/caracal/*` | APK `assets/guest-overlay/`, `guest-bins/<arch>/`, `mesa/<arch>/mesa-pack.tgz` | `SubsystemMigrator` and `BundledMesaPackInstaller` on startup (preserves custom Mesa packs; deletes stale `libcaracal_shim.so`). |
| **User Data & APT State** | `/home/caracal/**`, `/var/lib/dpkg/**`, `/var/lib/apt/**`, user packages in `/usr` and `/etc` | Local device state | User apps, `AppStoreManager`, `DebInstallerActivity`, `apt`/`dpkg`. Never overwritten by APK updates. |

> **Path rule:** All Caracal-managed artifacts install under `/usr/local/{bin,lib,libexec}` (and `/usr/local/lib/caracal/mesa`) so Debian packages never conflict with them.

### 1.2 APK-Bundled Assets vs. On-Demand Signed Packs

| Mechanism | Pros | Trade-offs | Decision |
| --- | --- | --- | --- |
| **APK-bundled runtime & Mesa pack** | Zero network needed for APK updates or first-run GPU; host libs, static `musl` helpers, and MIT-only Mesa `25.0.0` (~10 MB compressed per ABI split, pruned by `prune-split-apk-assets.py`) stay protocol-locked. | Adds ~10 MB per ABI split APK. | **Use for Core Runtime Layer and bundled Mesa pack** in per-ABI and `universal` APKs. |
| **On-demand signed CDN / OCI packs** | Keeps base OS out of APKs; refreshes Debian snapshots without re-uploading binaries; allows optional custom Mesa overrides. | Needs network on first run plus strict signing, resume, and mirror failover. | **Use for Base OS Image** (`debian-13-trixie-slim`, ~30 MB) and optional custom Mesa overrides. |

- **Direct distribution (GitHub Releases / F-Droid):** Publishes R8-shrunk per-ABI splits (`arm64-v8a`, `x86_64`) and a `universal` APK (`dev.caracal.app`), all checked for 16 KB `PT_LOAD` alignment (`scripts/check-licenses.sh --android-elf`).

### 1.3 Cryptographic Verification & Atomic Extraction

1. **Pinned Ed25519 key:** The APK bundles `assets/rootfs/rootfs-pubkey.ed25519`, checked via `Ed25519SignatureVerifier` in `:core-protocol` (JCA `Ed25519` with pure-Kotlin RFC 8032 fallback).
2. **Signed manifest fetch:** First-run fetches `rootfs-manifest.json` and detached base64 `rootfs-manifest.sig` (falling back to the bundled manifest offline). Verification fails closed before JSON parsing.
3. **Resumable archive verification:** Downloads stream to `files/downloads/<artifact>.part` with HTTP `Range` resume, checking 4 MiB `chunkSha256` entries (when set) and the full SHA-256 digest before extracting.
4. **Atomic staging & `app_data_file` compliance:**
   - Extracts into `files/rootfs-slots/<slot-id>.staging`, never over a live `files/rootfs`.
   - Converts hardlinks (`typeflag == '1'`) to relative symlinks via `Os.symlink` so `app_data_file` never fails with `EACCES` on `link(2)`.
   - Skips device nodes (`'3'`, `'4'`, `'6'`) and `dev/*` (`caracal-tracebox` bind-mounts `/dev`).
   - Ensures `(mode & 0o777) | 0o600` on regular files and `0o755` on runtime binaries.
   - Applies the runtime layer, writes `/etc/caracal/runtime-manifest.json` and `schema-version`, fsyncs, renames into place, and flips `files/rootfs` atomically.

### 1.4 Manifest Schema & On-Disk Layout

#### Remote / Bundled `rootfs-manifest.json` (signed by `rootfs-manifest.sig`)

```json
{
  "manifestVersion": 1,
  "generatedAt": "2026-05-01T00:00:00Z",
  "minApkVersionCode": 2,
  "protoVersion": 1,
  "baseImages": {
    "debian-13-trixie": {
      "codename": "trixie",
      "debianMajor": 13,
      "snapshotId": "20260415T000000Z",
      "artifacts": {
        "arm64": {
          "format": "tar.gz",
          "urls": [
            "https://releases.caracal.dev/rootfs/debian-13-trixie-arm64-20260415.tar.gz",
            "https://raw.githubusercontent.com/debuerreotype/docker-debian-artifacts/e36653f9967231373aeba7cff2102fd004ac4f4a/trixie/slim/oci/blobs/rootfs.tar.gz"
          ],
          "sha256": "2b70e040f7d132c8d366ee0223462552686510fb372ea5a83822973c30f19e36",
          "sizeBytes": 30213496,
          "chunkSizeBytes": 4194304,
          "chunkSha256": []
        },
        "amd64": {
          "format": "tar.gz",
          "urls": [
            "https://releases.caracal.dev/rootfs/debian-13-trixie-amd64-20260415.tar.gz",
            "https://raw.githubusercontent.com/debuerreotype/docker-debian-artifacts/69faaf492e77aff83e4c7fc401017c9d25ecde24/trixie/slim/oci/blobs/rootfs.tar.gz"
          ],
          "sha256": "6fc242d221a673263eabd14a9ad9584d3177c96e5cb504c891497338e2f912f5",
          "sizeBytes": 29855236,
          "chunkSizeBytes": 4194304,
          "chunkSha256": []
        }
      }
    }
  },
  "runtimePacks": {
    "mesa-zink-venus": {
      "version": "25.0.0-caracal1",
      "installPrefix": "/usr/local/lib/caracal/mesa",
      "minProtoVersion": 1,
      "maxProtoVersion": 1,
      "artifacts": {
        "arm64": {
          "format": "tar.xz",
          "urls": ["https://releases.caracal.dev/mesa/caracal-mesa-25.0.0-arm64.tar.xz"],
          "sha256": "<64-hex-sha256>",
          "sizeBytes": 24117248
        },
        "amd64": {
          "format": "tar.xz",
          "urls": ["https://releases.caracal.dev/mesa/caracal-mesa-25.0.0-amd64.tar.xz"],
          "sha256": "<64-hex-sha256>",
          "sizeBytes": 26214400
        }
      }
    }
  }
}
```

#### On-Disk Directory Layout

```text
context.filesDir/
├── rootfs -> rootfs-slots/debian-13           # Atomic symlink to active OS slot
├── rootfs-state.json                          # Host-side state (activeSlot, pendingUpgrade, lastMigratedApkCode)
├── home/                                      # Externalized persistent /home store for slot swaps
│   └── caracal/
├── rootfs-slots/
│   └── debian-13/
│       ├── etc/caracal/
│       │   ├── schema-version                 # Single integer, e.g. "18\n"
│       │   ├── runtime-manifest.json          # Inventory + SHA-256 of Caracal-managed files
│       │   └── resolv.conf.manual             # Opt-out sentinel for dynamic DNS
│       ├── home/caracal/                      # User home (or bind-mounted from filesDir/home/caracal)
│       ├── usr/local/bin/caracal-*            # Runtime binaries, caracal-sudo & portal helpers
│       └── usr/local/lib/caracal/mesa/        # Mesa Zink/Venus ICDs & libs
├── runtime-backup/<prevApkVersionCode>/       # Rollback snapshot of prior managed files
├── run/
│   ├── .migration.lock                        # Exclusive flock() during migration
│   ├── resolv.conf                            # Host DNS file bound at /etc/resolv.conf:ro
│   ├── proc/                                  # 0755 synthetic /proc telemetry (bound at /run/caracal-host/proc:ro)
│   ├── session/                               # 0700 (ctrl, input, present, audio_out, audio_in)
│   ├── caps/                                  # 0700 (camera, usb, portal, gpu, venus, elevate)
│   └── xdg/                                   # 0700 bound at /run/user/1000
└── secrets.enc                                # AndroidKeyStore AES-256-GCM secrets
```

#### Guest Stamp `/etc/caracal/runtime-manifest.json`

```json
{
  "manifestSchema": 1,
  "apkVersionCode": 42,
  "apkVersionName": "0.6.0",
  "arch": "arm64",
  "protoVersion": 1,
  "runtimeDigest": "<sha256-of-sorted-managed-entries>",
  "installedAt": "2026-05-01T12:34:56Z",
  "managedFiles": [
    {
      "path": "/usr/local/bin/caracal-compositor",
      "type": "file",
      "mode": "0755",
      "policy": "overwrite",
      "sha256": "<64-hex>"
    },
    {
      "path": "/usr/local/bin/apt",
      "type": "symlink",
      "target": "caracal-apt",
      "policy": "overwrite"
    },
    {
      "path": "/etc/apt/apt.conf.d/99caracal-rootless",
      "type": "file",
      "mode": "0644",
      "policy": "overwrite",
      "sha256": "<64-hex>"
    }
  ]
}
```

`/etc/caracal/schema-version` holds a single integer (currently `18`). It tracks structural rootfs migrations: `caracal` user creation, `/root` -> `/home/caracal`, XDG paths, fontconfig/KDE palette, portal helpers, `caracal-xdg-portal` D-Bus service, Chromium `--password-store=basic`, `kactivitymanagerd`, APT hooks, zero-`LD_PRELOAD` cleanup, `caracal-sudo`, and externalized `files/home/caracal` slots.

---

## 2. Updating the Linux Subsystem on APK Updates

### 2.1 Migration Trigger & Pipeline

On every cold launch (and before `CaracalHostService` starts the compositor), `SubsystemMigrator.ensureUpToDate(context)` runs a migration if any of these hold:

1. `BuildConfig.VERSION_CODE != runtimeManifest.apkVersionCode`.
2. `CURRENT_SCHEMA_VERSION > readInt("/etc/caracal/schema-version")`.
3. `bundledRuntimeDigest != runtimeManifest.runtimeDigest` (rebuilt dev/CI APK with same `versionCode`).
4. `/etc/caracal/runtime-manifest.json` or `/usr/local/bin/caracal-compositor` is missing or unreadable.

```mermaid
flowchart TD
    Start["App Launch / Service Start"] --> CheckRootfs{"Rootfs initialized? (etc/debian_version)"}
    CheckRootfs -->|No| Setup["First-Run Setup (SetupScreen)"]
    CheckRootfs -->|Yes| CheckStamp{"Stamp current? (versionCode + schemaVersion + runtimeDigest)"}

    CheckStamp -->|Yes| Normal["Start Main Shell / CaracalHostService"]
    CheckStamp -->|No| Lock["Acquire files/run/.migration.lock"]

    Lock --> Drain["Graceful Shutdown: Close Windows, Stop Compositor, :slot_0..15, HostSvc, :gpu"]
    Drain --> Backup["Backup previous Caracal-managed files to files/runtime-backup/"]
    Backup --> Stage["Stage new overlay & guest-bins (.caracal-new) + chmod + fsync"]
    Stage --> Swap["Atomic rename() per managed file + prune obsolete manifest paths"]
    Swap --> Schema["Run idempotent schema migrations (e.g. user creation, /root migration)"]
    Schema --> Verify["Verify ABI/Proto: tracebox --probe, compositor --version-json, shim check"]

    Verify -->|Pass| Commit["Atomically write runtime-manifest.json & schema-version"]
    Commit --> Unlock["Release lock & Launch Main Shell"]
    Verify -->|Fail| Rollback["Restore files/runtime-backup/ + old manifest"]
    Rollback --> RecoverUI["Show Migration Recovery Banner (Retry / Diagnostics)"]

    classDef host fill:#1E3A5F,stroke:#60A5FA,stroke-width:1.5px,color:#F8FAFC
    classDef rust fill:#7C2D12,stroke:#FB923C,stroke-width:1.5px,color:#FFF7ED
    classDef ok fill:#14532D,stroke:#4ADE80,stroke-width:1.5px,color:#F0FDFA
    classDef accent fill:#78350F,stroke:#FBBF24,stroke-width:1.5px,color:#FFFBEB
    classDef admin fill:#7F1D1D,stroke:#F87171,stroke-width:1.5px,color:#FEF2F2
    classDef decision fill:#334155,stroke:#94A3B8,stroke-width:1.5px,color:#F8FAFC

    class Start,Normal host
    class Setup accent
    class CheckRootfs,CheckStamp,Verify decision
    class Lock,Drain,Backup,Stage,Swap,Schema rust
    class Commit,Unlock ok
    class Rollback,RecoverUI admin
```

### 2.2 Atomic Upgrade of Managed Files

- **Ownership boundary:** `SubsystemMigrator` writes only paths listed in the bundled `runtime-inventory.json`:
  - `/usr/local/bin/caracal-{compositor,audio-fwd,gpu-probe,apt,sudo,notify,open-url,open-file,save-file,print,secret,xdg-portal,kde-session,setup-chinese}`
  - `/usr/share/dbus-1/services/org.freedesktop.portal.Desktop.service`
  - `/usr/local/bin/sudo` and symlinks `/usr/local/bin/{apt,apt-get,dpkg,apt-cache}`
  - `/usr/local/lib/caracal/mesa/*` (stale `/usr/local/lib/libcaracal_shim.so` is removed on migration)
  - `/usr/local/libexec/caracal-post-dpkg`
  - `/etc/apt/apt.conf.d/99caracal-{rootless,post-hooks}`, `/etc/apt/preferences.d/99caracal-pins`
  - `/etc/dpkg/dpkg.cfg.d/99caracal-rootless`, `/etc/chromium.d/99-caracal`
  - `/etc/fonts/conf.d/64-caracal-cjk.conf`, `/etc/xdg/kdeglobals`
  - `/etc/pulse/caracal.pa`, `/usr/sbin/policy-rc.d`, `/etc/profile.d/caracal-{env,kde,locale}.sh`
  - `/etc/caracal/{runtime-manifest.json,schema-version}`
- **Atomic swap:** Writes to `<dest>.caracal-new.<pid>`, sets exact mode (`0755` or `0644`), calls `fsync(fd)`, and `rename()`s over `<dest>` (same for symlinks via `Os.symlink` + `Os.rename`).
- **Obsolete pruning:** Compares old vs. new manifests. Unlinks removed symlinks only if `readlink` matches, and deletes removed files only if SHA-256 matches (or they live under `/usr/local/lib/caracal/` or `/etc/caracal/`). Customized obsolete configs are renamed to `<path>.caracal-preserved`.
- **Untouched paths:** Never deletes or rewrites `/home/**`, `/var/lib/dpkg/**`, `/var/lib/apt/**`, or Debian-owned files in `/usr/bin` or `/usr/lib`.

### 2.3 Protocol Checks, Safe Restart & Rollback

Android updates host `.so` libs automatically, while guest binaries stay in `files/rootfs/` until migrated.

- **Version contract:** `PROTO_VERSION: u16 = 1` applies across `CRCW`, `CRNP`, `CRDB`, `CRCM`, `CRUS`/`CRBK`, `CRGS`, `CRLB`, `CRPT`, and `CREV`. `caracal-compositor --version-json` reports:
  ```json
  {"component":"caracal-compositor","protoVersion":1,"minProtoVersion":1,"maxProtoVersion":1,"abi":"arm64","buildCommit":"<git-sha>"}
  ```
- **Sequence:**
  1. Acquire exclusive `FileChannel.lock()` on `files/run/.migration.lock` and re-check `schemaVersion`, `apkVersionCode`, and `runtimeDigest`.
  2. Stop the compositor and `CaracalHostService` via `onBeforeMutate`.
  3. Snapshot existing managed files to `files/runtime-backup/<prevVersionCode>/`.
  4. Apply staged updates and schema migrations, remove stale `libcaracal_shim.so`, and write `runtime-manifest.json`.
  5. Run `caracal-compositor --version-json` via `TraceboxBackend.runCommand` to verify `component`, `protoVersion`, and `abi`.
  6. Keep `runtime-backup/<prevVersionCode>/` until the first successful `ctrl.sock` connection, then prune it.
  7. On failure, restore the backup atomically, release the lock, and show a recovery prompt without touching `/home/caracal`.

### 2.4 Major Debian Base Upgrades (`trixie` -> `forky`)

| Approach | How It Works | Trade-offs | Policy |
| --- | --- | --- | --- |
| **Side-by-side slot** | Externalizes `/home` to `files/home/caracal`, saves `apt-mark showmanual`, extracts new base into `files/rootfs-slots/debian-14.staging`, verifies boot, flips `files/rootfs`, and offers 1-tap reinstall. | Needs ~150 MB+ temp disk space; avoids half-broken `dpkg` states; instant rollback by flipping the symlink back. | **Default path** (prompted in Settings, never forced). |
| **In-place `apt full-upgrade`** | User switches `debian.sources` from `trixie` to `forky` and runs `apt update && apt full-upgrade`. | Uses less disk and preserves `/etc` tweaks; higher risk of interrupted maintainer scripts. | **Advanced users only** (shows pre-upgrade warning and recovery guard). |

```mermaid
flowchart LR
    subgraph Persistent["Persistent Across Major OS Upgrades"]
        Home["files/home/caracal -> /home/caracal"]
        PkgList["Saved manual package list (apt-mark showmanual)"]
    end

    SlotOld["files/rootfs-slots/debian-13 (Old Slot - Kept Until Confirmed)"]
    SlotNew["files/rootfs-slots/debian-14 (New Slot - Verified)"]
    Active["files/rootfs (Atomic Symlink)"]

    SlotOld -.->|"Instant rollback if boot fails"| Active
    Active -->|"Flip pointer on verify pass"| SlotNew
    Home -->|"Bind-mounted into active slot"| SlotNew
    PkgList -->|"Optional 1-tap app reinstall"| SlotNew

    classDef rust fill:#7C2D12,stroke:#FB923C,stroke-width:1.5px,color:#FFF7ED
    classDef guest fill:#115E59,stroke:#2DD4BF,stroke-width:1.5px,color:#F0FDFA
    classDef ok fill:#14532D,stroke:#4ADE80,stroke-width:1.5px,color:#F0FDFA
    classDef accent fill:#78350F,stroke:#FBBF24,stroke-width:1.5px,color:#FFFBEB

    class Home,PkgList guest
    class SlotOld accent
    class SlotNew ok
    class Active rust

    style Persistent fill:#042F2E,stroke:#14B8A6,stroke-width:2px,color:#CCFBF1
```

---

## 3. APT Updates Without Updating the APK

### 3.1 Rootless `dpkg` & `apt` Config

#### `/etc/apt/apt.conf.d/99caracal-rootless`

```apt
// Do not drop privileges to _apt inside a single-UID Android untrusted_app sandbox.
APT::Sandbox::User "root";

// Avoid requiring a /dev/pts PTY when run non-interactively from Android host.
Dir::Log::Terminal "";

// Wait cleanly for concurrent Store / Settings / terminal APT invocations.
DPkg::Lock::Timeout "120";

// Resilient network downloads across mobile/Wi-Fi handoffs.
Acquire::Retries "3";
Acquire::http::Timeout "30";
Acquire::https::Timeout "30";

Dpkg::Options {
   "--force-not-root";
   "--force-bad-path";
   "--force-confdef";
   "--force-confold";
};
```

#### `/etc/dpkg/dpkg.cfg.d/99caracal-rootless`

```text
force-not-root
force-bad-path
force-confdef
force-confold
```

#### `/usr/sbin/policy-rc.d` (`0755`)

```sh
#!/bin/sh
# Forbid maintainer scripts from starting init/systemd services inside Caracal.
exit 101
```

Putting `DPkg::Lock::Timeout "120"` in `99caracal-rootless` ensures direct `/usr/bin/apt-get` calls behave the same as `/usr/local/bin/caracal-apt`.

### 3.2 Dynamic DNS Refresh (`HostDnsResolver`)

Static `/etc/resolv.conf` breaks on split-DNS Wi-Fi, captive portals, VPNs, and IPv6/NAT64 networks.

```mermaid
flowchart LR
    AndroidNet["Android ConnectivityManager (NetworkCallback + getLinkProperties)"] --> DnsSync["HostDnsResolver (Kotlin)"]
    DnsSync -->|"Extract dnsServers + domains (fallback 8.8.8.8 / 1.1.1.1 / 2001:4860:4860::8888)"| WriteFile["Atomic rename -> files/run/resolv.conf (0644)"]
    WriteFile -->|"tracebox bind-mount (-b files/run/resolv.conf:/etc/resolv.conf:ro)"| GuestResolv["Guest /etc/resolv.conf (Live across network switches)"]

    classDef host fill:#1E3A5F,stroke:#60A5FA,stroke-width:1.5px,color:#F8FAFC
    classDef rust fill:#7C2D12,stroke:#FB923C,stroke-width:1.5px,color:#FFF7ED
    classDef guest fill:#115E59,stroke:#2DD4BF,stroke-width:1.5px,color:#F0FDFA
    classDef accent fill:#78350F,stroke:#FBBF24,stroke-width:1.5px,color:#FFFBEB

    class AndroidNet host
    class DnsSync accent
    class WriteFile rust
    class GuestResolv guest
```

- Uses install-time `ACCESS_NETWORK_STATE`.
- Listens via `ConnectivityManager.NetworkCallback` while `CaracalHostService` runs and refreshes before standalone `TraceboxBackend` commands.
- Falls back to `8.8.8.8`, `1.1.1.1`, and `2001:4860:4860::8888` when `LinkProperties.dnsServers` is empty.
- Writes atomically to `files/run/resolv.conf`, bound `:ro` at `/etc/resolv.conf` (skipped if `/etc/caracal/resolv.conf.manual` exists).
- Settings (**Mirrors**, `MirrorSettingsActivity` / `DebianMirrorConfig`) provides presets for Official Debian, TUNA, USTC, Aliyun, BFSU, Tencent Cloud, NJU, and Custom Deb822 URIs with latency probing.

### 3.3 Protecting the Runtime Layer from Debian Upgrades

1. **Isolation under `/usr/local/`:** Debian Policy keeps `.deb` packages out of `/usr/local/`, so `apt upgrade` does not overwrite Caracal files.
2. **Non-destructive Mesa ICDs:** Caracal installs Mesa under `/usr/local/lib/caracal/mesa/` rather than `/usr`. It exports `VK_ICD_FILENAMES`, `LIBGL_DRIVERS_PATH`, `__EGL_VENDOR_LIBRARY_DIRS`, `VN_DEBUG=vtest`, `VN_PERF=no_fence_feedback,no_event_feedback,no_query_feedback`, `VTEST_SOCKET_NAME=/run/caracal-host/caps/venus.sock`, and prepends `LD_LIBRARY_PATH`.
3. **APT pins (`99caracal-pins`):** Pins `systemd-sysv` and `initramfs-tools` to `-1`; `policy-rc.d` blocks daemon starts (`dbus`, `udev`, `cron`, `cups`).
4. **Dynamic `PT_INTERP` & static `musl` helpers:** `caracal-loader` maps whatever `ld-linux` `libc6` provides. `caracal-compositor`, `caracal-audio-fwd`, `caracal-xdg-portal`, and `caracal-sudo` are static `musl` with zero `DT_NEEDED`. Guest apps run with zero `LD_PRELOAD`.
5. **Post-dpkg cache hook (`99caracal-post-hooks`):** Runs `/usr/local/libexec/caracal-post-dpkg || true`, refreshing `glib-compile-schemas`, `gdk-pixbuf-query-loaders`, `update-mime-database`, `update-desktop-database`, and `fc-cache -s` only when mtimes change.

### 3.4 Optional Signed Caracal Guest APT Repo

```deb822
Types: deb
URIs: https://apt.caracal.dev/debian
Suites: trixie
Components: main
Architectures: arm64 amd64
Signed-By: /usr/share/keyrings/caracal-archive-keyring.gpg
```

Packages declare `Depends: caracal-proto-abi (= <N>)`. `SubsystemMigrator` writes `/etc/apt/preferences.d/98caracal-proto-pin` so APT holds back packages built for a newer host `PROTO_VERSION`.

### 3.5 Update Flow & Android Lifecycle Safety

- **Software Updates card:** Runs `apt-get update` + `apt-get -s -o Debug::NoLocking=true upgrade` to display available updates, with **Check** and **Install** actions.
- **Foreground execution:** `apt upgrade` runs under a foreground service notification (`SPECIAL_USE`, bounded wake/Wi-Fi lock) to survive Doze.
- **Phantom Process Cap:** `XZ_OPT="-T1"`, `ZSTD_NBTHREADS=1`, and `policy-rc.d` keep concurrent children around 6–8 (under the default 32-process cap).
- **Interrupted transaction recovery:** Non-empty `/var/lib/dpkg/updates/` triggers `DEBIAN_FRONTEND=noninteractive dpkg --configure -a` automatically.

---

## 4. Linux User Design

### 4.1 Why Not Run Desktop Apps as `uid=0`

| Problem | Effect |
| --- | --- |
| **Root refusal** | Chromium, Electron (VS Code, Obsidian), and VLC refuse to run as `uid=0` without unsafe flags like `--no-sandbox`. |
| **UI warnings** | Apps show root-session banners or disable features. |
| **Daemon quirks** | PulseAudio, D-Bus, and XDG portals expect a non-zero UID and `XDG_RUNTIME_DIR=/run/user/1000`. |
| **Accidental corruption** | Scripts or extensions can freely overwrite `/etc`, `/usr/local/bin`, or `/var/lib/dpkg`. |
| **DocumentsProvider leak** | Exposing `/root` mixes hidden admin dotfiles into Android Files. |

### 4.2 Standard User (`caracal`, `uid=1000`, `gid=1000`)

- **Account:** `caracal`, UID/GID `1000:1000`, home `/home/caracal`, shell `/bin/bash`, supplementary groups `sudo` (27), `audio` (29), `video` (44), `plugdev` (46), `render` (992).
- **`/etc/passwd`:** `caracal:x:1000:1000:Caracal User:/home/caracal:/bin/bash`
- **`/etc/group`:** `caracal:x:1000:` plus membership in `sudo`, `audio`, `video`, `plugdev`, `render`.
- **`/etc/shadow`:** `caracal:!:19800:0:99999:7:::` (password locked; Android handles device auth).

#### Session Environment

| Variable | Value | Notes |
| --- | --- | --- |
| `USER` / `LOGNAME` | `caracal` | POSIX login identity |
| `HOME` | `/home/caracal` | Used for all desktop and terminal apps |
| `SHELL` | `/bin/bash` | Default shell |
| `XDG_RUNTIME_DIR` | `/run/user/1000` | Bound from `filesDir/run/xdg` (`0700`); `/run/xdg` symlink kept |
| `XDG_CONFIG_HOME` | `/home/caracal/.config` | App configs |
| `XDG_DATA_HOME` | `/home/caracal/.local/share` | App data & `.desktop` files |
| `XDG_CACHE_HOME` | `/home/caracal/.cache` | Thumbnails & shader/Mesa caches |
| `XDG_STATE_HOME` | `/home/caracal/.local/state` | Logs & UI state |
| `WAYLAND_DISPLAY` | `wayland-0` | `/run/user/1000/wayland-0` |
| `DBUS_SESSION_BUS_ADDRESS` | `unix:path=/run/user/1000/bus` | Shared session D-Bus with `caracal-xdg-portal` |
| `PULSE_SERVER` | `unix:/run/user/1000/pulse/native` | Matches `caracal.pa` |
| `CARACAL_CAPS_DIR` | `/run/caracal-host/caps` | Per-app sockets (`gpu.sock`, `portal.sock`; optional `camera`, `usb`, `elevate`) |
| `CARACAL_HOST_DIR` | `/run/caracal-host/session` | Mounted only for `caracal-compositor` |

### 4.3 Dual-Persona UID/GID Emulation (`caracal-tracebox`)

All guest processes run under the single real Android `untrusted_app` UID. `caracal-tracebox` emulates `uid=1000` for apps and `uid=0` for APT/dpkg.

```mermaid
flowchart TD
    Host["Android Host (Real UID = u0_aXXX, untrusted_app)"]

    subgraph DesktopSlot["Desktop App / Terminal Slot (:slot_N)"]
        TBUser["caracal-tracebox --uid 1000 --gid 1000 --groups 1000,27,29,44,46 --landlock-profile=user"]
        App["GTK / Electron / Foot Terminal (geteuid() == 1000, HOME=/home/caracal)"]
        LandlockUser["Kernel Landlock: RW=/home/caracal,/tmp,/run/user/1000; RO=/etc,/usr,/var"]
        TBUser --> LandlockUser --> App
    end

    subgraph AdminTask["Elevated Admin / APT Invocation (Host-Spawned or sudo Broker)"]
        TBRoot["caracal-tracebox --uid 0 --gid 0 --landlock-profile=admin"]
        Apt["apt-get / dpkg (geteuid() == 0, LD_PRELOAD stripped, policy-rc.d=101)"]
        LandlockAdmin["Kernel Landlock: RW=rootfs/**; Denied=filesDir/secrets.enc, run/session/"]
        TBRoot --> LandlockAdmin --> Apt
    end

    Host -->|"Launch desktop app"| TBUser
    Host -->|"AppStoreManager / Settings Update / DebInstaller"| TBRoot
    App -->|"Interactive sudo: pass PTY fds via SCM_RIGHTS to elevation broker"| Host

    classDef host fill:#1E3A5F,stroke:#60A5FA,stroke-width:1.5px,color:#F8FAFC
    classDef rust fill:#7C2D12,stroke:#FB923C,stroke-width:1.5px,color:#FFF7ED
    classDef guest fill:#115E59,stroke:#2DD4BF,stroke-width:1.5px,color:#F0FDFA
    classDef admin fill:#7F1D1D,stroke:#F87171,stroke-width:1.5px,color:#FEF2F2

    class Host host
    class TBUser,LandlockUser rust
    class App guest
    class TBRoot,LandlockAdmin,Apt admin

    style DesktopSlot fill:#042F2E,stroke:#14B8A6,stroke-width:2px,color:#CCFBF1
    style AdminTask fill:#450A0A,stroke:#EF4444,stroke-width:2px,color:#FEE2E2
```

- **Flags:** `--uid <u32>`, `--gid <u32>`, `--groups <g1,g2,...>`, `--landlock-profile <user|compositor|admin|none>` (`-0` aliases `--uid 0 --gid 0 --groups 0`).
- **State:** `VirtCred` in `crates/caracal-tracebox/src/sigsys.rs` holds `{ ruid, euid, suid, rgid, egid, sgid, groups }` and is inherited across fork/vfork/clone.

| Syscall Group | `--uid 1000` (User) | `-0` / `--uid 0` (Admin) |
| --- | --- | --- |
| `getuid`, `geteuid`, `getgid`, `getegid` | Return `1000` | Return `0` |
| `getresuid`, `getresgid`, `getgroups` | `1000` / configured supplementary GIDs | `0` / `[0]` |
| `set*uid`, `set*gid`, `setgroups` | No-op for `1000`; `-EPERM` otherwise | Return `0` |
| `capget` / `capset` | Empty caps; `-EPERM` for non-empty `capset` | Return `0` |
| `*chown*` | `-EPERM` unless `1000:1000` | Return `0` |
| `newfstatat`, `statx`, `fstat` | `/home/caracal`, `/run/user/1000`, `/tmp`, `/dev/shm` -> `1000:1000`; system paths -> `0:0` | System paths `0:0`; `/home/caracal` `1000:1000` |
| Mutating path syscalls | Virtual `-EACCES` on `/etc`, `/usr`, `/bin`, `/sbin`, `/lib*`, `/var/lib/{dpkg,apt}`, `/root` | Allowed (except `:ro` late binds -> `-EROFS`) |

Prefix-based `stat` ownership rewriting avoids maintaining an xattr/SQLite metadata DB while satisfying `ssh`, Wayland, PulseAudio, D-Bus, and `sudoers` checks.

#### Elevation via `sudo`

Because `PR_SET_NO_NEW_PRIVS` and Landlock are irreversible inside a slot:

1. **Host-initiated admin:** `AppStoreManager` and `DebInstallerActivity` spawn `caracal-tracebox -0 --landlock-profile=admin` directly.
2. **Interactive `sudo`:** `/usr/local/bin/sudo` (`caracal-sudo`) connects to `caps/elevate.sock` (`0600`, `SO_PEERCRED`), sends `argv`, sanitized env (`LD_PRELOAD` stripped), `cwd`, and `[0, 1, 2]` PTY fds via `SCM_RIGHTS`. `CaracalElevationBroker` enforces Settings/MDM policy (and `ElevationPromptActivity` for non-APT commands) and spawns an isolated admin runner.

### 4.4 `CaracalDocumentsProvider` Scoping

- Exposes only `ROOT_HOME` (**Caracal Files**), resolved via `RootfsSlotManager.resolveUserHomeDir(filesDir)`. Never exposes `/etc`, `/usr`, or `/root`.
- Calls `verifyCanonicalBound(rootDir, candidate, docId)` on every file operation to reject symlink escapes.
- Reports free space via `StorageManager.getAllocatableBytes(...)` with `StatFs.availableBytes` fallback.

### 4.5 Landlock Confinement

`crates/caracal-tracebox/src/landlock.rs` probes `landlock_abi()` and applies ABI v1–v5 rules (v2 `REFER`, v3 `TRUNCATE`, v4 TCP deny for `--no-net`, v5 `IOCTL_DEV`) before `install_seccomp()`. Virtual UID emulation never changes real kernel credentials, so `SO_PEERCRED` always validates `u0_aXXX`, and `session/` vs `caps/` mount separation remains mandatory.

| Profile | Read + Execute | Read + Write | Denied |
| --- | --- | --- | --- |
| **`user` (`--uid 1000`)** | `/usr`, `/bin`, `/sbin`, `/lib*`, `/etc`, `/var`, `/opt`, `nativeLibraryDir`, `/proc`, `/sys`, `/dev`, `/run/caracal-host/proc:ro`, `:ro` binds | `/home/caracal`, `/tmp`, `/var/tmp`, `/dev/shm`, `run/xdg`, authorized `run/caps/<sock>`, RW SAF binds | Writes to `/etc`, `/usr`, `/var/lib/dpkg`, `/root`, `:ro` binds; TCP under `--no-net`; `secrets.enc`; `run/session` |
| **`compositor` (`--uid 1000`)** | Same RO system paths + `nativeLibraryDir` + `/run/caracal-host/proc:ro` | `run/session`, `run/xdg`, `/tmp`, `/dev/shm` | Writes to `/etc`, `/usr`, `/home/caracal`; `secrets.enc` |
| **`admin` (`-0`)** | `nativeLibraryDir`, `/proc`, `/sys`, `/dev` | `<rootfs>/**`, `filesDir/tmp/store-install` | `secrets.enc`, `run/session` |

When `landlock_abi() == 0`, Caracal logs the downgrade and relies on virtual DAC (`-EACCES`) plus `run/session/` omission.

### 4.6 Migration from Legacy `/root` Installs

When advancing `schema-version` from `0`/`1` to `2`:

1. Append `caracal` (`1000:1000`) to `/etc/passwd`, `/etc/group`, and `/etc/shadow`; create `/home/caracal` skeleton (`0755`, `0700` for `.config`/`.cache`).
2. Move non-skeleton `/root` entries to `/home/caracal` (collisions go to `/home/caracal/Migrated-From-Root/`).
3. Rewrite literal `/root/` prefixes in `.config/gtk-3.0/bookmarks` and `.config/user-dirs.dirs`.
4. Create `/run/user/1000`, symlink `/run/xdg -> /run/user/1000`, and update `caracal.pa`.
5. Write `/root/README_MOVED.txt` and `2\n` to `/etc/caracal/schema-version`. Each step is idempotent on retry.

---

## Implementation Status

| Component | Status |
| --- | --- |
| `caracal-tracebox` | Done: `VirtCred`, `:ro` / `--no-net`, Landlock v1–v5, per-PID `cwd` cache, zero-alloc `SYS_fstat`, `mknodat`/`*xattr`, `MAX_EXEC_ARGS=4096` / `MAX_EXEC_SCRATCH=256 KiB`, `SIGSYS` rewriting, `/proc`+`/sys`+`/dev/block` SELinux blocks, V4L2 FIFO bridge, in-tracer SysV IPC (`sem_otime`/`sem_ctime`) + `SCM_CREDENTIALS` (zero `LD_PRELOAD`). |
| `caracal-compositor` | Done: `--version-json`, desktop Wayland extensions, `present.sock` reconnect, IME preedit/delete-surrounding, Qt6 LibreOffice quirks, client-scoped `wl_pointer` transitions (`leave_pointer_surface()`), `caracal-xdg-portal`, and static `musl` `caracal-sudo`. |
| `caracal-proto` & `caracal-host` | Done: `CREV` protocol (25-mode fuzzer) and `elevate.sock` listener (`0600`, `SO_PEERCRED`, `SCM_RIGHTS` `[0, 1, 2]`, signal forwarding, orphan cleanup). |
| `core-protocol` & `prebuilts/` | Done: JCA + RFC 8032 `Ed25519SignatureVerifier`, `Ed25519Keyring`, `ManifestFreshnessPolicy`, bundled keyrings, signed `rootfs-manifest`, `verify-rootfs-manifest.sh`, and optional `MESA_SIGN_KEY`. |
| `backend-tracebox` | Done: `RootfsManifest`, `RootfsStoragePreflight`, throttled `ResumableChunkedDownloader` (100 ms ticks), `RootfsSlotManager`, `SubsystemMigrator` (schema v18, `.migration.lock`, rollback), `HostDnsResolver`, and `DebianMirrorConfig`. |
| `android/app` | Done: `:slot_0..15` `uid=1000` apps, `-0` APT/dpkg, `CaracalElevationBroker`, `RemoteCatalogUpdater`, `AppUpdateChecker`, `EnterprisePolicyManager`, `ProcessExitDiagnostics`, `StoragePreflight`, `SubsystemRepairHelper`, `UiProgressCoalescer`/`UiLogBatcher`, monotonic `deriveVersionCode`, `#apt:`/`#jb:`/`npmPackage` resolvers, `CARACAL_XKB_LAYOUT`, 5 locales, themes, Mirrors, Permissions, Shared Folders, and Software Updates. |
| `guest-overlay/` & `prebuilts/` | Done: `DPkg::Lock::Timeout "120"`, post-dpkg hooks, `99caracal-pins`, Chromium `99-caracal`, `session-local.conf`, portal service, CJK fontconfig, BreezeDark `kdeglobals`, `caracal-kde-session`, `caracal.pa`, and `/usr/local/` prefixes. |
| Guest APT repo (`apt.caracal.dev`) | Planned: protocol-gated packages pinned via `/etc/apt/preferences.d/98caracal-proto-pin`. |
| Periodic APT index check | Planned: optional `WorkManager` job on unmetered Wi-Fi. |
