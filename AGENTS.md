# AGENTS.md

Guide for contributors and AI agents working on **Caracal**.

## Overview & License

Caracal is a clean-room, open-source Linux desktop runtime that runs GPU-accelerated Debian 13 (`trixie/slim`) apps as native multi-window tasks from Android 14 (`untrusted_app`). No root, custom ROM, bootloader unlock, or OEM SELinux modifications are required.

- License: `Apache-2.0` (`LICENSE`)
- Key docs: `README.md`, `docs/app-ui-prototype.html`, `docs/linux-subsystem-update-and-users.md`, `docs/architecture.md`, `docs/protocol.md`, `docs/security.md`

## Repository Layout

- `crates/` — 100% pure-Rust native workspace (`edition = "2021"`):
  - `caracal-proto`: shared wire protocol, layout asserts, RW-lock, `SCM_RIGHTS`, fuzzer
  - `caracal-loader`: `#![no_std]` static-PIE ELF loader (zero `DT_NEEDED`, `x86_64` + `aarch64`)
  - `caracal-tracebox`: `ptrace` + `seccomp-BPF` + Landlock + `SIGSYS` + `--anon-exec` + `CRLB` late-binds + virtual `/dev/video0` V4L2 bridge + SysV IPC (`shm*`/`sem*`) & `SCM_CREDENTIALS` emulation (zero `LD_PRELOAD` injection in guest apps)
  - `caracal-shim`: optional host-side `#![no_std]` `MIT OR Apache-2.0` `cdylib` (`libcaracal_shim.so`, zero `libgcc_s.so.1`; no longer bundled in APK guest-bins or injected via `LD_PRELOAD`)
  - `caracal-host`: Android JNI `cdylib` (broker, swapchain, `ANativeWindow`, AAudio, bridges, `CREV` `elevate.sock` PTY sudo broker)
  - `caracal-gpu`: isolated `:gpu` `CRGS` Vulkan/`AHardwareBuffer` RPC server and probe
  - `caracal-compositor`: pure-Rust Wayland compositor, quirks, XWayland/IME, clipboard, `caracal-xdg-portal`, `caracal-audio-fwd`, `caracal-sudo` (static `musl` guest helpers)
  - `caracal-avf-agent`: static `musl` AVF `vsock` guest agent for Tier 2 `backend-avf`
- `android/` — Kotlin Android project (Gradle, AGP, Jetpack Compose, Material 3, Robolectric, Android NDK):
  - `:core-protocol`, `:backend-api`, `:backend-tracebox`, `:backend-shizuku`, `:backend-avf`, `:backend-root`, `:gpu-host`, `:bridge-template`, `:app`
- `catalog/` — Ed25519-signed v2 app store catalog (`catalog.json`, `schema.json`, `catalog.sig`, `pubkey.ed25519`, `verify-catalog.sh`)
- `guest-overlay/` — Debian 13 runtime scripts, PulseAudio config, `apt`/`dpkg`/`sudo`/portal wrappers
- `prebuilts/` — reproducible build scripts for Mesa Zink/Venus, guest binaries, and rootfs
- `scripts/` — `build-native.sh`, `build-guest-arm64.sh`, `test-local.sh`, `test-device.sh`, `run-showcase.sh`, `check-commit-msg.sh`
- `docs/` — UI design, subsystem update/user design, architecture, protocol, security docs, vector icon, and release media

## Hard Rules & Code Conventions

### Native Code (Rust)
- Keep `crates/` **100% pure Rust** — do not add C/C++ source files or headers.
- Every change must pass `cargo +<latest> fmt --all -- --check` and all three CI `cargo +<latest> clippy ... -D warnings` commands (see below).
- Target latest stable Rust/Clippy (CI uses `dtolnay/rust-toolchain@stable`), including `suspicious_runtime_symbol_definitions`, `clippy::needless_range_loop`, `clippy::collapsible_match`, `clippy::manual_is_multiple_of`, and `clippy::chunks_exact_to_as_chunks`. Check `rustup toolchain list` and pass `+<latest>` (e.g., `cargo +1.99.1 ...`) or run `rustup update stable` when the default `rustc` lags CI.

