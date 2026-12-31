# Caracal Security Architecture & Threat Model

This document describes Caracal's threat model, trust boundaries, isolation mechanisms, cryptography, privacy controls, and hardening verification across the pure-Rust native workspace (`crates/caracal-{proto,loader,tracebox,shim,host,gpu,compositor,avf-agent}`) and Kotlin (`src/main/kotlin`) Android host modules.

## 1. Threat Model & Trust Boundaries

Caracal executes unmodified Debian 13 (`trixie/slim`) Linux desktop applications inside an unprivileged Android `untrusted_app` sandbox by default (Tier 0).

| Boundary | Enforcement | Residual risk |
| --- | --- | --- |
| **Android apps <-> Caracal** | Android UID isolation, `allowBackup="false"`, `exported="false"` internal services/activities, `MANAGE_DOCUMENTS` permission on `CaracalDocumentsProvider`, `SO_PEERCRED` UID checks on all `AF_UNIX` sockets. | Other Android apps cannot connect to Caracal sockets or bind internal services. |
| **Tier 0 guest <-> Android host** | `untrusted_app` SELinux domain, platform seccomp, zero real Linux capabilities (`VirtCred` emulates `uid=1000` for apps and `uid=0` for APT/dpkg inside `caracal-tracebox`), kernel Landlock profiles, socket directory partitioning (`session/` vs `caps/`), framed length-checked IPC parsers. | Shared host kernel and shared Android UID: a rogue guest process can attempt kernel exploits or reach sockets mounted into its own sandbox. |
| **Tier 2 AVF guest <-> Android host** | Hardware virtualization (`AvfBackend`, `backend-avf`) over `vsock` on AVF-capable Android 15+ devices. | Provides hypervisor isolation between the guest kernel/userspace and the Android host for untrusted workloads, Docker, or KVM. |
| **Supply chain <-> Device** | SHA-256-pinned rootfs tarballs, reproducible prebuilts (`prebuilts/`), Ed25519-signed `catalog/catalog.json` verified against pinned `catalog/pubkey.ed25519`, explicit confirmation dialog for local `.deb` installs. | Users who bypass signature verification and install arbitrary local `.deb` archives assume trust in those packages. |

### Tier 0 vs Tier 2 Isolation Summary

- **Tier 0 (`TraceboxBackend`, default):** Runs Debian 13 processes on the host Linux kernel with no root, bootloader unlock, or custom ROM. Protects against cross-app access and accidental host filesystem modification, and limits blast radius via process slots and capability socket separation. **Not a replacement for a VM** against malicious binaries targeting kernel vulnerabilities.
- **Tier 2 (`AvfBackend`, optional):** Delegates guest execution to an Android Virtualization Framework (AVF) VM over `vsock`. Recommended when hard hypervisor isolation is required.

## 2. Socket Partitioning, POSIX Permissions & `SO_PEERCRED`

All host-guest IPC uses `AF_UNIX` `SOCK_STREAM` sockets under `context.filesDir/run/` (bind-mounted at `/run/caracal-host`).

### Directory Separation

- **`run/session/`** (session-only control and presentation planes):
  - `ctrl.sock` (`CRCW`) — window lifecycle, display metrics, clipboard, IME, exec requests
  - `input.sock` (`CRNP`) — keyboard, pointer, touch, pinch input events
  - `present.sock` (`CRDB`) — 3-slot swapchain and `MEMFD` (`CRTR`) frame presentation
  - `audio_out.sock` / `audio_in.sock` — raw `s16le` 48 kHz stereo PCM audio streams
- **`run/caps/`** (per-capability bridge planes, bind-mounted individually per authorized app sandbox — `gpu.sock` and `portal.sock` by default; `camera.sock`, `usb.sock`, and `elevate.sock` policy-controlled):
  - `camera.sock` (`CRCM`) — virtual camera frame stream
  - `usb.sock` (`CRUS` / `CRBK`) — host USB device and block RPC
  - `portal.sock` (`CRPT`) — notifications, secrets, URL open, PDF print, screencast, and SAF file chooser (`PORTAL_OP_OPEN_FILE`/`SAVE_FILE` with path-traversal rejection and safe staging into `/home/caracal`), bridged from D-Bus by `caracal-xdg-portal` (`org.freedesktop.portal.Desktop`)
  - `gpu.sock` (`CRGS`) — isolated `:gpu` Vulkan/`AHardwareBuffer` RPC
  - `elevate.sock` (`CREV`) — host-audited interactive PTY `sudo` elevation broker (`caracal-sudo`, `SCM_RIGHTS` `[0, 1, 2]` fd-passing, APT allowlist, non-APT confirmation via `ElevationPromptActivity`, sanitized admin env, `--landlock-profile admin`)
