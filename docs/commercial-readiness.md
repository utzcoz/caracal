# Caracal Commercial Readiness Guide

This document summarizes the commercial-hardening controls implemented in the Caracal repository,
documents the managed enterprise configuration (`AppRestrictions`) schema, and tracks the
remaining external infrastructure, legal, hardware, and product-scope items required before a
commercial launch.

---

## 1. Completed In-Repo Hardening

| Area | Implementation | Key Files |
| --- | --- | --- |
| **Debug-only automation hooks** | `hasAutostartIntent` and `dispatchAutostartIntent` on exported `MainActivity` are gated behind `debugBuild: Boolean = BuildConfig.DEBUG`. | `DiagnosticsActivity.kt`, `MainActivity.kt` |
| **HTTPS transport & network policy** | Explicit `network_security_config.xml` sets `cleartextTrafficPermitted="false"`; built-in Debian mirrors upgrade to `https://` when `etc/ssl/certs/ca-certificates.crt` is present and during latency probes. | `res/xml/network_security_config.xml`, `AndroidManifest.xml`, `DebianMirrorConfig.kt` |
| **External `.deb` hardening & consent** | Redirects limited to HTTPS (max 5 hops, relative `Location` resolved), `MAX_DEB_BYTES = 512 MiB`, optional `debSha256` verification in `catalog/schema.json` and `CatalogManager`, and an explicit confirmation dialog before installing external `.deb` packages. | `DebUrlResolver.kt`, `ExternalDebDialog.kt`, `StoreScreen.kt`, `catalog/schema.json` |
| **R8 shrinking, ABI splits & 16 KB ELF gate** | `isMinifyEnabled = true`, `isShrinkResources = true`, `proguard-rules.pro` (JNI, LiteRT `2.5.0`, reflective Shizuku/AVF), per-ABI (`arm64-v8a`, `x86_64`) + `universal` APK splits, and CI/release 16 KB `PT_LOAD` alignment enforcement (`--android-elf`). | `android/app/build.gradle.kts`, `proguard-rules.pro`, `scripts/check-licenses.sh`, `.github/workflows/*.yml` |
| **Backend routing & dependency cleanup** | `DiagnosticsActivity` custom commands route through `BackendSelector` when `AVF` or `ROOT_NS` is preferred and available; unused `:bridge-template` dependency removed from `:app` (retained in `settings.gradle.kts` and unit tests). | `DiagnosticsActivity.kt`, `android/app/build.gradle.kts` |
| **Key rotation & anti-rollback** | `Ed25519Keyring` supports `kid:<id>:<sig>` and legacy raw base64 signatures, dual-key rollover, and `revokedKeyIds`; `ManifestFreshnessPolicy.validateAntiRollback` enforces monotonic version and `expiresAt` expiry. | `Ed25519Keyring.kt`, `Ed25519KeyringTest.kt` |
| **Remote signed catalog & APK updater** | `RemoteCatalogUpdater` fetches fail-closed HTTPS signed catalogs into an atomic `0600` cache (purging on invalid signature/anti-rollback) and integrates into `CatalogManager.loadVerifiedCatalog`. `AppUpdateChecker` verifies Ed25519-signed APK manifests, selects the matching ABI (`universal` fallback), downloads via `ResumableChunkedDownloader`, and installs via non-exported `FileProvider`. | `RemoteCatalogUpdater.kt`, `AppUpdateChecker.kt`, `res/xml/file_paths.xml`, `CatalogManager.kt` |
| **Observability & self-healing** | `ProcessExitDiagnostics` captures abnormal `ApplicationExitInfo` records (classifying phantom-process and memory kills) and exports `diagnostics/process-exits.txt` in `DiagnosticsBundleExporter`. `StoragePreflight` checks free space (`StorageManager.getAllocatableBytes` + `StatFs` fallback) before APT operations. `SubsystemRepairHelper` checks battery optimization status, opens battery settings, and runs `dpkg --configure -a`, `apt-get install -f`, and `SubsystemMigrator.migrateIfNeeded`. | `ProcessExitDiagnostics.kt`, `DiagnosticsBundleExporter.kt`, `StoragePreflight.kt`, `SubsystemRepairHelper.kt`, `SettingsScreen.kt` |
| **Enterprise MDM (`AppRestrictions`)** | Full Android managed configuration schema with enforcement across `CaracalElevationBroker`, `AppStoreManager`, `CaracalPreferences`, `RemoteCatalogUpdater`, and `AppUpdateChecker`. | `res/xml/app_restrictions.xml`, `EnterprisePolicyManager.kt` |
| **Non-US XKB keyboard layouts** | `caracal-compositor` accepts validated `CARACAL_XKB_LAYOUT` / `CARACAL_XKB_VARIANT` (compiled via `setxkbmap` + `xkbcomp` with US QWERTY fallback), and `GuestLocaleEnv` derives `CARACAL_XKB_LAYOUT` from the effective Android locale. | `crates/caracal-compositor/src/keymap.rs`, `GuestLocaleEnv.kt`, `AppStoreManager.kt` |
| **License & NOTICE gate** | `scripts/check-licenses.sh --rust` verifies every external Cargo crate is listed in `NOTICE` in addition to the permissive license allowlist. | `scripts/check-licenses.sh`, `NOTICE` |