### Android Code (Kotlin)
- Place Kotlin sources under `src/main/kotlin`, `src/test/kotlin`, and `src/androidTest/kotlin` (never `src/main/java`).
- Maximum line length: **110 characters** (enforced by Spotless `ktfmt` (Kotlinlang style, max width 110) and Detekt `MaxLineLength: 110`).
- **Zero Detekt baseline** (`android/detekt.yml`) — fix findings directly rather than creating baselines or broad suppressions.
- **Explicit package imports only** — no wildcard imports, no unused imports, and no inline fully-qualified Kotlin references (`UnnecessaryFullyQualifiedName` + custom `checkNoFullyQualifiedNames` task wired into `spotlessCheck` and `detekt`).

### Naming & Clean-Room Hygiene
- Never use numbered milestone/phase labels in code, tests, scripts, or documentation.
- Never reference proprietary/external Android Linux runtime codenames; use Caracal names (`tracebox`, `caracal-tracebox`, etc.).

### App Store Catalog & Architectures
- Supported host architectures are `arm64` (`arm64-v8a`) and `x86_64` (`amd64`).
- Any change to `catalog/catalog.json` must conform to `catalog/schema.json`, be re-signed with Ed25519 (`catalog/catalog.sig`), and pass `./catalog/verify-catalog.sh`.

### Git Hygiene
- Make a **new commit** per logical change on `main`; never `--amend` previous commits or force-push unless explicitly asked.
- Prefix commit subject lines with the primary module or area name followed by a colon (e.g., `tracebox:`, `compositor:`, `gpu:`, `host:`, `loader:`, `proto:`, `shim:`, `app:`, `backend-tracebox:`, `catalog:`, `guest-overlay:`, `ci:`, `docs:`, `scripts:`).
- Keep every commit message line at most **100 characters** (lines containing links are exempt); validated by `./scripts/check-commit-msg.sh` and CI.
- Separate the commit subject line from the body with a single blank line, and do not add extra unnecessary empty lines inside the commit body (use one compact paragraph or tight bullet list, e.g., via `git commit -F -` instead of multiple `-m` flags).
- Keep `android/app/src/main/jniLibs/` and `build/` untracked/gitignored (rebuild via `./scripts/build-native.sh`).

## Pre-Commit CI Gate (Mandatory)

Before making or pushing commits, run the matching local checks from `.github/workflows/ci.yml` and `.github/workflows/release.yml`:

1. **`commit-message-check`:** Validate every commit with `./scripts/check-commit-msg.sh --commit HEAD` (and `--range origin/main..HEAD` before finishing).
2. **`rust-host-and-tests` (any Rust, catalog, or prebuilt change):** Using the latest installed stable toolchain (`+<latest>`, e.g. `+1.101.0`), run `cargo +<latest> fmt --all -- --check`, all three `cargo +<latest> clippy ... -D warnings` commands (plus `cargo +<latest> clippy --release -p caracal-shim --lib -- -D warnings`), all `cargo +<latest> test -p ...` crates (including `-p caracal-avf-agent`), `./scripts/build-native.sh --host`, `./build/host/caracal-fuzz-proto --seconds 15`, `LD_PRELOAD=./build/host/libcaracal_shim.so ./build/host/test_shim`, `./build/host/libcaracal_tracebox.so -r / -l ./build/host/libcaracal_loader.so --uid 1000 --gid 1000 -- ./build/host/test_shim`, `./build/host/test_compositor_host`, `./build/host/test_gpu_host`, `bash -n prebuilts/*.sh scripts/*.sh`, `CARACAL_CAPS_DIR="$(mktemp -d)" ./build/host/libcaracal_tracebox.so -r / -l ./build/host/libcaracal_loader.so -- ./build/host/test_v4l2_bridge`, `./scripts/check-licenses.sh --rust --elf`, `./catalog/verify-catalog.sh`, and `./prebuilts/verify-rootfs-manifest.sh`.
3. **`android-build` & release lint (any Android, native, or catalog change):** Run `./scripts/build-native.sh --android`, `./catalog/verify-catalog.sh`, `./prebuilts/verify-rootfs-manifest.sh`, and in `android/` run `gradle spotlessCheck detekt :app:checkReleaseLicenses :core-protocol:testDebugUnitTest :backend-tracebox:testDebugUnitTest :bridge-template:testDebugUnitTest :backend-shizuku:testDebugUnitTest :backend-avf:testDebugUnitTest :backend-root:testDebugUnitTest :app:testDebugUnitTest :app:lintDebug :app:lintVitalRelease :app:assembleDebug --no-daemon`.

