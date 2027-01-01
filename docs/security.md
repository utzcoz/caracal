# Caracal Security Architecture & Threat Model

This document covers Caracal's threat model, isolation boundaries, cryptography, privacy controls, and verification across the pure-Rust workspace (`crates/`) and Kotlin host modules (`src/main/kotlin`).

## 1. Threat Model & Trust Boundaries

By default (Tier 0), Caracal runs unmodified Debian 13 (`trixie/slim`) apps inside an unprivileged Android `untrusted_app` sandbox.

| Boundary | Enforcement | Residual risk |
| --- | --- | --- |
| **Android apps <-> Caracal** | Android UID isolation, `allowBackup="false"`, `exported="false"` internals, `BuildConfig.DEBUG` gate on `autostart_*` intents, `MANAGE_DOCUMENTS` on `CaracalDocumentsProvider`, non-exported `FileProvider`, `SO_PEERCRED` on all `AF_UNIX` sockets. | Other apps cannot connect to sockets, bind internal services, or trigger debug intents in release builds. |
| **Tier 0 guest <-> Android host** | `untrusted_app` SELinux, platform seccomp, zero real Linux caps (`VirtCred` emulates `uid=1000` for apps, `uid=0` for APT/dpkg), Landlock profiles, `session/` vs `caps/` socket split, bounded IPC parsers. | Shared host kernel and UID: a hostile guest binary can attempt kernel exploits or reach sockets mounted into its sandbox. |
| **Tier 2 AVF guest <-> Android host** | Hardware virtualization (`AvfBackend`, `backend-avf`) over `vsock` on AVF-capable Android 15+ devices. | Hypervisor boundary between guest kernel and host; use for untrusted workloads, Docker, or KVM. |
| **Supply chain <-> Device** | SHA-256-pinned rootfs tarballs, reproducible prebuilts, Ed25519-signed catalog (`Ed25519Keyring` + `ManifestFreshnessPolicy`), `network_security_config.xml` (`cleartextTrafficPermitted="false"`), HTTPS-only `.deb` fetches (512 MiB cap, optional `debSha256`) with consent dialog, R8 shrinking. | Installing arbitrary local or unpinned external `.deb` files trusts those packages. |

- **Tier 0 (`TraceboxBackend`, default):** No root, unlocked bootloader, or custom ROM required. Isolates apps from other Android apps and accidental host writes, and limits blast radius via `:slot_0..15` and socket partitioning. **Not a VM substitute** against kernel exploits.
- **Tier 2 (`AvfBackend`, optional):** Delegates execution to an AVF VM over `vsock` when hypervisor isolation is needed.

## 2. Socket Partitioning, Permissions & `SO_PEERCRED`

All IPC uses `AF_UNIX` `SOCK_STREAM` sockets under `context.filesDir/run/` (bind-mounted at `/run/caracal-host`).

### Directory Layout

- **`run/session/`** (session processes only):
  - `ctrl.sock` (`CRCW`) — window lifecycle, display metrics, clipboard, IME, exec requests
  - `input.sock` (`CRNP`) — keyboard, pointer, touch, pinch events
  - `present.sock` (`CRDB`) — 3-slot swapchain and `MEMFD` (`CRTR`) presentation
  - `audio_out.sock` / `audio_in.sock` — raw `s16le` 48 kHz stereo PCM
