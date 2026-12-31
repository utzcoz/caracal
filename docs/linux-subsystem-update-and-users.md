# Caracal Linux Subsystem Update & User Architecture

This document defines how Caracal packages, updates, maintains, and isolates its Debian Linux userspace across Android APK updates, independent `apt` upgrades, major Debian base releases, and non-root desktop user execution under `caracal-tracebox` from Android 14 (`untrusted_app`).

It builds directly on [architecture.md](architecture.md) and [security.md](security.md).

---

## 1. Rootfs Packaging Strategy

### 1.1 Three-Layer Separation Model

Caracal separates the Linux filesystem into three logical ownership layers so that Android APK updates, Debian APT upgrades, and user data never overwrite each other.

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

| Layer | Ownership & Path Scope | Source of Truth | Mutated By |
| --- | --- | --- | --- |
| **Base OS Image** | Initial Debian 13 (`trixie/slim`) tree (`/usr`, `/bin`, `/lib*`, `/etc`, `/var/lib/dpkg`) | Signed remote `rootfs-manifest.json` (CDN / OCI mirror) | Extracted once on first-run or side-by-side major OS upgrade; thereafter owned by Debian `dpkg`/`apt`. |
| **Caracal Runtime Layer** | `/usr/local/bin/caracal-*`, `/usr/local/bin/{apt,apt-get,dpkg,apt-cache,sudo}`, `/usr/local/lib/caracal/mesa/*`, `/usr/local/libexec/caracal-*`, `/etc/apt/apt.conf.d/99caracal-*`, `/etc/dpkg/dpkg.cfg.d/99caracal-*`, `/etc/dbus-1/session-local.conf`, `/etc/pulse/caracal.pa`, `/usr/sbin/policy-rc.d`, `/etc/caracal/*` | APK `assets/guest-overlay/`, `assets/guest-bins/<arch>/`, and `assets/mesa/<arch>/mesa-pack.tgz` (plus optional custom packs) | `SubsystemMigrator` and `BundledMesaPackInstaller` on APK startup (preserving user-installed custom Mesa packs); **never** owned by upstream Debian packages. Stale `/usr/local/lib/libcaracal_shim.so` is removed on migration. |
| **User Data & APT State** | `/home/caracal/**`, `/var/lib/dpkg/**`, `/var/lib/apt/**`, user-installed packages under `/usr` and `/etc` | Local device state | User apps, `AppStoreManager`, `DebInstallerActivity`, `apt` / `dpkg`. **Never** deleted or overwritten by APK updates. |

> **Path Standardization:** All build scripts (`prebuilts/build-rootfs.sh`, `prebuilts/build-mesa.sh`, `scripts/build-guest-arm64.sh`) and `RootfsProvisioner.kt` install Caracal-managed artifacts strictly under `/usr/local/{bin,lib,libexec}` (and `/usr/local/lib/caracal/mesa`) so Debian Policy guarantees upstream packages never overwrite or conflict with Caracal binaries.

### 1.2 APK-Bundled Assets vs. On-Demand Signed Packs

| Packaging Mechanism | Pros | Cons / Constraints | Caracal Decision |
| --- | --- | --- | --- |
| **APK-bundled `assets/guest-bins/<arch>`, `assets/guest-overlay/` & `assets/mesa/<arch>/mesa-pack.tgz`** | Zero network requirement during APK updates and first-run GPU enablement; host (`libcaracal_host.so`, `libcaracal_tracebox.so`, `libcaracal_loader.so`, `libcaracal_gpu.so`, `libcaracal_virgl_{server,render_server}.so`), static `musl` guest helpers (`caracal-compositor`, `caracal-audio-fwd`, `caracal-xdg-portal`, `caracal-sudo`), and MIT-only Mesa `25.0.0` (`~10 MB` `arm64`, pruned per ABI split by `scripts/prune-split-apk-assets.py`) are always protocol-locked and auto-synced offline on startup by `BundledMesaPackInstaller`. | Slightly larger APK (~10 MB compressed Mesa pack per ABI split). | **Use for Core Runtime Layer & Bundled Mesa GPU Pack** in per-ABI (`arm64-v8a`, `x86_64`) and `universal` APKs. |
| **On-demand signed CDN / OCI Rootfs & Custom Mesa Packs** | Keeps APKs free of full rootfs images; allows pinning refreshed Debian security snapshots without re-uploading binaries; supports optional custom Mesa pack downloads via `MesaPackDownloader`. | Requires network during first-run initialization; demands strict cryptographic verification, resumable download handling, and mirror failover. | **Use for Base OS Image** (`debian-13-trixie-slim`, ~30 MB) and **Optional Custom Mesa Overrides**, verified via Ed25519-signed manifest + SHA-256 digests. |

#### APK Packaging Layout

- **Direct distribution (GitHub Releases / F-Droid, `.apk`):** Publishes R8-shrunk, resource-shrunk per-ABI splits (`arm64-v8a`, `x86_64`) alongside a `universal` APK (`dev.caracal.app`), all verified for 16 KB `PT_LOAD` ELF alignment (`scripts/check-licenses.sh --android-elf`).

### 1.3 Cryptographic Verification & Atomic Extraction

1. **Pinned Ed25519 Root Key:** The APK bundles a pinned X.509 DER Ed25519 public key (`assets/rootfs/rootfs-pubkey.ed25519`), verified via the shared `Ed25519SignatureVerifier` in `:core-protocol` (JCA `Ed25519` with a pure-Kotlin RFC 8032 fallback).
2. **Signed Manifest Fetch:** On first-run (or major OS upgrade), Caracal fetches `rootfs-manifest.json` and detached raw 64-byte base64 signature `rootfs-manifest.sig` (falling back to the APK-bundled pinned manifest offline if cache is present). Verification fails closed (`SecurityException`) before parsing JSON.
3. **Chunked / Resumable Tarball Verification:** Large downloads write to `files/downloads/<artifact>.part` using HTTP `Range` resume when supported. Each 4 MiB chunk (if `chunkSha256` is populated) and the complete archive are checked against their pinned SHA-256 digest before extraction begins.
4. **Atomic Staging & Android `app_data_file` Compliance:**
   - `RootfsProvisioner.extractTarGz` / `extractTarZst` extracts into a sibling staging directory `files/rootfs-slots/<slot-id>.staging` — never directly over a live `files/rootfs`.
   - **Hardlink-to-relative-symlink conversion:** Tar entries with `typeflag == '1'` are converted to relative symlinks via `Os.symlink(computeRelativePath(name, target), outFile)` so Android SELinux `app_data_file` never raises `EACCES` on `link(2)`.
   - **Special nodes skipped:** Device nodes (`'3'`, `'4'`, `'6'`) and `dev/*` entries are skipped (`caracal-tracebox` bind-mounts `/dev` safely).
   - **Executable & owner bits:** Every extracted regular file enforces owner read/write `(mode & 0o777) | 0o600`, and runtime binaries/scripts enforce `0o755`.
   - **Commit:** After applying the Caracal Runtime Layer and writing `/etc/caracal/runtime-manifest.json` + `/etc/caracal/schema-version`, the staging directory is fsynced and atomically renamed to `files/rootfs-slots/<slot-id>`, and the active pointer (`files/rootfs` symlink or `files/rootfs-state.json`) is flipped atomically.