- **`run/proc/`** (world-readable synthetic `/proc` telemetry files, bind-mounted read-only at `/run/caracal-host/proc:ro`) — allows `ProcTelemetryUpdater` to atomically replace inode snapshots without triggering Landlock `EACCES` while keeping `run/session/` and `run/caps/` isolated.
- **Late-bind control socket (`CARACAL_LATE_BINDS_SOCK`, `CRLB`)** — runner-scoped dynamic bind-mount attach/detach channel.

Separating `session/` from `caps/` mitigates shared-UID `SO_PEERCRED` limitations by preventing unprivileged app sandboxes from being given session control, input injection, or presentation sockets.

### POSIX Modes & Peer Authentication

- **Directory permissions:** Every broker and GPU socket directory (`session/`, `caps/`, `xdg/`) is created and `chmod`'d to `0700` (owner-only rwx).
- **Socket & temp file permissions:** Every listening `AF_UNIX` socket (`ctrl.sock`, `input.sock`, `present.sock`, `camera.sock`, `usb.sock`, `portal.sock`, `gpu.sock`, `elevate.sock`, late-bind socket, and X11 IME socket) is `chmod`'d to `0600` (owner-only rw). Clipboard, DnD, and staging temp files (`DesktopBridgeSync`, `DragOutClipBuilder`, `DropStagingHelper`, `AppStoreManager`) enforce owner-only `0600`, while synthetic `/proc` telemetry files inside the `0700` app directory use explicit `Os.chmod` `0644`.
- **`SO_PEERCRED` enforcement:** On every `accept()`, the server calls `caracal_proto::check_peercred(fd, expected_uid)` (and `late_binds::check_peercred`) using `getsockopt(SOL_SOCKET, SO_PEERCRED)`. Any connection whose kernel-reported `ucred.uid` differs from the host process UID (or whose `ucred` length is invalid) is rejected with `-EACCES` and closed immediately before reading any payload.

## 3. Execution Confinement (`caracal-tracebox` & `caracal-loader`)

Tier 0 splits execution between executable native libraries in `nativeLibraryDir` (`libcaracal_tracebox.so`, `libcaracal_loader.so`, `libcaracal_host.so`, `libcaracal_gpu.so`) and the writable Debian 13 rootfs under `app_data_file`.