- **`run/caps/`** (mounted per app; `gpu.sock` and `portal.sock` by default; `camera.sock`, `usb.sock`, `elevate.sock` policy-controlled):
  - `camera.sock` (`CRCM`) — virtual camera frame stream
  - `usb.sock` (`CRUS` / `CRBK`) — USB device and block RPC
  - `portal.sock` (`CRPT`) — notifications, secrets, URLs, PDF print, screencast, and SAF file chooser (`OPEN_FILE`/`SAVE_FILE` with path-traversal checks) via `caracal-xdg-portal`
  - `gpu.sock` (`CRGS`/`CR3D`) — isolated `:gpu` Vulkan/`AHardwareBuffer` RPC
  - `venus.sock` (`vtest`) — isolated `:gpu` `virglrenderer 1.1.1` server (`0600`, re-`chmod`'d on watchdog restart; `/dev/kgsl-3d0` bound only on verified Adreno 6xx/7xx unless blocked by `policy_disable_turnip`)
  - `elevate.sock` (`CREV`) — host-audited PTY `sudo` broker (`caracal-sudo`, `[0, 1, 2]` fd-passing, APT allowlist, non-APT `ElevationPromptActivity`, sanitized env, `--landlock-profile admin`)
- **`run/proc/`** — synthetic `/proc` telemetry bound read-only at `/run/caracal-host/proc:ro` so atomic inode updates do not trigger Landlock `EACCES`.
- **`CARACAL_LATE_BINDS_SOCK` (`CRLB`)** — runner-scoped dynamic bind-mount channel.

Separating `session/` from `caps/` mitigates shared-UID `SO_PEERCRED` limits by keeping control, input, and presentation sockets out of regular app sandboxes.

### POSIX Modes & Peer Checks

- **Directories:** `session/`, `caps/`, and `xdg/` are `0700` (owner-only).
- **Sockets & temp files:** All listening `AF_UNIX` sockets (including late-bind and X11 IME) and clipboard/DnD/staging temp files are `0600`. Synthetic `/proc` snapshots inside the `0700` app directory use `Os.chmod` `0644`.
- **`SO_PEERCRED`:** Every `accept()` calls `caracal_proto::check_peercred(fd, expected_uid)` (and `late_binds::check_peercred`). Mismatched UIDs or invalid `ucred` lengths fail with `-EACCES` before reading payload bytes.

## 3. Execution Confinement (`caracal-tracebox` & `caracal-loader`)

Tier 0 splits execution between `nativeLibraryDir` (`libcaracal_tracebox.so`, `libcaracal_loader.so`, `libcaracal_host.so`, `libcaracal_gpu.so`) and the writable Debian 13 rootfs under `app_data_file`.

- **Minimal seccomp-BPF (`crates/caracal-tracebox/src/seccomp.rs`):** Enables `PR_SET_NO_NEW_PRIVS` and returns `SECCOMP_RET_TRACE` only for `execve`/`execveat` (`MAX_EXEC_ARGS=4096`, `MAX_EXEC_SCRATCH=256 KiB`), path syscalls, `AF_UNIX` `bind`/`connect`, `VirtCred` calls, 6 `/dev/video0` `VIDIOC_*` ioctls, and file-backed `--anon-exec` `mmap`. Returns `-ENOSYS` for `clone3`, `close_range`, and `openat2`; everything else runs with `SECCOMP_RET_ALLOW`.
- **Virtual credentials & zero `LD_PRELOAD`:** Apps run as `uid=1000` (`--groups 1000,27,29,44,46`, `caracal`) with no `LD_PRELOAD`. SysV IPC (`shm*`/`sem*`, incl. `sem_otime`/`sem_ctime`) and `SCM_CREDENTIALS` run in-tracer. Writes to `/etc`, `/usr`, `/bin`, `/sbin`, `/lib*`, `/var/lib/{dpkg,apt}`, and `/root` return virtual `-EACCES`. APT/dpkg and approved `elevate.sock` calls run as `-0 --landlock-profile admin`.
- **Landlock (`crates/caracal-tracebox/src/landlock.rs`):** Probes `SYS_landlock_create_ruleset` (444) and enforces ABI v1–v5 rules (v2 `REFER`, v3 `TRUNCATE`, v4 TCP deny for `--no-net`, v5 `IOCTL_DEV`) via `--landlock-profile=none|user|compositor|admin` before seccomp. Separates `:ro` and `:rw` bind rules and falls back when `landlock_abi() <= 0`.
- **W^X `--anon-exec`:** Rewrites executable file-backed `mmap` calls to `PROT_READ | PROT_WRITE`, populates bytes from the guest fd, and rewinds PC to invoke `mprotect(addr, len, orig_prot)` with deferred signals. Memory is never mapped writable and executable together.
- **`SIGSYS` rewriting (`crates/caracal-tracebox/src/sigsys.rs`):** Catches Android Zygote `SECCOMP_RET_TRAP` signals (`dup2`, `pipe`, `open`, `creat` on `x86_64`; `faccessat2`/`fchmodat2` on `aarch64`) and rewrites them to modern equivalents or `-ENOSYS`.
- **SELinux pseudo-fs blocks:** Short-circuits `open*`, `stat*`, and `readlink`/`readlinkat` for denied device/sysfs/proc paths:
  - Block, net, ACPI, cgroups: `/dev/block*`, `/sys/block/{dm,zram}-*`, `/sys/devices/virtual/block/dm-*`, `/sys/dev/block*`, `/sys/class/net*`, `/sys/devices/virtual/net*`, `/sys/firmware/acpi*`, `/sys/fs/cgroup`, `/proc/net`, `/proc/cgroups`.
  - Proc sysctls: `/proc/sys/net*`, `/proc/sys/fs/{pipe-max-size,binfmt_misc*}`, `/proc/sys/vm/mmap_min_addr`, `/proc/sys/kernel/{osrelease,arch}`.
  - Stock Android also blocks `AF_NETLINK`, so `os.networkInterfaces()` returns `EPROTONOSUPPORT` in Node.js.
- **Static & late bind mounts (`late_binds.rs`):** `CRLB` validates magic, version (`1`), op, absolute path (no NUL, `<= 4096 B`), and `SO_PEERCRED`. Read-only mounts (`:ro` or `BIND_FLAG_READONLY`) reject mutating calls with `-EROFS`.
- **Direct-exec blocking:** Guest `execve`/`execveat` redirects into `#![no_std]` `libcaracal_loader.so` (zero `DT_NEEDED`). Attempts to bypass `caracal-tracebox` are blocked by `untrusted_app` SELinux.
- **Tracee memory access (`mem_io.rs`):** Uses `process_vm_readv`/`process_vm_writev` first and falls back to `PTRACE_PEEKDATA`/`PTRACE_POKEDATA` on `EPERM`/`ENOSYS`.

## 4. Process & Crash Isolation

- **Isolated `:gpu` process (`CaracalGpuService`):** Runs Vulkan drivers, `AHardwareBuffer`, and `virglrenderer` Venus `vtest` in a non-exported `:gpu` process (`IBinder.DeathRecipient`). Driver crashes trigger `binderDied` without crashing `MainActivity`, and the Venus watchdog caps restarts at 5 per 60 seconds before falling back to `softpipe`/`pixman`.
- **App slots (`:slot_0..15`):** 16 non-exported services (`CaracalSlot0Service`..`CaracalSlot15Service`). `SlotManager` launches subtrees via Binder RPC (`TRANSACT_LAUNCH_PROCESS`, `IS_RUNNING`, `STOP_PROCESS`) with `DeathRecipient` cleanup, fallback execution, and crash counters.
- **Phantom Process Monitor (`PhantomProcessDetector.kt`):** Reads `settings_enable_monitor_phantom_procs` (refreshing on `ON_RESUME`) and guides users to Developer Options only when active (`"true"`, `"1"`, or `null`).

## 5. Cryptography & Integrity

- **Signed manifests (`:core-protocol`, `catalog/`, `prebuilts/`):**
  - `catalog/catalog.json`, `prebuilts/rootfs-manifest.json`, optional `mesa-manifest.json.sig`, and APK update manifests use raw 64-byte Ed25519 signatures verified against bundled keyrings (`catalog/keyring.json`, `prebuilts/rootfs-keyring.json`).
  - `Ed25519SignatureVerifier` uses JCA `Ed25519` with a pure-Kotlin RFC 8032 fallback. `Ed25519Keyring.fromJson` supports `kid:<id>:<sig>`, dual-key rollover, and `revokedKeyIds`. `ManifestFreshnessPolicy` enforces monotonic version and `expiresAt` anti-rollback.
  - `RemoteCatalogUpdater` caches verified catalogs atomically (`0600`) and purges failures. `RootfsManifest` and `MesaPackDownloader` enforce HTTPS-only redirects (max 5 hops). `AppUpdateChecker` installs verified ABI APKs via a non-exported `FileProvider`.
  - `ResumableChunkedDownloader` verifies optional per-chunk and full-file SHA-256 digests before atomic rename. `RootfsSlotManager` isolates OS images in `files/rootfs-slots/<slotId>` with externalized `files/home/caracal` and atomic symlink swaps.
- **`SecretStore` (`SecretStore.kt`):** Encrypts `PORTAL_OP_SECRET_*` values with an `AndroidKeyStore` AES-256-GCM key (`caracal_secret_key`, 128-bit tag) and writes `(key, iv, ciphertext+tag)` atomically to `filesDir/secrets.enc`. No plaintext secrets touch disk.
- **Bridge APK signing (`android/bridge-template/`):** `ApkSchemeV2Signer` implements APK Signature Scheme v2 (`0x7109871a`, `0x0201` ECDSA-SHA256 P-256). `BridgeCallerVerifier` compares SHA-256 cert digests in constant time (`MessageDigest.isEqual`).

## 6. Privacy, MDM & Packaging Controls

- **Camera & mic teardown:** `CameraSessionGuard` calls `on_camera_close` before decrementing `ACTIVE_CAMERA_CLIENTS` on EOF or error, clearing the Android camera indicator. PulseAudio uses `module-suspend-on-idle` to release `audio_in.sock`. `CAMERA`, `RECORD_AUDIO`, `POST_NOTIFICATIONS`, and `MediaProjection` are requested just-in-time; camera and USB sockets default to opt-in (`CapabilityPreferences`).
- **URL validation (`parseAllowedWebUri`):** `PORTAL_OP_OPEN_URL` accepts only `http://` and `https://` URIs.
- **Enterprise MDM (`EnterprisePolicyManager`, `res/xml/app_restrictions.xml`):** Supports disabling `elevate.sock`, `camera.sock`, `usb.sock`, external/local `.deb` installs, and Turnip KGSL (`policy_disable_turnip`); requiring pinned `debSha256` (`policy_require_pinned_deb_sha256`); and forcing HTTPS-only catalog/update URLs and APT mirrors. Non-HTTPS overrides are ignored.
- **Hardened `DebInstallerActivity`:** Runs `dpkg -i` (with `apt-get -y -f install` recovery) under `--landlock-profile admin`, checks rootfs and `StoragePreflight`, uses `0700`/`0600` staging with a 512 MiB cap, and deletes staged files in `finally`.
- **Transport & release packaging:** `network_security_config.xml` sets `cleartextTrafficPermitted="false"`. `DebianMirrorConfig` upgrades built-in mirrors to `https://`. Release builds enable R8 and resource shrinking with per-ABI and `universal` splits, archive R8 `mapping.txt` and unstripped `.so` symbols as a private 90-day artifact, and enforce permissive licenses, `NOTICE` coverage, and 16 KB `PT_LOAD` alignment via `scripts/check-licenses.sh`.
- **Manifest permissions:** `AndroidManifest.xml` declares baseline runtime permissions plus optional `camera`/`microphone` features (`required="false"`), keeps `CaracalHostService` as `specialUse` and internal activities `exported="false"`, and defaults storage to SAF `/home/caracal`. Optional user-granted `REQUEST_INSTALL_PACKAGES` and `MANAGE_EXTERNAL_STORAGE` remain declared for direct F-Droid/GitHub distribution.

## 7. Fuzzing, Testing & Turnip Opt-In

- **Wire planes & fuzzer:** All 10 planes (`CRCW`, `CRNP`, `CRDB`/`CRTR`, raw audio, `CRCM`, `CRUS`/`CRBK`, `CRGS`/`CR3D`, `CRLB`, `CRPT`, `CREV`) are validated by a 25-mode fuzzer checking headers, overflow math, payload caps, and `SCM_RIGHTS` counts.
- **Regression & CI gates:** Cross-UID `SO_PEERCRED` tests verify `-EACCES` rejection. CI runs Spotless, zero-baseline Detekt, `check-licenses.sh --rust --elf --android-elf`, `:app:checkReleaseLicenses`, all unit test suites, `lintDebug`, and `lintVitalRelease`.
- **Turnip KGSL kill-switch:** In **Auto** mode, `turnip.rs` checks Qualcomm `0x5143`, Adreno 6xx/7xx, and `O_RDWR` `/dev/kgsl-3d0` without weakening SELinux. Non-Adreno or denied devices fall back to Venus `vtest` (or `softpipe`/`pixman`). Users can force **Venus**, and MDM can enforce `policy_disable_turnip`.

## 8. Reporting Vulnerabilities

Report security issues privately to the Caracal maintainers with repro steps, commit/version, Android API level/SoC, and affected component (Tier 0, `:gpu`, host bridges, or optional backends).