### 1.4 Manifest Schema & On-Disk Stamp Layout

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

#### On-Disk Directory & Stamp Layout

```text
context.filesDir/
├── rootfs -> rootfs-slots/debian-13           # Atomic symlink to active OS slot
├── rootfs-state.json                          # Host-side state (activeSlot, pendingUpgrade, lastMigratedApkCode)
├── home/                                      # Optional externalized persistent /home store for slot swaps
│   └── caracal/
├── rootfs-slots/
│   └── debian-13/
│       ├── etc/caracal/
│       │   ├── schema-version                 # Single integer, e.g. "18\n"
│       │   ├── runtime-manifest.json          # Exact inventory + SHA-256 of every Caracal-managed file
│       │   └── resolv.conf.manual             # Optional user opt-out sentinel for dynamic DNS
│       ├── home/caracal/                      # User home (or bind-mounted from filesDir/home/caracal)
│       ├── usr/local/bin/caracal-*            # Caracal runtime binaries, caracal-sudo & portal helpers
│       └── usr/local/lib/caracal/mesa/        # Optional Mesa Zink/Venus ICDs & libs
├── runtime-backup/<prevApkVersionCode>/       # Small backup of prior Caracal-managed files for rollback
├── run/
│   ├── .migration.lock                        # Exclusive flock() during subsystem migration
│   ├── resolv.conf                            # Host-refreshed DNS file bind-mounted at /etc/resolv.conf
│   ├── proc/                                  # 0755 synthetic /proc telemetry (bind-mounted at /run/caracal-host/proc:ro)
│   ├── session/                               # 0700 (ctrl, input, present, audio_out, audio_in)
│   ├── caps/                                  # 0700 (camera, usb, portal, gpu, elevate)
│   └── xdg/                                   # 0700 bind-mounted at /run/user/1000
└── secrets.enc                                # AndroidKeyStore AES-256-GCM encrypted secrets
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

`/etc/caracal/schema-version` stores a single decimal integer (currently `18`, evolved from the initial user migration schema `2`) representing structural rootfs migrations (such as user account creation, `/root` -> `/home/caracal` migration, XDG path updates, fontconfig/KDE palette sync, portal helpers, `caracal-xdg-portal` D-Bus service, `--password-store=basic` Chromium defaults, `kactivitymanagerd` startup in `caracal-kde-session`, APT hook installation, zero-`LD_PRELOAD` cleanup, `caracal-sudo` elevation, and side-by-side OS slots with externalized `files/home/caracal`).

---

## 2. Updating the Linux Subsystem When the Android APK Updates

### 2.1 Versioned Migration Trigger & Pipeline

On every cold launch of `MainActivity` (and before `CaracalHostService` starts the compositor), `SubsystemMigrator.ensureUpToDate(context)` checks whether a migration is needed. Migration runs automatically when **any** of the following hold on an initialized rootfs:

1. `BuildConfig.VERSION_CODE != runtimeManifest.apkVersionCode` (APK updated or downgraded).
2. `CURRENT_SCHEMA_VERSION > readInt("/etc/caracal/schema-version")` (new structural migration required).
3. `bundledRuntimeDigest != runtimeManifest.runtimeDigest` (rebuilt dev/CI APK with same `versionCode`).
4. `/etc/caracal/runtime-manifest.json` or `/usr/local/bin/caracal-compositor` is missing or corrupted (self-healing).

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
    classDef ok fill:#14532D,stroke:#4ADE80,stroke-width:1.5px,color:#F0FDF4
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

### 2.2 Surgical, Atomic Upgrade of Caracal-Managed Files

To guarantee zero collateral damage to user files or Debian packages:

- **Strict Ownership Boundary:** `SubsystemMigrator` ONLY writes paths declared in the APK's bundled `runtime-inventory.json`:
  - `/usr/local/bin/caracal-{compositor,audio-fwd,gpu-probe,apt,sudo,notify,open-url,open-file,save-file,print,secret,xdg-portal,kde-session,setup-chinese}`
  - `/usr/share/dbus-1/services/org.freedesktop.portal.Desktop.service`
  - `/usr/local/bin/sudo` and symlinks `/usr/local/bin/{apt,apt-get,dpkg,apt-cache}`
  - `/usr/local/lib/caracal/mesa/*` (if bundled/updated); stale `/usr/local/lib/libcaracal_shim.so` is pruned automatically on migration
  - `/usr/local/libexec/caracal-post-dpkg`
  - `/etc/apt/apt.conf.d/99caracal-rootless`, `/etc/apt/apt.conf.d/99caracal-post-hooks`, `/etc/apt/preferences.d/99caracal-pins`
  - `/etc/dpkg/dpkg.cfg.d/99caracal-rootless`, `/etc/chromium.d/99-caracal`
  - `/etc/fonts/conf.d/64-caracal-cjk.conf`, `/etc/xdg/kdeglobals`
  - `/etc/pulse/caracal.pa`, `/usr/sbin/policy-rc.d`, `/etc/profile.d/{caracal-env.sh,caracal-kde.sh,caracal-locale.sh}`
  - `/etc/caracal/{runtime-manifest.json,schema-version}`
- **Atomic File Swap (No In-Place Truncation):**
  1. Write new bytes to `<dest>.caracal-new.<pid>` inside the same parent directory (same filesystem/mount).
  2. Apply exact POSIX mode (`0755` for executables/`.so`, `0644` for configs) and `fsync(fd)`.
  3. Call `Os.rename(tmpPath, destPath)` so any concurrent reader sees either the complete old inode or the complete new inode — never a truncated binary (`ETXTBSY`/`SIGBUS`).
  4. For symlinks, create `<dest>.caracal-new.<pid>` via `Os.symlink(target, tmp)` and `Os.rename` over `<dest>`.
- **Manifest-Tracked Obsolete File Pruning:**
  - Compute `obsolete = oldManifest.managedFiles.paths - newManifest.managedFiles.paths`.
  - For each path in `obsolete`:
    - If `type == "file"`, hash the file on disk and delete it **only** if its SHA-256 matches `oldManifest` (or if it lives strictly under `/usr/local/lib/caracal/` or `/etc/caracal/`). If the user customized an obsolete config file, preserve it by renaming to `<path>.caracal-preserved` rather than deleting user edits.
    - If `type == "symlink"`, unlink only if `readlink` matches `oldManifest.target`.
- **Untouched Zones:** `SubsystemMigrator` never deletes or rewrites `/home/**`, `/var/lib/dpkg/**`, `/var/lib/apt/**`, or any upstream Debian-owned file under `/usr/bin` or `/usr/lib`.

### 2.3 Protocol & ABI Compatibility Checks, Safe Restart, and Rollback

Host native libraries (`libcaracal_host.so`, `libcaracal_tracebox.so`, `libcaracal_loader.so`, `libcaracal_gpu.so`) are replaced automatically by Android's `PackageManager` during an APK update, while guest binaries inside `files/rootfs/` persist across APK updates until migrated. Without explicit version gating, an upgraded host could attempt to speak a newer `caracal-proto` version to an older guest compositor or shim.

- **Compile-Time & Runtime Version Contract:**
  - `crates/caracal-proto/src/lib.rs` defines `PROTO_VERSION: u16 = 1` across all wire planes (`CRCW`, `CRNP`, `CRDB`, `CRCM`, `CRUS`/`CRBK`, `CRGS`, `CRLB`, `CRPT`, `CREV`).
  - `caracal-compositor --version-json` returns:
    ```json
    {"component":"caracal-compositor","protoVersion":1,"minProtoVersion":1,"maxProtoVersion":1,"abi":"arm64","buildCommit":"<git-sha>"}
    ```
  - `MsgHdr.version` checks on framed planes immediately detect any mismatch (`EPROTONOSUPPORT`), rejecting stale guest binaries cleanly so `SubsystemMigrator` can self-heal instead of crashing with malformed framing.
- **Safe Session Shutdown, Locking & Verification Sequence:**
  1. `SubsystemMigrator.migrateIfNeeded` synchronizes in-process and acquires an exclusive `FileChannel.lock()` on `files/run/.migration.lock`, then re-checks `schemaVersion`, `apkVersionCode`, runtime presence, and `runtimeDigest` (SHA-256 of sorted `guest-overlay/` and `guest-bins/<arch>/` assets).
  2. Before mutating any file, `MainSubsystemActions.runMigrationAsync` invokes `onBeforeMutate` to stop the compositor (`AppStoreManager.stopCompositor`) and `CaracalHostService`.
  3. Snapshot all existing managed paths into `files/runtime-backup/<prevVersionCode>/`.
  4. Apply staged updates and schema migrations, remove stale `/usr/local/lib/libcaracal_shim.so`, and write `etc/caracal/runtime-manifest.json` including `runtimeDigest` and `protoVersion`.
  5. Run `verifyPostMigration` (`caracal-compositor --version-json` via `TraceboxBackend.runCommand`, parsing JSON safely alongside merged stderr) to assert `component == "caracal-compositor"`, `protoVersion` compatibility with `CaracalProto.PROTO_VERSION`, and matching `abi` against `HostArchitecture.detect()`.
  6. Retain `files/runtime-backup/<prevVersionCode>/` until the first successful compositor `ctrl.sock` connection after upgrade, then prune it.
  7. **Failure Rollback:** If staging, schema migration, or post-migration verification fails, restore every backed-up file and manifest from `files/runtime-backup/<prevVersionCode>/` via atomic `rename()`, release `.migration.lock`, and present a non-destructive recovery prompt ("Runtime update rolled back — Retry / Open Diagnostics"). User data in `/home/caracal` is never endangered.

### 2.4 Major Debian Base Upgrades (e.g., Debian 13 `trixie` -> Debian 14 `forky`)

| Approach | How It Works | Trade-Offs | Caracal Policy |
| --- | --- | --- | --- |
| **Side-by-Side Rootfs Slot with `/home` Preservation** | Keep `/home` persistent outside the OS slot (`files/home/caracal` bind-mounted at `/home/caracal`). Export `apt-mark showmanual` package list. Download & extract new Debian 14 rootfs into `files/rootfs-slots/debian-14.staging`, apply Caracal Runtime Layer, verify boot, flip `files/rootfs` symlink to `debian-14`, and offer 1-tap reinstall of previously installed catalog/manual packages. | Requires temporary free disk space (~150 MB base + installed packages during transition); completely eliminates broken mid-upgrade `dpkg`/`glibc` half-states; instant rollback by flipping `files/rootfs` back to `debian-13` until the user deletes the old slot. | **Default Consumer Upgrade Path** (prompted in Settings when a new Debian base is supported, never forced automatically). |
| **In-Place `apt full-upgrade`** | User edits `/etc/apt/sources.list.d/debian.sources` from `trixie` to `forky` and runs `apt update && apt full-upgrade`. | Saves disk space and keeps custom `/etc` tweaks; higher risk of maintainer-script failures, `usrmerge`/library transitions, or interrupted upgrades on battery/Doze. | **Supported for Advanced Users** (with pre-upgrade warning and automatic `dpkg` recovery guard, not the default GUI button). |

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
    classDef ok fill:#14532D,stroke:#4ADE80,stroke-width:1.5px,color:#F0FDF4
    classDef accent fill:#78350F,stroke:#FBBF24,stroke-width:1.5px,color:#FFFBEB

    class Home,PkgList guest
    class SlotOld accent
    class SlotNew ok
    class Active rust

    style Persistent fill:#042F2E,stroke:#14B8A6,stroke-width:2px,color:#CCFBF1
```

---

## 3. APT Updates (`apt update` / `apt upgrade`) Without Updating the Android APK

Users must be able to receive Debian security patches and package updates (`apt update`, `apt upgrade`, `apt full-upgrade`, and App Store installs) continuously without waiting for a Caracal APK release.

### 3.1 Rootless `dpkg` & `apt` Configuration

Caracal configures APT and `dpkg` under `/etc/apt/apt.conf.d/` and `/etc/dpkg/dpkg.cfg.d/` so both GUI-triggered commands (`AppStoreManager`) and interactive terminal commands (`sudo apt upgrade`) succeed reliably inside unprivileged `caracal-tracebox`.

#### `/etc/apt/apt.conf.d/99caracal-rootless`

```apt
// Caracal rootless APT configuration under caracal-tracebox.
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

#### Wrapper Consistency (`/usr/local/bin/caracal-apt`)

Moving `DPkg::Lock::Timeout "120"` into `/etc/apt/apt.conf.d/99caracal-rootless` ensures that even direct invocations of `/usr/bin/apt-get` (such as `AppStoreManager.updatePackages`) inherit lock-wait behavior identically to `/usr/local/bin/apt`.

### 3.2 Dynamic DNS Refresh from Android `ConnectivityManager`

Static `/etc/resolv.conf` (`8.8.8.8` / `1.1.1.1`) fails on corporate split-DNS Wi-Fi, hotel/campus captive portals, enterprise VPNs, and IPv6-only/NAT64 cellular networks.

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

- **Permission:** Add `<uses-permission android:name="android.permission.ACCESS_NETWORK_STATE" />` to `android/app/src/main/AndroidManifest.xml` (normal, install-time permission).
- **Live Sync Mechanics:**
  - `HostDnsResolver` registers a `ConnectivityManager.NetworkCallback` while `CaracalHostService` is active (and refreshes synchronously right before any standalone `TraceboxBackend` / `AppStoreManager` command).
  - Reads `LinkProperties.dnsServers` (preserving order for both IPv4 and IPv6 addresses, stripping scope IDs if link-local is unusable) and `LinkProperties.domains` (emitting `search <domains>`).
  - If `dnsServers` is empty (e.g., offline or restricted network), falls back to `8.8.8.8`, `1.1.1.1`, and `2001:4860:4860::8888`.
  - Writes atomically (`resolv.conf.tmp` -> `rename`) to `files/run/resolv.conf`, which `caracal-tracebox` bind-mounts read-only (`:ro`) onto `/etc/resolv.conf` alongside live `:ro`-bound `/proc/{uptime,loadavg,stat}` files written inside `files/run/proc/` (with `/run/caracal-host/proc:ro` directory bind so atomic inode replacements by `ProcTelemetryUpdater` survive Landlock). Because bind mounts resolve path lookups dynamically on each `openat("/etc/resolv.conf")`, glibc's `res_init` picks up Wi-Fi <-> cellular <-> VPN transitions immediately without restarting Linux apps.
  - **User Override Escape Hatch:** If `/etc/caracal/resolv.conf.manual` exists inside the rootfs, `TraceboxBackend` skips the `/etc/resolv.conf` bind mount so advanced users can manage custom DNS manually.

#### Configurable Debian APT & Rootfs Mirrors

Users can switch Debian package and rootfs download mirrors directly in Settings (**Mirrors**, `MirrorSettingsActivity` backed by `DebianMirrorConfig`) without editing config files manually. Built-in presets cover **Official Debian**, **Tsinghua TUNA**, **USTC**, **Aliyun**, **BFSU**, **Tencent Cloud**, **NJU**, and **Custom** Deb822 URIs / rootfs proxy prefixes, with live latency probing.

### 3.3 Protecting Caracal's Runtime Layer from Debian Upgrades

1. **Filesystem Isolation Under `/usr/local/`:**
   - All Caracal binaries, scripts, shims, and Mesa overlays live strictly under `/usr/local/{bin,lib,libexec}` and `/etc/caracal/`. Debian Policy forbids `.deb` packages from installing files into `/usr/local/`, guaranteeing `apt upgrade` will never overwrite Caracal components.
2. **Non-Destructive Mesa / Vulkan ICD Selection (No `/usr/lib` Clobbering):**
   - Instead of installing Caracal's Mesa Zink/Venus build (`prebuilts/build-mesa.sh`) with `--prefix=/usr` (where `apt upgrade` of Debian's `libegl-mesa0`, `libglx-mesa0`, or `mesa-vulkan-drivers` would overwrite Caracal's `.so` files), package Caracal's Mesa into `/usr/local/lib/caracal/mesa/`.
   - When the `:gpu` backend is active, `TraceboxBackend` / `/etc/profile.d/caracal-env.sh` sets:
     - `VK_ICD_FILENAMES=/usr/local/lib/caracal/mesa/share/vulkan/icd.d/virtio_icd.json` (or `freedreno_icd.json` when Turnip KGSL is active),
     - `LIBGL_DRIVERS_PATH=/usr/local/lib/caracal/mesa/lib/dri`,
     - `__EGL_VENDOR_LIBRARY_DIRS=/usr/local/lib/caracal/mesa/share/glvnd/egl_vendor.d`,
     - `VN_DEBUG=vtest`, `VN_PERF=no_fence_feedback,no_event_feedback,no_query_feedback`, and `VTEST_SOCKET_NAME=/run/caracal-host/caps/venus.sock` (on Venus `vtest` paths),
     - `LD_LIBRARY_PATH` prepending `/usr/local/lib/caracal/mesa/lib` ahead of system paths.
   - Debian Mesa packages can upgrade freely without disrupting Caracal's `:gpu` RPC pipeline.
3. **APT Pinning & Conflict Guards (`/etc/apt/preferences.d/99caracal-pins`):**
   - Prevent broken host-init or hardware-daemon packages from hijacking the container:
     - `policy-rc.d` blocks service start attempts (`dbus`, `udev`, `cron`, `cups`).
     - Pin `systemd-sysv` and `initramfs-tools` to priority `-1` so accidental recommends never pull in kernel boot tooling or init replacements inside the userspace rootfs.
     - Keep `dbus-user-session` / `dbus-x11` usable via per-session `dbus-run-session` without requiring PID 1 `systemd`.
4. **`glibc` & `ld-linux` Compatibility with `caracal-loader` and Static `musl` Helpers:**
   - **`caracal-loader` (`libcaracal_loader.so`):** Compiled as `#![no_std]` static-PIE with zero `DT_NEEDED` dependencies. On every `execve`/`execveat`, `caracal-tracebox` parses `PT_INTERP` dynamically (`read_elf_interp`) from the target ELF and maps whatever `ld-linux-aarch64.so.1` / `ld-linux-x86-64.so.2` `libc6` currently provides. Point-release `libc6` upgrades work seamlessly.
   - **Standalone guest helpers:** `caracal-compositor`, `caracal-audio-fwd`, `caracal-xdg-portal`, and `caracal-sudo` are statically linked against `musl` with zero `DT_NEEDED` dependencies and zero coupling to Debian `glibc`, `libwayland-*`, `libpixman-*`, `libffi`, or `libstdc++`.
   - **Zero `LD_PRELOAD` injection:** Guest apps run without `LD_PRELOAD` (`caracal-tracebox` handles SysV IPC, `SCM_CREDENTIALS`, and virtual `/dev/video0` V4L2 directly). `libcaracal_shim.so` is retained only as an optional host-side `#![no_std]` library and stale copies under `/usr/local/lib/` are pruned on migration.
5. **Post-Upgrade Desktop Cache Hooks (`/etc/apt/apt.conf.d/99caracal-post-hooks`):**
   - Register a lightweight `DPkg::Post-Invoke { "/usr/local/libexec/caracal-post-dpkg || true"; };` hook that checks directory mtimes against stamps in `/var/lib/caracal/cache-stamps/` and runs only what changed:
     - `glib-compile-schemas /usr/share/glib-2.0/schemas` (prevents GTK3/GTK4 GSettings schema crashes after package updates),
     - `gdk-pixbuf-query-loaders --update-cache` (ensures SVG/PNG icons load after `librsvg`/`gdk-pixbuf` upgrades),
     - `update-mime-database /usr/share/mime` & `update-desktop-database /usr/share/applications`,
     - `fc-cache -s` (font cache refresh after font package updates).
   - Never fails the `apt` transaction (`|| true`) if an optional tool is not yet installed in the slim rootfs.

### 3.4 Optional Signed Caracal Guest APT Repository

To decouple guest-side updates (portal helper improvements, Mesa Zink/Venus bugfixes, `quirks.rs` compositor profiles, or `caracal-compositor` patches) from APK release cycles, Caracal supports an optional signed APT repository:

- **Deb822 Source (`/etc/apt/sources.list.d/caracal.sources`):**
  ```deb822
  Types: deb
  URIs: https://apt.caracal.dev/debian
  Suites: trixie
  Components: main
  Architectures: arm64 amd64
  Signed-By: /usr/share/keyrings/caracal-archive-keyring.gpg
  ```
- **Protocol Compatibility Gating:**
  - Every Caracal guest `.deb` declares `Depends: caracal-proto-abi (= <N>)` (or `X-Caracal-Proto-Version: <N>`).
  - On each APK update, `SubsystemMigrator` writes a virtual equivs/pin file `/etc/apt/preferences.d/98caracal-proto-pin` matching the host APK's `PROTO_VERSION`.
  - If the remote Caracal APT repo publishes a `PROTO_VERSION = 2` compositor before the user updates their Android APK (`PROTO_VERSION = 1`), APT holds back the incompatible package automatically instead of breaking the host-guest wire protocol.
  - Packages from `apt.caracal.dev` install under `/usr/local/` or dedicated `/opt/caracal/` paths (or supersede APK-bundled binaries via `runtime-manifest.json` version comparison where `max(apkVersion, aptVersion)` wins while respecting `protoVersion`).

### 3.5 Background / UI Update Flow & Android Lifecycle Safety

- **Checking for Updates:**
  - Settings (**Software Updates** card in `SettingsScreen`) displays the upgradable count (computed via `apt-get update` followed by `apt-get -s -o Debug::NoLocking=true upgrade`) with **Check for Updates** and **Install Updates** actions.
  - Optional periodic background index check via Android `WorkManager` (`PeriodicWorkRequest`, Wi-Fi/unmetered + battery-not-low constraints) that runs `apt-get update` only (never auto-mutating packages silently) and surfaces a badge in Settings when security/package updates are available.
- **Foreground Execution Against Doze & Phantom Process Killer:**
  - Running `apt upgrade` runs inside a dedicated foreground service notification (`CaracalHostService` or `CaracalMaintenanceService` using `FOREGROUND_SERVICE_TYPE_SPECIAL_USE`, holding a bounded `PARTIAL_WAKE_LOCK` and `WifiLock` for the transaction duration) so Android Doze / App Standby never freezes `dpkg` mid-unpack.
  - **Phantom Process Cap Mitigation:** `apt` / `dpkg` runs in a single isolated tracebox supervisor with `XZ_OPT="-T1"` / `ZSTD_NBTHREADS=1` and `policy-rc.d` exiting `101`, keeping concurrent child processes typically under 6–8 (well below Android's default 32-process Phantom Process Monitor cap even when the user has not disabled the limit in Developer Options).
  - **Interrupted Transaction Self-Heal:** Before running `apt upgrade` or `installViaApt`, Caracal inspects `/var/lib/dpkg/updates/` for pending journals; if non-empty, it automatically runs `DEBIAN_FRONTEND=noninteractive dpkg --configure -a` before proceeding.

---

## 4. Linux Subsystem User Design

### 4.1 Why Running Desktop Apps as `uid=0` (`root`) Is Problematic

Historically, launching every app and compositor with `-0` and `HOME=/root` created serious functional and security problems. While `-0` is necessary for `apt`/`dpkg`, running normal desktop sessions as virtual `uid=0` introduces the following issues (motivating Caracal's `caracal` `uid=1000` user session):

| Issue | Impact on Desktop Applications |
| --- | --- |
| **Root refusal & hard checks** | Chromium, Electron apps (VS Code, Obsidian), and VLC explicitly check `geteuid() == 0` and refuse to launch without unsafe flags (`--no-sandbox`) or binary patches. |
| **Intrusive UI warnings** | Some desktop applications render persistent root-session warning banners or alter default behavior when started as `uid=0`. |
| **Audio & session daemon quirks** | PulseAudio warns when started as UID 0 and alters socket ownership/mode expectations; D-Bus and XDG desktop portals assume a non-zero user (`XDG_RUNTIME_DIR=/run/user/1000`). |
| **Accidental system corruption** | Any buggy script, IDE extension, or user command can freely overwrite `/etc/*`, `/usr/local/bin/*`, or `/var/lib/dpkg/*` without permission errors. |
| **DocumentsProvider exposure** | Exposing `/root` in `CaracalDocumentsProvider` mixes hidden system/admin dotfiles with user documents in the Android Files app. |

### 4.2 Dedicated Standard User (`caracal`, `uid=1000`, `gid=1000`)

Caracal provisions a single standard non-privileged desktop user during first-run setup (and via schema migration on existing installs):

- **Username:** `caracal`
- **UID / GID:** `1000` / `1000`
- **Home Directory:** `/home/caracal`
- **Shell:** `/bin/bash`
- **Supplementary Groups:** `sudo` (27), `audio` (29), `video` (44), `plugdev` (46), `render` (992)

#### Exact User & Group Database Entries

- **`/etc/passwd` (appended if UID 1000 absent):**
  ```text
  caracal:x:1000:1000:Caracal User:/home/caracal:/bin/bash
  ```
- **`/etc/group` (ensured idempotently):**
  ```text
  caracal:x:1000:
  sudo:x:27:caracal
  audio:x:29:caracal
  video:x:44:caracal
  plugdev:x:46:caracal
  render:x:992:caracal
  ```
- **`/etc/shadow` (locked password; no plaintext password auth needed because Android owns device lock):**
  ```text
  caracal:!:19800:0:99999:7:::
  ```

#### Standard Desktop Session Environment Variables

| Variable | Value | Notes |
| --- | --- | --- |
| `USER` / `LOGNAME` | `caracal` | Standard POSIX login identity |
| `HOME` | `/home/caracal` | Replaces `/root` for all desktop & terminal apps |
| `SHELL` | `/bin/bash` | Default interactive shell |
| `XDG_RUNTIME_DIR` | `/run/user/1000` | Bind-mounted from `filesDir/run/xdg` (`0700`); `/run/xdg` kept as compat symlink to `/run/user/1000` |
| `XDG_CONFIG_HOME` | `/home/caracal/.config` | Per-user app configs |
| `XDG_DATA_HOME` | `/home/caracal/.local/share` | App data & local `.desktop` entries |
| `XDG_CACHE_HOME` | `/home/caracal/.cache` | Thumbnails, shader caches, Mesa caches |
| `XDG_STATE_HOME` | `/home/caracal/.local/state` | Logs and persistent UI state |
| `WAYLAND_DISPLAY` | `wayland-0` | Socket at `/run/user/1000/wayland-0` |
| `DBUS_SESSION_BUS_ADDRESS` | `unix:path=/run/user/1000/bus` | Shared session D-Bus started alongside `caracal-compositor` and `caracal-xdg-portal`, reused by `caracal-kde-session` and `/etc/profile.d/caracal-kde.sh` |
| `PULSE_SERVER` | `unix:/run/user/1000/pulse/native` | Matches updated `guest-overlay/etc/pulse/caracal.pa` |
| `CARACAL_CAPS_DIR` | `/run/caracal-host/caps` | Individual capability sockets bind-mounted per app (`gpu.sock` and `portal.sock` by default; `camera.sock`, `usb.sock`, and `elevate.sock` policy-controlled) |
| `CARACAL_HOST_DIR` | `/run/caracal-host/session` | **Mounted ONLY for `caracal-compositor`, omitted from regular app slots** |

### 4.3 Dual-Persona UID/GID Emulation in `caracal-tracebox`

On stock Android, all guest processes execute under the single real Android `untrusted_app` kernel UID (e.g., `10215`). `caracal-tracebox` generalizes its existing `-0` (`fake_root`) support into a full dual-persona virtual identity layer.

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

#### CLI & Per-Process Credential State

- **New `caracal-tracebox` flags:**
  - `--uid <u32>` (virtual `ruid`/`euid`/`suid`, default `1000` when identity emulation is active)
  - `--gid <u32>` (virtual `rgid`/`egid`/`sgid`, default `1000`)
  - `--groups <g1,g2,...>` (supplementary virtual GIDs)
  - `--landlock-profile <user|compositor|admin|none>`
  - `-0` remains an exact alias for `--uid 0 --gid 0 --groups 0` for backward compatibility.
- **Per-process state in `ProcState` (`crates/caracal-tracebox/src/sigsys.rs`):**
  ```rust
  pub struct VirtCred {
      pub ruid: u32,
      pub euid: u32,
      pub suid: u32,
      pub rgid: u32,
      pub egid: u32,
      pub sgid: u32,
      pub groups: Vec<u32>,
  }
  ```
  Inherited automatically across `PTRACE_EVENT_FORK`, `PTRACE_EVENT_VFORK`, and `PTRACE_EVENT_CLONE`.

#### Syscall Emulation Semantics (`seccomp.rs` & `main.rs`)

| Syscall Group | Behavior in `--uid 1000` (User Persona) | Behavior in `-0` / `--uid 0` (Admin Persona) |
| --- | --- | --- |
| `getuid`, `geteuid`, `getgid`, `getegid` | Return `vcred.ruid` / `euid` / `rgid` / `egid` (`1000`) | Return `0` |
| `getresuid`, `getresgid`, `getgroups` | Write `1000` / configured supplementary GIDs (`1000,27,29,44,46,992`) | Write `0` / `[0]` |
| `setuid`, `setgid`, `setresuid`, `setresgid`, `setreuid`, `setgroups` | Allow no-op setting to own virtual UID/GID (`1000`); return `-EPERM` if attempting to change to `0` or another UID | Emulate success (`0`) so `apt`/`dpkg` privilege transitions succeed |
| `capget` / `capset` | Return empty capability sets (`0`); `capset` returns `-EPERM` for non-empty sets | Return emulated success (`0`) |
| `fchown`, `fchownat`, `chown`, `lchown` | Return `-EPERM` if target UID/GID differs from `1000:1000` | Emulate success (`0`) |
| `newfstatat`, `statx`, `fstat` (exit rewrite) | Rewrite host `u0_aXXX` UID/GID in `struct stat`/`statx`: paths under `/home/caracal`, `/run/user/1000`, `/tmp`, `/dev/shm` report `1000:1000`; system paths (`/etc`, `/usr`, `/var`, `/bin`, `/lib`) report `0:0` | Report `0:0` for system paths and `1000:1000` for `/home/caracal` |
| Mutating path syscalls (`openat` write, `unlinkat`, `renameat*`, `mkdirat`, `fchmodat`, `truncate`) | Enforce virtual DAC: return `-EACCES` when targeting system paths (`/etc`, `/usr`, `/bin`, `/sbin`, `/lib*`, `/var/lib/dpkg`, `/var/lib/apt`, `/root`) | Allowed (subject to read-only late-bind `-EROFS` rules) |

> **Stat Ownership Virtualization Without Xattr Overhead:** Because Android `app_data_file` stores every file under the single real Android app UID, translating `st_uid`/`st_gid` on syscall exit by canonical guest path prefix (`/home/caracal/**`, `/run/user/1000/**`, `/tmp/**`, `/dev/shm/**` -> `1000:1000`; everything else -> `0:0`) avoids maintaining a fragile SQLite/xattr metadata database while satisfying strict ownership checks (`ssh` checking `~/.ssh`, `XDG_RUNTIME_DIR` ownership in Wayland/PulseAudio/D-Bus, and `/etc/sudoers` owned by `0:0`).

#### Elevating via `sudo` and `caracal-apt`

Because `PR_SET_NO_NEW_PRIVS` and Landlock restrictions applied to an unprivileged desktop slot are kernel-enforced and irreversible within that process tree, elevation uses two clean paths:

1. **Host-Initiated Administration (App Store, Settings Updates, `.deb` Installer):**
   - `AppStoreManager` and `DebInstallerActivity` spawn a dedicated `caracal-tracebox -0 --landlock-profile=admin` process directly from Kotlin. No in-guest privilege transition occurs.
2. **Interactive Terminal `sudo` (`/usr/local/bin/sudo`):**
   - When the user runs `sudo apt upgrade` inside `foot` or another terminal running under `--uid 1000 --landlock-profile=user`, `/usr/local/bin/sudo` connects to a dedicated elevation socket (`/run/caracal-host/caps/elevate.sock`, guarded by `0600` + `SO_PEERCRED`) and sends:
     - `argv`, sanitized environment (`CaracalElevationBroker` always strips `LD_PRELOAD` and dangerous loader variables while preserving safe session vars such as `CARACAL_*`, `WAYLAND_DISPLAY`, `XDG_RUNTIME_DIR`, `TERM`, and `PATH`), `cwd`, and
     - the caller's `stdin`/`stdout`/`stderr` file descriptors via `SCM_RIGHTS`.
   - The host `CaracalElevationBroker` checks user policy (Settings toggle: "Allow terminal `sudo`" — default enabled with optional confirmation prompt for non-APT commands) and spawns a fresh `caracal-tracebox -0 --landlock-profile=admin` attached to the passed PTY descriptors, returning the child exit code cleanly.
   - **Why this beats in-tracebox UID flipping:** Even if a malicious GUI app compromises its own process, it cannot bypass kernel Landlock to write `/etc` or `/usr` directly — it can only request elevation through the host-audited broker where policy and confirmation live outside the guest sandbox.

### 4.4 `CaracalDocumentsProvider` Scoping

`CaracalDocumentsProvider` exposes a single user-scoped SAF root (**Caracal Files**):

- **Single Exposed Root:** `ROOT_HOME` resolves through `RootfsSlotManager.resolveUserHomeDir(context.filesDir)` (pointing directly to persistent `filesDir/home/caracal` when externalized, or `filesDir/rootfs/home/caracal` otherwise). System roots (`/etc`, `/usr`, `/root`) are never published in Android Files.
- **Canonical Symlink Enforcement:** Every `resolveFile` / `createDocument` / `renameDocument` / `deleteDocument` call invokes `CaracalDocumentsProvider.verifyCanonicalBound(rootDir, candidate, docId)` so symlinks targeting outside `/home/caracal` (e.g., `/etc/shadow` or `filesDir/secrets.enc`) are rejected with `FileNotFoundException`.
- **Available Storage Reporting:** Root quota is queried via `StorageManager.getAllocatableBytes(...)` with a `StatFs.availableBytes` fallback.

### 4.5 Permissions, Sockets & Kernel Landlock Confinement on Android

- **Android `app_data_file` & `SO_PEERCRED` Invariant:**
  - All guest processes share the real Android app UID (`u0_aXXX`), so `getsockopt(SOL_SOCKET, SO_PEERCRED)` (`caracal_proto::check_peercred`) always validates the real kernel UID — virtual `uid=1000` vs `uid=0` emulation in `caracal-tracebox` never alters kernel credentials and never breaks `SO_PEERCRED` authentication on `0700`/`0600` sockets.
  - Because `SO_PEERCRED` cannot distinguish between a regular app slot and the compositor (both share `u0_aXXX`), **directory mount separation remains mandatory**:
    - `run/session/` (`ctrl.sock`, `input.sock`, `present.sock`, `audio_*.sock`) is bind-mounted **only** into `caracal-compositor` and `caracal-audio-fwd`.
    - `run/caps/` (`camera.sock`, `usb.sock`, `portal.sock`, `gpu.sock`, `elevate.sock`) sockets are bind-mounted individually per authorized app slot (`gpu.sock` and `portal.sock` by default; `camera.sock` and `usb.sock` opt-in).
- **Kernel Landlock Confinement (`crates/caracal-tracebox/src/landlock.rs`):**
  - `landlock.rs` probes `landlock_abi()` and enforces ABI-v1–v5 rulesets (gating v2 `REFER`, v3 `TRUNCATE`, v4 `LANDLOCK_ACCESS_NET_TCP_*` for `--no-net`, and v5 `LANDLOCK_ACCESS_FS_IOCTL_DEV` by kernel ABI) via `SYS_landlock_create_ruleset` (444), `SYS_landlock_add_rule` (445), and `SYS_landlock_restrict_self` (446) in the forked child right before `install_seccomp()` + `execve()`, with separate `:ro` and `:rw` bind rules:

| Landlock Profile | Read + Execute Allowed | Read + Write Allowed | Denied (Kernel-Enforced) |
| --- | --- | --- | --- |
| **`user` (Desktop Apps, `--uid 1000`)** | `<rootfs>/usr`, `<rootfs>/bin`, `<rootfs>/sbin`, `<rootfs>/lib*`, `<rootfs>/etc`, `<rootfs>/var`, `<rootfs>/opt`, `<nativeLibraryDir>`, `/proc`, `/sys`, `/dev`, `<filesDir>/run/proc` (`/run/caracal-host/proc:ro`), `:ro` binds (`resolv.conf`, fonts, `/proc/*` telemetry, RO shared folders) | `<rootfs>/home/caracal`, `<rootfs>/tmp`, `<rootfs>/var/tmp`, `<rootfs>/dev/shm`, `<filesDir>/run/xdg`, individual authorized `<filesDir>/run/caps/<sock>` sockets, explicitly attached RW SAF bind dirs | Writes to `<rootfs>/etc`, `<rootfs>/usr`, `<rootfs>/var/lib/dpkg`, `<rootfs>/root`, and `:ro` binds; outbound TCP under `--no-net`; all access to `<filesDir>/secrets.enc` and `<filesDir>/run/session` |
| **`compositor` (`caracal-compositor`, `--uid 1000`)** | Same read-only system paths + `<nativeLibraryDir>` + `<filesDir>/run/proc` (`/run/caracal-host/proc:ro`) | `<filesDir>/run/session`, `<filesDir>/run/xdg`, `<rootfs>/tmp`, `<rootfs>/dev/shm` | Writes to `<rootfs>/etc`, `<rootfs>/usr`, `<rootfs>/home/caracal`; all access to `<filesDir>/secrets.enc` |
| **`admin` (`apt`/`dpkg`/migrations, `-0`)** | `<nativeLibraryDir>`, `/proc`, `/sys`, `/dev` | `<rootfs>/**`, `<filesDir>/tmp/store-install` | `<filesDir>/secrets.enc`, `<filesDir>/run/session` |

- **Graceful Degradation:** On OEM kernels returning `landlock_abi == 0`, `caracal-tracebox` logs the downgrade in `--probe` / Diagnostics and relies on its ptrace/seccomp virtual DAC enforcement (`-EACCES` on protected prefixes) plus `run/session/` mount omission.

### 4.6 Migration Path for Existing `/root` Installations

Existing devices initialized before standard-user support store user files and app configs under `/root` (`files/rootfs/root`) and lack `/etc/caracal/schema-version`. When `SubsystemMigrator` advances `schema-version` from `0`/`1` to `2`:

1. **Create User & Skeleton:** Idempotently append `caracal` (`1000:1000`) to `/etc/passwd`, `/etc/group`, and `/etc/shadow`; create `/home/caracal/{.config,.local/share,.cache,.local/state,Desktop,Documents,Downloads}` with `0755` (`0700` for `.config`/`.cache`).
2. **Migrate User Data Safely (Copy-Verify-Move):**
   - Enumerate `/root` entries, skipping untouched Debian skeleton files (`.bashrc`, `.profile` if matching stock hashes) and temporary caches (`.cache` can be moved or regenerated).
   - For every non-skeleton file or directory in `/root`:
     - If the corresponding path does not exist in `/home/caracal`, move it cleanly via `rename()` into `/home/caracal/<name>`.
     - If a path already exists in `/home/caracal`, preserve both by moving the `/root` copy into `/home/caracal/Migrated-From-Root/<name>`.
3. **Rewrite Hardcoded `/root/` References in Common User Configs:**
   - Safely rewrite literal `/root/` path prefixes inside `/home/caracal/.config/gtk-3.0/bookmarks` and `/home/caracal/.config/user-dirs.dirs` (only those well-known plain-text config files; never blindly mutate arbitrary binary files).
4. **Update XDG & PulseAudio Compatibility:**
   - Create `/run/user/1000` inside rootfs and symlink `/run/xdg -> /run/user/1000` so any legacy scripts or cached configs referencing `/run/xdg` keep working.
   - Update `/etc/pulse/caracal.pa` atomically to bind `/run/user/1000/pulse/native`.
5. **Leave Marker & Stamp:**
   - Write `/root/README_MOVED.txt` explaining that user files were moved to `/home/caracal`.
   - Atomically write `2\n` to `/etc/caracal/schema-version`.
   - Because each step checks target existence before moving, if the app is killed mid-migration, re-running `SubsystemMigrator` on next launch completes idempotently without data loss.

---

## Implementation Status

### Implemented

- **`crates/caracal-tracebox`:** Generalized `VirtCred` (`-0`, `--uid`, `--gid`, `--groups`) with virtual DAC `-EACCES` checks, `-b host:guest:ro` / `--ro-bind` and `--no-net`, ABI-v1–v5 kernel Landlock profile enforcement (`--landlock-profile=none|user|compositor|admin`, incl. `IOCTL_DEV` and TCP deny), per-PID `cwd` caching (invalidated on `chdir`/`fchdir` and exit), zero-allocation `SYS_fstat` ownership classification, `mknodat`/`mknod` and `*xattr` translation, `clone3`/`close_range`/`openat2` -> `-ENOSYS`, `x86_64`/`aarch64` `SIGSYS` rewriting, `/dev/block*` + `/sys/dev/block*` + `/sys/firmware/acpi*` + `dm-*` Android SELinux short-circuiting, virtual `/dev/video0` V4L2 camera bridging via an unlinked FIFO and pump thread (only 6 `VIDIOC_*` seccomp traps, zero `read`/`close` traps), and in-tracer SysV IPC (`shm*`/`sem*`) + `SCM_CREDENTIALS` emulation (`sysv_ipc.rs`, eliminating `LD_PRELOAD` injection in guest apps).
- **`crates/caracal-compositor`:** Added `--version-json` emitting `protoVersion`, `minProtoVersion`, `maxProtoVersion`, and `abi`, plus Wayland desktop extensions (`xdg_popup`, server-side decorations, `wp_viewporter`, fractional scaling, cursor shapes, non-blocking primary selection, relative pointer/constraints, `xdg_activation_v1`, `zwp_linux_dmabuf_v1`), non-zero `Maximized`/`Fullscreen` toplevel configure guards, `present.sock` auto-reconnect on disconnected mapped surfaces, full `zwp_text_input_v3` preedit/delete-surrounding forwarding, Qt6 LibreOffice quirk alignment, the pure-Rust `caracal-xdg-portal` D-Bus 1.0 portal daemon (with activation-queue preservation), and the static `musl` `caracal-sudo` guest elevation helper (symlinked at `/usr/local/bin/sudo`).
- **`crates/caracal-proto` & `crates/caracal-host`:** Added the `CREV` elevation wire protocol (`MAGIC_ELEVATE`, `ElevateReqHdr`, `ElevateResp`, fuzzer mode 23 in the 25-mode fuzzer) and `elevate.sock` host listener (`0600` + `SO_PEERCRED` + `SCM_RIGHTS` `[0, 1, 2]` fd-passing, signal forwarding, and `SIGTERM`/`SIGKILL` disconnect cleanup).
- **`android/core-protocol` & `prebuilts/`:** Shared JCA + pure-Kotlin RFC 8032 `Ed25519SignatureVerifier`, `Ed25519Keyring.fromJson` (`kid:` key rotation and `revokedKeyIds`), and `ManifestFreshnessPolicy` anti-rollback/expiry checks in `:core-protocol`, bundled multi-key `catalog/keyring.json` and `prebuilts/rootfs-keyring.json`, Ed25519-signed `prebuilts/rootfs-manifest.{json,sig,pubkey.ed25519}` with `prebuilts/verify-rootfs-manifest.sh` (gated in `test-local.sh`, CI, and release workflows), bundled under `assets/rootfs/`, plus optional `MESA_SIGN_KEY` signing in `prebuilts/build-mesa.sh`.
- **`android/backend-tracebox`:** Added `RootfsManifest` (pure-Kotlin fail-closed `Ed25519Keyring` + `ManifestFreshnessPolicy` verifier and bounded HTTPS-only redirects), `RootfsStoragePreflight` (512 MiB free-space guard before rootfs downloads and OS slot activation), `ResumableChunkedDownloader` (HTTP `Range` `206`/`200`/`416`, leading-chunk SHA-256 rewind, per-chunk + full SHA-256 checks, bounded streaming, atomic rename), `RootfsSlotManager` (side-by-side `files/rootfs-slots/<slotId>`, atomic `files/rootfs` symlink swap, `rootfs-state.json`, externalized `files/home/caracal`, idempotent O(1) legacy migration, rollback, and inactive slot deletion), `SubsystemMigrator` (schema v18, exclusive `.migration.lock`, `runtimeDigest`, compositor ABI/proto verification via `--version-json`, `runtime-backup/` rollback, atomic overlay provisioning, stale `libcaracal_shim.so` cleanup), `HostDnsResolver` (`ConnectivityManager.getLinkProperties()` sync with `/etc/caracal/resolv.conf.manual` opt-out), and `DebianMirrorConfig` (preset & custom APT/rootfs mirrors with latency probing).
- **`android/app`:** R8-shrunk single-build `dev.caracal.app` (`targetSdk 37`, Kotlin `2.4.21`, LiteRT `2.5.0` `CompiledModel` upscaler; per-ABI `arm64-v8a`/`x86_64` and `universal` splits) launching desktop apps inside isolated `:slot_0..15` processes (with fallback & clean teardown) as `uid 1000` (`HOME=/home/caracal`, `XDG_RUNTIME_DIR=/run/user/1000`, shared session D-Bus `/run/user/1000/bus` with `EXTERNAL`+`ANONYMOUS` auth via `session-local.conf` + `caracal-xdg-portal` with synced `caracal-theme`, `--landlock-profile user`, per-app single-socket capability binds incl. `elevate.sock` when enabled, `:ro` binds for `resolv.conf`/fonts/`files/run/proc`/RO shared folders, externalized `files/home/caracal` bind-mount including DnD/`OpenWithLinuxActivity`, zero `LD_PRELOAD`), while keeping APT/dpkg on `-0 --landlock-profile admin`; adds `CaracalElevationBroker` + `ElevationPromptActivity` (policy toggles, configuration-change guard, & non-APT confirmation dialog); adds `RemoteCatalogUpdater`, `AppUpdateChecker` (`FileProvider`), `StoragePreflight` free-space checks, `SubsystemRepairHelper` (repair & battery optimization guidance), `ProcessExitDiagnostics`, `EnterprisePolicyManager` (`app_restrictions.xml`), and locale-derived `CARACAL_XKB_LAYOUT`; enforces Ed25519 verification on `MesaPackDownloader` using `ResumableChunkedDownloader`; adds Settings OS slot status/rollback/delete controls; forwards CJK preedit and delete-surrounding IME events in `CaracalSurfaceView`; wires `Camera2`, `PrintManager`, `UsbBridgeHelper`, `PortalFileChooserActivity`, owner-only `0600` temp/clip files, and `ProcTelemetryUpdater` (`scheduleWithFixedDelay` + explicit `Os.chmod 0644`); scopes `CaracalDocumentsProvider` to resolved user home with `StorageManager.getAllocatableBytes`; and supports system/light/dark themes, `<plurals>`-aware 5-locale localization (`en`, `zh`, `zh-CN`, `zh-HK`, `zh-TW`), **Software Updates**, **Mirrors** (`MirrorSettingsActivity`), Permissions & Capabilities, Shared Android Folders, Runtime Backend selection, and `MigratingScreen`.
- **`guest-overlay/` & `prebuilts/`:** Includes `DPkg::Lock::Timeout "120"`, `99caracal-post-hooks`, `/usr/local/libexec/caracal-post-dpkg`, `99caracal-pins`, `99-caracal` Chromium config (with `--password-store=basic`), `etc/dbus-1/session-local.conf`, `org.freedesktop.portal.Desktop.service`, CJK/symbol/emoji fontconfig fallbacks (`64-caracal-cjk.conf`), full BreezeDark `kdeglobals`, `caracal-open-file`/`caracal-save-file`, `caracal-kde-session` (starting `kactivitymanagerd` offscreen before `plasmashell`) + `caracal-kde.sh` shared D-Bus reuse, `caracal-setup-chinese` + `caracal-locale.sh`, `/run/user/1000/pulse/native` in `caracal.pa`, and `/usr/local/` install prefixes in `build-rootfs.sh` and `build-mesa.sh`.

### Planned Enhancements

- **Optional Caracal Guest APT repository:** Protocol-gated `apt.caracal.dev` packages pinned via `/etc/apt/preferences.d/98caracal-proto-pin`.
- **Periodic background APT index check:** Optional `WorkManager` job running `apt-get update` on unmetered Wi-Fi.
