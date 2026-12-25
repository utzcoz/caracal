# Caracal Security Architecture & Threat Model

This document describes Caracal's threat model, trust boundaries, isolation mechanisms, cryptography, privacy controls, and hardening verification across the pure-Rust native workspace (`crates/caracal-{proto,loader,tracebox,shim,host,gpu,compositor}`) and Kotlin (`src/main/kotlin`) Android host modules.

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
- **`run/caps/`** (per-capability bridge planes, mounted selectively into authorized sandboxes):
  - `camera.sock` (`CRCM`) — virtual camera frame stream
  - `usb.sock` (`CRUS` / `CRBK`) — host USB device and block RPC
  - `portal.sock` (`CRPT`) — notifications, secrets, URL open, PDF print, screencast
  - `gpu.sock` (`CRGS`) — isolated `:gpu` Vulkan/`AHardwareBuffer` RPC
- **Late-bind control socket (`CARACAL_LATE_BINDS_SOCK`, `CRLB`)** — runner-scoped dynamic bind-mount attach/detach channel.

Separating `session/` from `caps/` mitigates shared-UID `SO_PEERCRED` limitations by preventing unprivileged app sandboxes from being given session control, input injection, or presentation sockets.

### POSIX Modes & Peer Authentication

- **Directory permissions:** Every broker and GPU socket directory (`session/`, `caps/`, `xdg/`) is created and `chmod`'d to `0700` (owner-only rwx).
- **Socket permissions:** Every listening `AF_UNIX` socket (`ctrl.sock`, `input.sock`, `present.sock`, `camera.sock`, `usb.sock`, `portal.sock`, `gpu.sock`, late-bind socket, and X11 IME socket) is `chmod`'d to `0600` (owner-only rw).
- **`SO_PEERCRED` enforcement:** On every `accept()`, the server calls `caracal_proto::check_peercred(fd, expected_uid)` (and `late_binds::check_peercred`) using `getsockopt(SOL_SOCKET, SO_PEERCRED)`. Any connection whose kernel-reported `ucred.uid` differs from the host process UID (or whose `ucred` length is invalid) is rejected with `-EACCES` and closed immediately before reading any payload.

## 3. Execution Confinement (`caracal-tracebox` & `caracal-loader`)

Tier 0 splits execution between executable native libraries in `nativeLibraryDir` (`libcaracal_tracebox.so`, `libcaracal_loader.so`, `libcaracal_host.so`, `libcaracal_gpu.so`) and the writable Debian 13 rootfs under `app_data_file`.

- **Minimal seccomp-BPF filter (`crates/caracal-tracebox/src/seccomp.rs`):** Installs `PR_SET_NO_NEW_PRIVS` and a `SECCOMP_MODE_FILTER` program returning `SECCOMP_RET_TRACE` only for `execve`/`execveat`, path-bearing syscalls (`openat`, `openat2`, `newfstatat`, `faccessat`/`faccessat2`, `readlinkat`, `mkdirat`, `unlinkat`, `symlinkat`, `linkat`, `renameat`/`renameat2`, `fchmodat`, `fchownat`, `utimensat`, `statx`, `statfs`, `chdir`, `getcwd`, `truncate`, plus legacy `x86_64` non-`*at` variants), `AF_UNIX` `bind`/`connect`, virtual credential identity/capability syscalls (`VirtCred`), and optional `--anon-exec` executable file-backed `mmap` calls. All other syscalls return `SECCOMP_RET_ALLOW` at native speed.
- **Virtual credentials & DAC (`crates/caracal-tracebox/src/main.rs`):** Desktop apps run under `--uid 1000 --gid 1000 --groups 1000,27,29,44,46` (`caracal`), returning virtual `-EACCES` on mutating path syscalls targeting `/etc`, `/usr`, `/bin`, `/sbin`, `/lib`, `/lib64`, `/var/lib/dpkg`, `/var/lib/apt`, and `/root`. Package management runs under `-0 --landlock-profile admin` with `LD_PRELOAD` stripped.
- **Kernel Landlock enforcement (`crates/caracal-tracebox/src/landlock.rs`):** Probes `SYS_landlock_create_ruleset` (444) for kernel ABI version and applies ABI-v1-safe rulesets (with v2 `REFER` / v3 `TRUNCATE` flags gated by ABI) via `--landlock-profile=none|user|compositor|admin` before installing seccomp. Gracefully falls back when `landlock_abi() <= 0`.
- **W^X `--anon-exec` enforcement (`crates/caracal-tracebox/src/main.rs`):** When Android SELinux blocks executable `mmap` of writable rootfs files, `caracal-tracebox` intercepts `mmap` calls requesting `PROT_EXEC` without `MAP_ANONYMOUS`, rewrites `prot` to `PROT_READ | PROT_WRITE`, populates the mapping from the guest fd, and then rewinds the syscall PC to invoke `mprotect(addr, len, orig_prot)`. Memory is never simultaneously mapped writable and executable by the loader flow.
- **`x86_64` Zygote `SIGSYS` syscall rewriting (`crates/caracal-tracebox/src/sigsys.rs`):** Legacy syscalls trapped by Android's Zygote `SECCOMP_RET_TRAP` filter (such as `dup2`, `pipe`, `open`, `creat`) are caught on `SIGSYS` and transparently rewritten to modern kernel equivalents (`dup3`, `pipe2`, `openat`, etc.) or safe `ENOSYS` returns, preventing guest crashes without weakening host seccomp.
- **Read-only late-bind mounts (`crates/caracal-tracebox/src/late_binds.rs`, `main.rs`):** Dynamic bind mounts sent over `CRLB` validate magic (`CRLB`), protocol version (`1`), operation (`BIND_OP_ADD` / `BIND_OP_REMOVE`), absolute path syntax (leading `/`, no NUL bytes, length <= 4096 bytes), and `SO_PEERCRED`. Mounts created with `BIND_FLAG_READONLY` (`1`) are tracked as read-only and mutating guest syscalls targeting them fail with `-EROFS`.
- **Direct-exec bypass protection:** `libcaracal_loader.so` is a `#![no_std]` static-PIE ELF loader with zero `DT_NEEDED` dependencies. Guest `execve`/`execveat` calls are redirected through the runner into the loader; guest processes attempting to bypass `caracal-tracebox` are denied by Android `untrusted_app` SELinux and terminated.
- **Safe tracee memory access (`crates/caracal-tracebox/src/mem_io.rs`):** Attempts `process_vm_readv`/`process_vm_writev` first and falls back cleanly to `PTRACE_PEEKDATA`/`PTRACE_POKEDATA` on hardened vendor kernels where `proc_mem` access returns `EPERM`/`ENOSYS`.