---

## 2. Enterprise MDM (`AppRestrictions`) Reference

Declared in `android/app/src/main/res/xml/app_restrictions.xml` and read by `EnterprisePolicyManager`:

| Key | Type | Default | Enforcement |
| --- | --- | --- | --- |
| `policy_disable_terminal_sudo` | `bool` | `false` | Denies `elevate.sock` requests in `CaracalElevationBroker` and omits `elevate.sock` bind in `AppStoreManager`. |
| `policy_disable_camera_bridge` | `bool` | `false` | Disables `camera.sock` capability bind in `AppStoreManager`. |
| `policy_disable_usb_bridge` | `bool` | `false` | Disables `usb.sock` capability bind in `AppStoreManager`. |
| `policy_disable_external_deb` | `bool` | `false` | Blocks external `debUrl` package installations in `AppStoreManager` with a localized error message. |
| `policy_custom_catalog_url` | `string` | `""` | HTTPS-only URL refreshed via `RemoteCatalogUpdater.refreshFromPolicyIfConfigured` during state refresh; non-HTTPS values are ignored. |
| `policy_custom_update_url` | `string` | `""` | HTTPS-only APK update manifest URL checked via `AppUpdateChecker.checkPolicyUpdate` during update checks; non-HTTPS values are ignored. |
| `policy_custom_apt_mirror` | `string` | `""` | Overrides `CaracalPreferences.getMirrorSelection` to `DebianMirrorPreset.CUSTOM` with the managed mirror URI. |

---

## 3. External Infrastructure, Legal & Product-Scope Checklist

The items below cannot be finished solely inside this repository and require infrastructure,
vendor agreements, hardware labs, or executive product decisions before commercial launch.

### 3.1 3D GPU Execution Decision

- **Current state in code:** `GPU_OP_EXECBUFFER` in `crates/caracal-gpu/src/server.rs` currently
  copies CPU backing pixels into an `AHardwareBuffer` (`res.sync_ahb_from_backing`) and signals a
  fence rather than decoding and executing Vulkan/Venus/virglrenderer command streams.
  `prebuilts/rootfs-manifest.json` has empty `mesa-zink-venus.artifacts: {}`, and
  `prebuilts/build-mesa.sh` still contains a placeholder Mesa tarball SHA-256.
- **Launch options:**
  1. Complete full Venus/virglrenderer command execution in `caracal-gpu`, pin the Mesa source
     checksum in `prebuilts/build-mesa.sh`, and publish CI-built Ed25519-signed Mesa packs
     (keeping MIT-only hygiene).
  2. Scope v1 explicitly as a 2D/productivity Linux desktop runtime (with optional Adreno Turnip
     where supported) so marketing claims and SLAs match shipped capability.

