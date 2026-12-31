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
| **Hardened `DebInstallerActivity`** | Runs `dpkg`/`apt-get` under `--landlock-profile admin` with `apt-get -y -f install` recovery, enforces `EnterprisePolicy.disableExternalDeb` in `onCreate` and `startInstall`, validates rootfs readiness and `StoragePreflight`, stages with `0700`/`0600` permissions and a 512 MiB cap, and deletes staged files in `finally`. | `DebInstallerActivity.kt`, `DebInstallerActivityTest.kt` |
| **16 KB `PT_LOAD` loader safety** | `caracal-loader` upgrades protection inside the reserved anonymous span instead of remapping with `MAP_FIXED` and merges overlapping boundary protections via `prot_spans.rs` (`MaybeUninit`/pointer ops, zero GOT calls). | `crates/caracal-loader/src/prot_spans.rs`, `crates/caracal-loader/src/main.rs` |
| **Pure-Rust Vulkan 3D executor & Venus vtest pipeline** | `caracal-proto` defines `CR3D` execbuffer batches (25-mode fuzzer) and `GPU_PARAM_EXECBUFFER_CAPS`; `caracal-gpu` runs real dynamic Vulkan 1.0/1.1 clear/partial-clear/blit/graphics/compute via `vk_exec.rs` (`;execbuffer=vk_3d+ahb_sync`), supervises optional `venus.sock` (`venus_vtest.rs`, `;venus_vtest=ready\|unavailable`), pins Mesa `25.0.0` SHA-256 with `MESA_SIGN_KID`/`expiresAt`, adds MIT-only `build-virglrenderer.sh` and `build-mesa-packs.yml`, and binds `venus.sock` with `GALLIUM_DRIVER=zink`/`VN_DEBUG=vtest`/`VTEST_SOCKET_NAME`. | `crates/caracal-proto/src/lib.rs`, `crates/caracal-gpu/src/{vk_exec,venus_vtest,server}.rs`, `prebuilts/build-{mesa,virglrenderer}.sh`, `.github/workflows/build-mesa-packs.yml`, `MesaPackManager.kt` |
| **HTTPS transport & network policy** | Explicit `network_security_config.xml` sets `cleartextTrafficPermitted="false"`; built-in Debian mirrors upgrade to `https://` when `etc/ssl/certs/ca-certificates.crt` is present and during latency probes. | `res/xml/network_security_config.xml`, `AndroidManifest.xml`, `DebianMirrorConfig.kt` |
| **External `.deb` hardening & consent** | Redirects limited to HTTPS (max 5 hops, relative `Location` resolved), `MAX_DEB_BYTES = 512 MiB`, optional `debSha256` verification in `catalog/schema.json` and `CatalogManager`, and an explicit confirmation dialog before installing external `.deb` packages. | `DebUrlResolver.kt`, `ExternalDebDialog.kt`, `StoreScreen.kt`, `catalog/schema.json` |
| **R8 shrinking, ABI splits, 16 KB ELF gate & symbols** | `isMinifyEnabled = true`, `isShrinkResources = true`, `proguard-rules.pro` (JNI, LiteRT `2.5.0`, reflective Shizuku/AVF), per-ABI (`arm64-v8a`, `x86_64`) + `universal` APK splits, CI/release 16 KB `PT_LOAD` alignment enforcement (`--android-elf`), and private `release-symbols/` archiving (R8 `mapping.txt` + unstripped native `.so`s, 90-day retention) in `release.yml`. | `android/app/build.gradle.kts`, `proguard-rules.pro`, `scripts/check-licenses.sh`, `.github/workflows/*.yml` |
| **Backend routing & labeling** | `DiagnosticsActivity` custom commands route through `BackendSelector` when `AVF` or `ROOT_NS` is preferred and available; `RuntimeBackendCard` labels `AVF`/`ROOT_NS` as experimental Diagnostics tiers across all 5 locales; unused `:bridge-template` dependency removed from `:app`. | `DiagnosticsActivity.kt`, `PermissionsAndBackendsCards.kt`, `android/app/build.gradle.kts` |
| **Multi-key rotation & anti-rollback** | `Ed25519Keyring.fromJson` supports `catalog/keyring.json` and `prebuilts/rootfs-keyring.json` (`kid:<id>:<sig>` and legacy raw base64, dual-key rollover, `revokedKeyIds`), bundled in the APK and checked by `verify-catalog.sh`, `verify-rootfs-manifest.sh`, and `release.yml`. `ManifestFreshnessPolicy` enforces monotonic version and `expiresAt` expiry across catalog, rootfs, Mesa, and APK update verifiers. | `Ed25519Keyring.kt`, `catalog/keyring.json`, `prebuilts/rootfs-keyring.json`, `RootfsManifest.kt`, `MesaPackDownloader.kt` |
| **Remote signed catalog & APK updater UI** | `RemoteCatalogUpdater` caches verified catalogs atomically (`0600`) and integrates into `CatalogManager.loadVerifiedCatalog`. `AppUpdateChecker` verifies Ed25519-signed APK manifests and exposes a verified download & `FileProvider` install button directly inside `SoftwareUpdatesCard` when an update is available. | `RemoteCatalogUpdater.kt`, `AppUpdateChecker.kt`, `SettingsScreen.kt`, `MainSubsystemActions.kt` |
| **Observability, preflight & self-healing** | `ProcessExitDiagnostics` exports `diagnostics/process-exits.txt` and surfaces a dismissible `AbnormalExitRecoveryCard` in Settings on phantom/memory/native-crash exits. `StoragePreflight` and `RootfsStoragePreflight` guard APT, `DebInstallerActivity`, rootfs downloads, and OS slot activation. `SubsystemRepairHelper` provides battery settings guidance and `dpkg`/`apt`/migration repair. | `ProcessExitDiagnostics.kt`, `StoragePreflight.kt`, `RootfsStoragePreflight.kt`, `SubsystemRepairHelper.kt`, `SettingsScreen.kt` |
| **Enterprise MDM (`AppRestrictions`)** | Full Android managed configuration schema with enforcement across `CaracalElevationBroker`, `AppStoreManager`, `DebInstallerActivity`, `CaracalPreferences`, `RemoteCatalogUpdater`, and `AppUpdateChecker`. | `res/xml/app_restrictions.xml`, `EnterprisePolicyManager.kt` |
| **Desktop input & non-US XKB layouts** | `caracal-compositor` accepts validated `CARACAL_XKB_LAYOUT` / `CARACAL_XKB_VARIANT` (derived from effective locale in `GuestLocaleEnv` with US QWERTY fallback). Compact windows include `WindowQuickKeysBar` (`Esc`, `Tab`, sticky `Ctrl`/`Alt`) via `StickyModifierController`, auto-hidden alongside the phone bar in multi-window/Desktop Mode. | `crates/caracal-compositor/src/keymap.rs`, `GuestLocaleEnv.kt`, `WindowQuickKeysBar.kt`, `WindowChromeHelpers.kt` |
| **License, NOTICE & legal templates** | `scripts/check-licenses.sh --rust` verifies every external Cargo crate is listed in `NOTICE` in addition to the permissive allowlist; counsel-review templates are drafted under `docs/legal/`. | `scripts/check-licenses.sh`, `NOTICE`, `docs/legal/` |