- **Minimal seccomp-BPF filter (`crates/caracal-tracebox/src/seccomp.rs`):** Installs `PR_SET_NO_NEW_PRIVS` and a `SECCOMP_MODE_FILTER` program returning `SECCOMP_RET_TRACE` only for `execve`/`execveat`, path-bearing syscalls (`openat`, `openat2`, `newfstatat`, `faccessat`/`faccessat2`, `readlinkat`, `mkdirat`, `mknodat`, `unlinkat`, `symlinkat`, `linkat`, `renameat`/`renameat2`, `fchmodat`/`fchmodat2`, `fchownat`, `utimensat`, `statx`, `statfs`, `chdir`, `fchdir`, `getcwd`, `truncate`, `*getxattr`/`*setxattr`/`*listxattr`/`*removexattr`, plus legacy `x86_64` non-`*at` variants such as `mknod`), `AF_UNIX` `bind`/`connect`, virtual credential identity/capability syscalls (`VirtCred`), the 6 virtual `/dev/video0` `VIDIOC_*` ioctls, and optional `--anon-exec` executable file-backed `mmap` calls. Unsupported modern syscalls (`clone3`, `close_range`, `openat2`) fail cleanly with `-ENOSYS` so glibc falls back safely. All other syscalls return `SECCOMP_RET_ALLOW` at native speed.
- **Virtual credentials & DAC (`crates/caracal-tracebox/src/main.rs`, `sysv_ipc.rs`):** Desktop apps run under `--uid 1000 --gid 1000 --groups 1000,27,29,44,46` (`caracal`) with zero `LD_PRELOAD` injection; `caracal-tracebox` handles SysV IPC (`shm*`/`sem*`) and `SCM_CREDENTIALS` directly and returns virtual `-EACCES` on mutating path syscalls targeting `/etc`, `/usr`, `/bin`, `/sbin`, `/lib`, `/lib64`, `/var/lib/dpkg`, `/var/lib/apt`, and `/root`. Package management and host-approved `elevate.sock` commands run under `-0 --landlock-profile admin`.
- **Kernel Landlock enforcement (`crates/caracal-tracebox/src/landlock.rs`):** Probes `SYS_landlock_create_ruleset` (444) for kernel ABI version and applies ABI-v1–v5 rulesets (gating v2 `REFER`, v3 `TRUNCATE`, v4 `LANDLOCK_ACCESS_NET_TCP_*` for `--no-net`, and v5 `LANDLOCK_ACCESS_FS_IOCTL_DEV` by ABI) via `--landlock-profile=none|user|compositor|admin` before installing seccomp. Separates read-only (`-b host:guest:ro` / `--ro-bind`) and read-write bind rules, including `:ro` binds for `resolv.conf`, fonts, `/run/caracal-host/proc:ro` (for atomic `/proc/*` telemetry snapshots), and read-only shared folders. Gracefully falls back when `landlock_abi() <= 0`.
- **W^X `--anon-exec` enforcement (`crates/caracal-tracebox/src/main.rs`):** When Android SELinux blocks executable `mmap` of writable rootfs files, `caracal-tracebox` intercepts `mmap` calls requesting `PROT_EXEC` without `MAP_ANONYMOUS` (bypassing the trap for anonymous segments), rewrites `prot` to `PROT_READ | PROT_WRITE`, populates the mapping from the guest fd, and rewinds the syscall PC with deferred signals and preserved early child state to invoke `mprotect(addr, len, orig_prot)`. Memory is never simultaneously mapped writable and executable by the loader flow.
- **`x86_64` and `aarch64` Zygote `SIGSYS` syscall rewriting (`crates/caracal-tracebox/src/sigsys.rs`):** Legacy or restricted syscalls trapped by Android's Zygote `SECCOMP_RET_TRAP` filter (`dup2`, `pipe`, `open`, `creat` on `x86_64`; `faccessat2`/`fchmodat2` on `aarch64`) are caught on `SIGSYS` and transparently rewritten to modern kernel equivalents or safe `-ENOSYS` returns, with benign `x86_64` `ioperm`/`iopl` probes classified explicitly in diagnostics.
- **Android SELinux pseudo-filesystem short-circuiting (`crates/caracal-tracebox/src/main.rs`):** Blocks unprivileged probes of restricted Android pseudo-files (`/dev/block*`, `/sys/block/dm-*`, `/sys/devices/virtual/block/dm-*`, `/sys/dev/block*`, `/sys/block/zram*`, `/sys/class/net*`, `/sys/devices/virtual/net*`, `/sys/firmware/acpi*`, `/proc/net`, `/sys/fs/cgroup`) across `open*`, `stat*`, and `readlink`/`readlinkat` to prevent noisy `sysfs_dm`, `sysfs_net`, `block_device`, and `sysfs_firmware_acpi_tables` SELinux denials unless explicitly overridden by a bind mount.
- **Read-only static and late-bind mounts (`crates/caracal-tracebox/src/late_binds.rs`, `main.rs`):** Supports both static read-only binds (`-b host:guest:ro` / `--ro-bind`) and dynamic bind mounts sent over `CRLB`. Dynamic requests validate magic (`CRLB`), protocol version (`1`), operation (`BIND_OP_ADD` / `BIND_OP_REMOVE`), absolute path syntax (leading `/`, no NUL bytes, length <= 4096 bytes), and `SO_PEERCRED`. Mounts marked read-only (`:ro` or `BIND_FLAG_READONLY`) reject mutating guest syscalls with `-EROFS`.
- **Direct-exec bypass protection:** `libcaracal_loader.so` is a `#![no_std]` static-PIE ELF loader with zero `DT_NEEDED` dependencies. Guest `execve`/`execveat` calls are redirected through the runner into the loader; guest processes attempting to bypass `caracal-tracebox` are denied by Android `untrusted_app` SELinux and terminated.
- **Safe tracee memory access (`crates/caracal-tracebox/src/mem_io.rs`):** Attempts `process_vm_readv`/`process_vm_writev` first and falls back cleanly to `PTRACE_PEEKDATA`/`PTRACE_POKEDATA` on hardened vendor kernels where `proc_mem` access returns `EPERM`/`ENOSYS`.

## 4. Process & Crash Isolation