### 3.2 Owned Multi-Region CDN & Key Management (KMS/HSM)

- Mirror Debian rootfs tarballs, signed `rootfs-manifest.json`, remote `catalog.json`, and
  `update.json` manifests on an owned multi-region CDN (global + mainland China endpoints) so
  first-run provisioning does not depend on `raw.githubusercontent.com/debuerreotype/...` or
  hardcoded repository release assets in `MesaPackDownloader.kt`.
- Populate 4 MiB `chunkSha256` entries in `prebuilts/rootfs-manifest.json` once served from owned
  CDN storage.
- Migrate Android APK signing keys and Ed25519 catalog/manifest/update signing keys out of static
  GitHub Actions secrets into **Cloud KMS / HSM**, maintaining an offline root key and rotated
  signing subkeys supported by `Ed25519Keyring`.

### 3.3 Legal, Trademark & Third-Party App Compliance

- **Proprietary external `.deb` entries (`vscode`, `lark`, `wechat`, `qq`):** Obtain legal review
  for trademark display, EULA compliance, and download endpoint policies. Choose between vendor
  partner agreements, user-initiated external installers with pinned vendor APT/GPG keys or
  SHA-256 digests (`debSha256`), or open-source substitutions (e.g., `VSCodium` for `vscode`).
- **Model & third-party licensing:** Verify commercial distribution terms for `QuickSRNetSmall`
  (`BSD-3-Clause`) and periodically audit generated notices alongside `check-licenses.sh` and
  `:app:checkReleaseLicenses`.
- **Commercial legal documents:** Publish a Privacy Policy, End User License Agreement (EULA) /
  Terms of Service, export-control notes covering cryptography, and a CLA or DCO if accepting
  external contributions.

### 3.4 Multi-OEM & 16 KB Hardware Validation + Observability

- Validate across commercial OEM skins and SoCs: Samsung OneUI/DeX, Xiaomi HyperOS, OPPO/OnePlus
  ColorOS, Vivo OriginOS, and Honor MagicOS across Snapdragon/Adreno, MediaTek/Mali,
  Exynos/Xclipse, and Tensor/Mali.
- Run on-device tests on **Android 15+ 16 KB page-size kernels** to verify `caracal-loader`
  `PT_LOAD` `mmap` alignment and `caracal-tracebox --anon-exec` page rounding under real kernels.
- Archive R8 `mapping.txt` and stripped Rust debug symbols per release build to symbolicate opt-in
  JVM and native crash reports alongside `ApplicationExitInfo` diagnostics.
- Establish a nightly physical-device CI farm executing `run-showcase.sh`, `test-device.sh`,
  upgrade-migration checks (`v(N-1) -> vN`), and performance regression benchmarks
  (`bench-perf-pixel.sh`, `bench-gpu-device.sh`).

### 3.5 Independent Security Audit Scope

Commission an external penetration test covering:

- `caracal-tracebox` path canonicalization, virtual DAC checks, `--anon-exec`, and `mem_io`.
- `caracal-host` IPC parsers (`ctrl.sock`, `input.sock`, `present.sock`, `camera.sock`, `usb.sock`,
  `portal.sock`, `elevate.sock`) and `SCM_RIGHTS` validation.
- `CaracalElevationBroker` argument/environment sanitization and approval flows.
- `CaracalDocumentsProvider` canonical symlink boundary enforcement.
- `RemoteCatalogUpdater`, `AppUpdateChecker`, and `Ed25519Keyring` revocation/anti-rollback logic.
- Exported Android intent handlers (`MainActivity`, `DebInstallerActivity`, `OpenWithLinuxActivity`).

### 3.6 OEM Preinstall Path

- Partnering with an OEM for preinstall grants access to `android.permission.MANAGE_VIRTUAL_MACHINE`,
  unlocking Tier 2 `backend-avf` for native-speed hypervisor-isolated VM execution.