---

## 2. Enterprise MDM (`AppRestrictions`) Reference

Declared in `android/app/src/main/res/xml/app_restrictions.xml` and read by `EnterprisePolicyManager`:

| Key | Type | Default | Enforcement |
| --- | --- | --- | --- |
| `policy_disable_terminal_sudo` | `bool` | `false` | Denies `elevate.sock` requests in `CaracalElevationBroker` and omits `elevate.sock` bind in `AppStoreManager`. |
| `policy_disable_camera_bridge` | `bool` | `false` | Disables `camera.sock` capability bind in `AppStoreManager`. |
| `policy_disable_usb_bridge` | `bool` | `false` | Disables `usb.sock` capability bind in `AppStoreManager`. |
| `policy_disable_external_deb` | `bool` | `false` | Blocks external `debUrl` package installations in `AppStoreManager` and local `.deb` installs in `DebInstallerActivity` with a localized error message. |
| `policy_custom_catalog_url` | `string` | `""` | HTTPS-only URL refreshed via `RemoteCatalogUpdater.refreshFromPolicyIfConfigured` during state refresh; non-HTTPS values are ignored. |
| `policy_custom_update_url` | `string` | `""` | HTTPS-only APK update manifest URL checked via `AppUpdateChecker.checkPolicyUpdate` during update checks; non-HTTPS values are ignored. |
| `policy_custom_apt_mirror` | `string` | `""` | Overrides `CaracalPreferences.getMirrorSelection` to `DebianMirrorPreset.CUSTOM` with the managed mirror URI. |

---

## 3. External Infrastructure, Legal & Product-Scope Checklist

The items below cannot be finished solely inside this repository and require infrastructure,
vendor agreements, hardware labs, or executive product decisions before commercial launch.

### 3.1 Signed Mesa & virglrenderer Pack Publishing

- **Current state in code:** `caracal-gpu` now implements real pure-Rust Vulkan 1.0/1.1 `CR3D`
  graphics, compute, blit, and clear execution (`vk_exec.rs`, `;execbuffer=vk_3d+ahb_sync`) and an
  optional Venus `vtest` supervisor (`venus_vtest.rs`, `venus.sock`). `prebuilts/build-mesa.sh`
  pins Mesa `25.0.0` (`96a53501fd59679654273258c6c6a1055a20e352ee1429f0b123516c7190e5b0`),
  `release.yml` builds and bundles MIT-only Mesa packs into release APKs as uncompressed
  `assets/mesa/<arch>/mesa-pack.tgz` (auto-installed offline by `BundledMesaPackInstaller`, keeping
  custom user packs intact), and `prebuilts/build-virglrenderer.sh` pins `virglrenderer` `1.1.1`
  (`1fc34ffbf2a4f5cf161228f13242e28283bd818901d7daf0027e6ae5fcaeaf9b`) with `STAGE_ANDROID=1`.
- **Remaining external step:** Provide an Android cross-sysroot (`PKG_CONFIG_LIBDIR`) with MIT
  `libepoxy` + `libdrm` to build and bundle `libcaracal_virgl_server.so` in `jniLibs/<abi>/`,
  optionally host signed standalone Mesa packs on an owned multi-region CDN/release, and validate
  Venus/Zink end-to-end on target OEM SoCs (Snapdragon/Adreno, MediaTek/Mali, Exynos/Xclipse,
  Tensor/Mali).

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
- **Commercial legal documents:** Have legal counsel review and finalize the drafted templates
  ([PRIVACY-POLICY-TEMPLATE.md](legal/PRIVACY-POLICY-TEMPLATE.md) and
  [EULA-TEMPLATE.md](legal/EULA-TEMPLATE.md)), export-control classification notes, and a CLA or
  DCO if accepting external contributions.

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