- **Isolated `:gpu` process (`android/gpu-host/`, `CaracalGpuService`):** Stock Android Vulkan drivers and `AHardwareBuffer` allocations execute in a dedicated non-exported `:gpu` process (`android:exported="false"`, `android:process=":gpu"`). `CaracalGpuBridge` binds with `IBinder.DeathRecipient` so a GPU driver crash triggers `binderDied` without crashing `MainActivity` or losing open app state, allowing automatic `:gpu` restart or fallback to software rendering (`llvmpipe`/`pixman`).
- **Per-app process slots (`:slot_0` through `:slot_15`):** `AndroidManifest.xml` declares 16 isolated non-exported services (`CaracalSlot0Service`..`CaracalSlot15Service`). `SlotManager` actively launches desktop app subtrees in separate processes via Binder lifecycle transactions (`TRANSACT_LAUNCH_PROCESS`, `TRANSACT_IS_RUNNING`, `TRANSACT_STOP_PROCESS`) with `DeathRecipient` tracking, clean shutdown, fallback execution, and crash counters for crash isolation and per-app OOM priority.
- **Phantom Process Monitor detection (`PhantomProcessDetector.kt`):** Reads `settings_enable_monitor_phantom_procs` and surfaces guidance to **Developer Options** only when monitoring is active (`"true"`, `"1"`, or `null` default). Unreadable or unknown values return `monitoringEnabled = false`, and the UI refreshes automatically on `Lifecycle.Event.ON_RESUME` via `rememberPhantomProcessStatus()`.

## 5. Cryptography & Integrity

- **Signed open app catalog & rootfs/Mesa manifests (`catalog/`, `prebuilts/`, `:core-protocol`):**
  - `catalog/catalog.json` and `prebuilts/rootfs-manifest.json` (plus optional `mesa-manifest.json.sig`) are signed with raw 64-byte **Ed25519** (`.sig`, base64-encoded) against pinned SPKI DER base64 public keys (`catalog/pubkey.ed25519`, `prebuilts/rootfs-pubkey.ed25519`).
  - The shared `Ed25519SignatureVerifier` in `:core-protocol` uses JCA `Ed25519` with a pure-Kotlin RFC 8032 fallback (for Android 14 devices lacking JCA `Ed25519`). Both Android (`CatalogManager`, `RootfsManifest`, `MesaPackDownloader`) and CLI checks (`catalog/verify-catalog.sh`, `prebuilts/verify-rootfs-manifest.sh`) fail closed (`SecurityException` / non-zero exit) before parsing JSON.
  - `ResumableChunkedDownloader` verifies optional per-chunk SHA-256 digests (rewinding corrupt partial chunks on HTTP `Range` resume) and full-file SHA-256 digests before atomic rename. Side-by-side OS slots (`RootfsSlotManager`) isolate active and previous rootfs images under `files/rootfs-slots/<slotId>` with externalized `files/home/caracal` and atomic `files/rootfs` symlink swaps.
- **`AndroidKeyStore`-backed `SecretStore` (`SecretStore.kt`):**
  - Guest secrets submitted over `portal.sock` (`PORTAL_OP_SECRET_PUT` / `GET` / `DEL`) are encrypted using a hardware/keystore-bound 256-bit **AES-256-GCM** key (`caracal_secret_key`, `AES/GCM/NoPadding`, 128-bit authentication tag) stored in `AndroidKeyStore`.
  - Only base64-encoded `(key, iv, ciphertext+tag)` tuples are written atomically (`.tmp` + rename) to `filesDir/secrets.enc`. **No plaintext secrets are persisted on disk.**
- **Bridge APK Signature Scheme v2 (`android/bridge-template/`):**
  - `ApkSchemeV2Signer` signs optional per-app Bridge APKs in pure Kotlin using **APK Signature Scheme v2** (block ID `0x7109871a`, algorithm ID `0x0201` **ECDSA-SHA256** on curve **`secp256r1` / P-256**) with chunked SHA-256 digests and `"APK Sig Block 42"` magic framing.
  - `BridgeCallerVerifier` verifies caller APKs via `PackageManager.GET_SIGNING_CERTIFICATES` (handling both single-signer `signingCertificateHistory` and multi-signer `apkContentsSigners`) and compares the SHA-256 certificate digest in **constant time** using `MessageDigest.isEqual`.

## 6. Privacy & Permission Controls

- **Camera & microphone teardown on EOF:**
  - `camera.sock` (`crates/caracal-host/src/bridges.rs`) wraps every active session in `CameraSessionGuard`. When the guest disconnects, sends EOF, or fails a write/interval poll, the guard invokes `on_camera_close` before decrementing `ACTIVE_CAMERA_CLIENTS`, ensuring live `Camera2` (`CameraBridgeCapture`) teardown completes and the Android camera privacy indicator clears before a subsequent client can open the camera.
  - PulseAudio (`guest-overlay/etc/pulse/caracal.pa`) uses `module-suspend-on-idle` to release `audio_in.sock` promptly when idle, and disconnecting `audio_in.sock` tears down capture immediately.
  - Just-in-time runtime permissions (`CAMERA`, `RECORD_AUDIO`, `POST_NOTIFICATIONS`, and `MediaProjection` consent guard) are checked and requested via `RuntimePermissionHelper`, and per-app camera/USB/network toggles live in `CapabilityPreferences` (camera and USB opt-in).