## Build, Lint & Test Commands

### Rust (Exact CI Checks)
```bash
cargo fmt --all -- --check
cargo clippy --workspace --exclude caracal-host --exclude caracal-loader --all-targets -- -D warnings
cargo clippy --release -p caracal-loader -- -D warnings
cargo clippy -p caracal-host --all-targets -- -D warnings
cargo test -p caracal-proto -p caracal-tracebox -p caracal-shim -p caracal-host -p caracal-gpu -p caracal-compositor -p caracal-avf-agent
```

### Native Builds & Full Local Verification
```bash
./scripts/build-native.sh --host
./scripts/build-native.sh --android
./scripts/build-guest-arm64.sh
./scripts/test-local.sh
```

### Android Formatting, Static Analysis, Unit Tests & APKs
```bash
cd android
gradle spotlessApply spotlessCheck detekt \
  :core-protocol:testDebugUnitTest :backend-tracebox:testDebugUnitTest \
  :bridge-template:testDebugUnitTest :backend-shizuku:testDebugUnitTest \
  :backend-avf:testDebugUnitTest :backend-root:testDebugUnitTest \
  :app:testDebugUnitTest \
  :app:lintDebug :app:lintVitalRelease \
  :app:assembleDebug --no-daemon
```

### Catalog & Manifest Verification
```bash
./catalog/verify-catalog.sh
./prebuilts/verify-rootfs-manifest.sh
```

### Real-Device Verification (Only When a Device Is Provided)
```bash
./scripts/run-showcase.sh --reuse-rootfs <adb-serial>
./scripts/test-device.sh --reuse-rootfs <adb-serial>
```
Device rules:
- Never reboot or root the device, access personal/extra user data, or modify anything outside Caracal's scope.
- Capture **app-only** Wayland surfaces / private `VirtualDisplay` output (no Android status bar, navigation bar, or launcher chrome).
- Verify `/data/local/tmp/caracal-*` temporary artifacts are cleaned up afterward.

## Known Pitfalls

- **`caracal-loader` (`#![no_std]` static-PIE):** Build and Clippy-check it with `--release`. Keep `extern "C"` `memcpy`, `memmove`, `memset`, and `memcmp` signatures using `*mut core::ffi::c_void` / `*const core::ffi::c_void` to satisfy `suspicious_runtime_symbol_definitions`.
- **`aarch64` `caracal-tracebox`:** Do not restore syscall `arg0` (`x0`) on syscall exit because `x0` carries the syscall return value.
- **JVM unit tests and `org.json`:** Android JVM tests run with `isReturnDefaultValues = true` where `org.json` is stubbed; keep catalog parsing in pure-Kotlin `CatalogJson.kt`.
- **Robolectric Android tests (`:app`):** `:app` enables `unitTests.isIncludeAndroidResources = true` and uses Robolectric with `@Config(sdk = [35])` for Compose UI and Android logic tests.
- **Wireless ADB instrumentation:** `connectedAndroidTest` can drop split installs over Wi-Fi ADB; `scripts/test-device.sh` installs APKs with `adb install --no-streaming` and runs `am instrument`.
- **Android 17 `linker64` SELinux noise:** Benign `avc: denied { search }` logs occur for `tcontext=u:object_r:shell_test_data_file:s0` under `/data/local/tests/*`; device scripts filter only that exact context.
- **Local vs. CI Rust versions:** CI uses `dtolnay/rust-toolchain@stable`, which may be newer than the default local `rustc` (e.g., `1.90.0` vs `1.101.0`). Always check `rustup toolchain list` and run `cargo +<latest>` against the newest installed stable toolchain (e.g., `+1.101.0`) before committing any Rust change.
- **Release Android lint (`lintVitalRelease`):** Release APK jobs fail on `[ExtraTranslation]`, `[MissingTranslation]`, and manifest/API lint errors that debug builds skip. Keep `strings.xml` and `catalog_strings.xml` synchronized across `values`, `values-zh`, `values-zh-rCN`, `values-zh-rHK`, and `values-zh-rTW` (for `<plurals>`, `values` uses `one`+`other` while all four Chinese locales use `other` only per CLDR), keep zero Kotlin compiler warnings and zero Android Lint warnings (`lint-results-debug.html`), and always run `:app:lintDebug :app:lintVitalRelease` before committing Android or catalog changes.