## 4. Process & Crash Isolation

- **Isolated `:gpu` process (`android/gpu-host/`, `CaracalGpuService`):** Stock Android Vulkan drivers and `AHardwareBuffer` allocations execute in a dedicated non-exported `:gpu` process (`android:exported="false"`, `android:process=":gpu"`). `CaracalGpuBridge` binds with `IBinder.DeathRecipient` so a GPU driver crash triggers `binderDied` without crashing `MainActivity` or losing open app state, allowing automatic `:gpu` restart or fallback to software rendering (`llvmpipe`/`pixman`).
- **Per-app process slots (`:slot_0` through `:slot_15`):** `AndroidManifest.xml` declares 16 isolated non-exported services (`CaracalSlot0Service`..`CaracalSlot15Service`). `SlotManager` binds app subtrees to separate processes with `DeathRecipient` tracking and crash counters for crash isolation and per-app OOM priority.
- **Phantom Process Monitor detection (`PhantomProcessDetector.kt`):** Reads `settings_enable_monitor_phantom_procs` and surfaces guidance to **Developer Options** only when monitoring is active (`"true"`, `"1"`, or `null` default). Unreadable or unknown values return `monitoringEnabled = false`, and the UI refreshes automatically on `Lifecycle.Event.ON_RESUME` via `rememberPhantomProcessStatus()`.

## 5. Cryptography & Integrity

- **Signed open app catalog (`catalog/` + `CatalogManager.kt`):**
  - `catalog/catalog.json` is signed with raw 64-byte **Ed25519** (`catalog/catalog.sig`, base64-encoded).
  - The verification public key is pinned in `catalog/pubkey.ed25519` (X.509 DER, base64-encoded).
  - Both Android (`CatalogManager.loadVerifiedCatalog`, using `KeyFactory.getInstance("Ed25519")` + `Signature.getInstance("Ed25519")`) and CLI verification (`catalog/verify-catalog.sh` via `openssl pkeyutl -verify -rawin`) reject tampered or unsigned catalogs with a `SecurityException` / non-zero exit status before parsing app entries.
- **`AndroidKeyStore`-backed `SecretStore` (`SecretStore.kt`):**
  - Guest secrets submitted over `portal.sock` (`PORTAL_OP_SECRET_PUT` / `GET` / `DEL`) are encrypted using a hardware/keystore-bound 256-bit **AES-256-GCM** key (`caracal_secret_key`, `AES/GCM/NoPadding`, 128-bit authentication tag) stored in `AndroidKeyStore`.
  - Only base64-encoded `(key, iv, ciphertext+tag)` tuples are written atomically (`.tmp` + rename) to `filesDir/secrets.enc`. **No plaintext secrets are persisted on disk.**
- **`foss` Bridge APK Signature Scheme v2 (`android/bridge-template/`):**
  - `ApkSchemeV2Signer` signs optional per-app Bridge APKs in pure Kotlin using **APK Signature Scheme v2** (block ID `0x7109871a`, algorithm ID `0x0201` **ECDSA-SHA256** on curve **`secp256r1` / P-256**) with chunked SHA-256 digests and `"APK Sig Block 42"` magic framing.
  - `BridgeCallerVerifier` verifies caller APKs via `PackageManager.GET_SIGNING_CERTIFICATES` (handling both single-signer `signingCertificateHistory` and multi-signer `apkContentsSigners`) and compares the SHA-256 certificate digest in **constant time** using `MessageDigest.isEqual`.