- **URL scheme validation (`CaracalBridgeManager.parseAllowedWebUri`):** Guest `PORTAL_OP_OPEN_URL` requests are strictly limited to `http://` and `https://` URIs (checked on both lowercased prefix and parsed `Uri.scheme`). Arbitrary intents (`file://`, `content://`, `intent://`, custom privileged schemes) are rejected.
- **Single manifest & optional permissions:**
  - `android/app/src/main/AndroidManifest.xml` declares baseline runtime permissions (`INTERNET`, `ACCESS_NETWORK_STATE`, `CAMERA`, `RECORD_AUDIO`, `FOREGROUND_SERVICE`, `FOREGROUND_SERVICE_SPECIAL_USE`, `FOREGROUND_SERVICE_MEDIA_PROJECTION`, `POST_NOTIFICATIONS`) with optional `<uses-feature>` declarations (`android.hardware.camera` and `android.hardware.microphone`, `required="false"`). `CaracalHostService` remains `foregroundServiceType="specialUse"`, internal activities (`PortalFileChooserActivity`, `MirrorSettingsActivity`, `DiagnosticsActivity`, `LicensesActivity`) remain `exported="false"`, and storage defaults to Zero-Install `CaracalWindowActivity` tasks + SAF `CaracalDocumentsProvider` scoped strictly to `/home/caracal`.
  - Optional user-granted `REQUEST_INSTALL_PACKAGES` (for Bridge APKs) and `MANAGE_EXTERNAL_STORAGE` (All Files Access, surfaced in Settings with `tools:ignore="ScopedStorage"`) are also declared in `android/app/src/main/AndroidManifest.xml` for direct F-Droid and GitHub Releases distribution.

## 7. Fuzzing, Testing & Experimental Hardware Opt-In

- **All wire planes validated:** Control (`ctrl.sock` / `CRCW`), Input (`input.sock` / `CRNP`), Present (`present.sock` / `CRDB` + `CRTR`), Audio (`audio_out.sock` / `audio_in.sock`), Camera (`camera.sock` / `CRCM`), USB (`usb.sock` / `CRUS` + `CRBK`), GPU (`gpu.sock` / `CRGS`, 16 opcodes), Late-Binds (`CRLB`), Portal (`portal.sock` / `CRPT`, 10 opcodes), and Elevation (`elevate.sock` / `CREV`). Every framed plane enforces magic, version, explicit max payload caps, and expected `SCM_RIGHTS` fd counts before allocation.
- **24-mode protocol fuzzer:** Exercises all protocol headers, control/display/clipboard/IME structs (including `CTRL_IME_PREEDIT` and `CTRL_IME_DELETE_SURROUNDING`), input records, present meta/hello/trailer overflow math, camera requests, GPU requests/responses, late-bind requests, USB/USB-block requests, portal headers, and elevation headers/payloads locally and in sustained CI runs.
- **Cross-UID `SO_PEERCRED` regression tests:** Validates that peer-credential checks accept matching UIDs and reject mismatched UIDs with `-EACCES`.
- **Android security, lint & UI verification:** CI enforces Spotless, zero-baseline Detekt, permissive license & ELF dependency gates (`./scripts/check-licenses.sh --rust --elf`, `:app:checkReleaseLicenses`), unit tests across all modules, zero Kotlin compiler warnings, and zero Android Lint warnings across debug and release vital lint (`lintDebug`, `lintVitalRelease`), covering `/home/caracal` SAF path confinement, background-process detection, preference persistence, bundled Ed25519 catalog verification, `.deb` confirmation dialogs, manifest permission declarations, and adaptive UI screens with conditional warning hints.
- **Experimental Turnip/KGSL direct GPU opt-in (default-off):** Direct Adreno `/dev/kgsl-3d0` Turnip access is strictly opt-in and **disabled by default**. The default graphics path on all SoCs remains stock Android Vulkan inside the isolated `:gpu` process (with `llvmpipe`/`pixman` software fallback), avoiding elevated device-node exposure or SELinux weakening.

## 8. Reporting Vulnerabilities

Please report security issues privately to the Caracal maintainers with reproduction steps, affected version/commit, Android API level/SoC, and whether the issue affects Tier 0 (`TraceboxBackend`), `:gpu`, host bridges, or optional backends (`backend-shizuku`, `backend-avf`, `backend-root`).