## 6. Privacy & Store Policy Separation

- **Camera & microphone teardown on EOF:**
  - `camera.sock` (`crates/caracal-host/src/bridges.rs`) wraps every active session in `CameraSessionGuard`. When the guest disconnects, sends EOF, or fails a write/interval poll, the guard immediately decrements `ACTIVE_CAMERA_CLIENTS` and invokes `on_camera_close`, clearing `CameraBridge` active state so the Android camera privacy indicator clears promptly.
  - PulseAudio (`guest-overlay/etc/pulse/caracal.pa`) uses `module-suspend-on-idle` to release `audio_in.sock` promptly when idle, and disconnecting `audio_in.sock` tears down capture immediately.
  - Just-in-time permissions (`CAMERA`, `POST_NOTIFICATIONS`, `MediaProjection`) are requested only when used.
- **URL scheme validation (`CaracalBridgeManager.parseAllowedWebUri`):** Guest `PORTAL_OP_OPEN_URL` requests are strictly limited to `http://` and `https://` URIs (checked on both lowercased prefix and parsed `Uri.scheme`). Arbitrary intents (`file://`, `content://`, `intent://`, custom privileged schemes) are rejected.
- **Play Store vs `foss` manifest separation:**
  - `android/app/src/main/AndroidManifest.xml` (shared by `play` and `foss`) includes only baseline runtime permissions (`INTERNET`, `ACCESS_NETWORK_STATE`, `CAMERA`, `FOREGROUND_SERVICE`, `FOREGROUND_SERVICE_SPECIAL_USE`, `FOREGROUND_SERVICE_MEDIA_PROJECTION`, `POST_NOTIFICATIONS`) and defaults to Zero-Install `CaracalWindowActivity` tasks + SAF `CaracalDocumentsProvider` scoped strictly to `/home/caracal`.
  - **`REQUEST_INSTALL_PACKAGES` and `MANAGE_EXTERNAL_STORAGE` live strictly in `android/app/src/foss/AndroidManifest.xml`** so the `play` flavor remains compliant with Google Play policy.

## 7. Fuzzing, Testing & Experimental Hardware Opt-In

- **All 7 wire planes validated:** Control (`ctrl.sock` / `CRCW`), Input (`input.sock` / `CRNP`), Present (`present.sock` / `CRDB` + `CRTR`), Audio (`audio_out.sock` / `audio_in.sock`), Camera (`camera.sock` / `CRCM`), USB (`usb.sock` / `CRUS` + `CRBK`), GPU (`gpu.sock` / `CRGS`), plus Late-Binds (`CRLB`) and Portal (`portal.sock` / `CRPT`). Every framed plane enforces magic, version, explicit max payload caps, and expected `SCM_RIGHTS` fd counts before allocation.
- **18-mode protocol fuzzer (`crates/caracal-proto/src/bin/caracal_fuzz_proto.rs`):** Exercises all protocol headers, control/display/clipboard/IME structs, input records, present meta/hello/trailer overflow math, camera requests, GPU requests/responses, late-bind requests, USB/USB-block requests, and portal headers (`caracal-fuzz-proto 200000` locally, and sustained `--seconds 60` fuzz runs in hardening CI).
- **Cross-UID `SO_PEERCRED` regression tests (`crates/caracal-proto/tests/security_peercred.rs`):** Validates that `check_peercred` accepts matching UIDs and rejects mismatched UIDs with `-EACCES`.
- **Android security & UI tests (Robolectric `4.18.1`):** `CaracalDocumentsProviderSecurityTest` enforces `/home/caracal` SAF path confinement, `CaracalLogicRobolectricTest` covers `PhantomProcessDetector`, `CaracalPreferences`, bundled Ed25519 catalog verification, and `.deb` confirmation dialogs, and `CaracalScreensRobolectricTest` validates adaptive screens and conditional warning hints.
- **Experimental Turnip/KGSL direct GPU opt-in (default-off):** Direct Adreno `/dev/kgsl-3d0` Turnip access is strictly opt-in and **disabled by default**. The default graphics path on all SoCs remains stock Android Vulkan inside the isolated `:gpu` process (with `llvmpipe`/`pixman` software fallback), avoiding elevated device-node exposure or SELinux weakening.

## 8. Reporting Vulnerabilities

Please report security issues privately to the Caracal maintainers with reproduction steps, affected version/commit, Android API level/SoC, and whether the issue affects Tier 0 (`TraceboxBackend`), `:gpu`, host bridges, or optional backends (`backend-shizuku`, `backend-avf`, `backend-root`).
