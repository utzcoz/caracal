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
| **Pure-Rust Vulkan 3D executor, Turnip KGSL priority & Venus vtest** | `caracal-proto` defines `CR3D` execbuffer batches (25-mode fuzzer) and `GPU_PARAM_EXECBUFFER_CAPS`; `caracal-gpu` runs cached dynamic Vulkan 1.0/1.1 execution (`vk_exec.rs`), supervises multi-client `--no-fork` `venus.sock` with crash watchdog recovery (`venus_vtest.rs`), and auto-probes `/dev/kgsl-3d0` on Qualcomm Adreno 6xx/7xx (`turnip.rs`). `build-virglrenderer.sh` embeds a static Android NDK `AHardwareBuffer` DMA-BUF `gbm` shim for non-exporting mobile Vulkan drivers; `build-mesa.sh` and `stage-apk-gpu-packs.sh` cross-build MIT-only Mesa `25.0.0` (`softpipe`, `-Dfreedreno-kmds=kgsl`, zero `libLLVM`, canonical ICD symlinks) synced offline on startup (`MainSubsystemActions.kt`). `MesaPackManager` exports `__EGL_VENDOR_LIBRARY_DIRS` and `VN_PERF=no_fence_feedback,no_event_feedback,no_query_feedback` so Zink OpenGL runs cleanly on Mali-G715. | `crates/caracal-gpu/src/{turnip,vk_exec,venus_vtest,vulkan_probe}.rs`, `prebuilts/build-{mesa,virglrenderer}.sh`, `prebuilts/stage-apk-gpu-packs.sh`, `MainSubsystemActions.kt`, `MesaPackManager.kt`, `BackendSelector.kt`, `AppStoreManager.kt` |
| **HTTPS transport, redirects & default endpoints** | Explicit `network_security_config.xml` sets `cleartextTrafficPermitted="false"`. Unified `HttpsBoundedFetcher` enforces max 5 redirects, relative `Location`, HTTPS downgrade rejection, and `maxBytes + 1` caps across `RootfsManifest`, `MesaPackDownloader`, `AppUpdateChecker`, and `RemoteCatalogUpdater`, with build-time `CARACAL_DEFAULT_UPDATE_URL` / `CARACAL_DEFAULT_CATALOG_URL` overrides. | `HttpsBoundedFetcher.kt`, `res/xml/network_security_config.xml`, `android/app/build.gradle.kts`, `DebianMirrorConfig.kt` |
| **External `.deb` hardening, SHA-256 policy & consent** | Redirects limited to HTTPS (max 5 hops), `MAX_DEB_BYTES = 512 MiB`, optional `debSha256` verification, MDM `policy_require_pinned_deb_sha256` enforcement, and digest status (`verified` vs `unpinned`) shown in `ExternalDebDialog`. | `DebUrlResolver.kt`, `ExternalDebDialog.kt`, `EnterprisePolicyManager.kt`, `AppStoreManager.kt`, `catalog/schema.json` |
| **R8 shrinking, split APK pruning, 16 KB ELF gate & symbols** | `isMinifyEnabled = true`, `isShrinkResources = true`, `proguard-rules.pro`, per-ABI (`arm64-v8a`, `x86_64`) + `universal` splits, `virglrenderer` `llvm-strip --strip-unneeded` with unstripped `symbols/` archiving, opposite-arch asset pruning (`scripts/prune-split-apk-assets.py`), CI `virglrenderer-android-build` gate, and 16 KB `PT_LOAD` alignment checks (`--android-elf`). | `android/app/build.gradle.kts`, `prebuilts/build-virglrenderer.sh`, `scripts/prune-split-apk-assets.py`, `scripts/check-licenses.sh`, `.github/workflows/*.yml` |
| **Backend routing & labeling** | `DiagnosticsActivity` custom commands route through `BackendSelector` when `AVF` or `ROOT_NS` is preferred and available; `RuntimeBackendCard` labels `AVF`/`ROOT_NS` as experimental Diagnostics tiers across all 5 locales; unused `:bridge-template` dependency removed from `:app`. | `DiagnosticsActivity.kt`, `PermissionsAndBackendsCards.kt`, `android/app/build.gradle.kts` |
| **Multi-key rotation & anti-rollback** | `Ed25519Keyring.fromJson` supports `catalog/keyring.json` and `prebuilts/rootfs-keyring.json` (`kid:<id>:<sig>` and legacy raw base64, dual-key rollover, `revokedKeyIds`), bundled in the APK and checked by `verify-catalog.sh`, `verify-rootfs-manifest.sh`, and `release.yml`. `ManifestFreshnessPolicy` enforces monotonic version and `expiresAt` expiry across catalog, rootfs, Mesa, and APK update verifiers. | `Ed25519Keyring.kt`, `catalog/keyring.json`, `prebuilts/rootfs-keyring.json`, `RootfsManifest.kt`, `MesaPackDownloader.kt` |
| **Remote signed catalog & APK updater UI** | `RemoteCatalogUpdater` caches verified catalogs atomically (`0600`) and integrates into `CatalogManager.loadVerifiedCatalog`. `AppUpdateChecker` verifies Ed25519-signed APK manifests and exposes a verified download & `FileProvider` install button directly inside `SoftwareUpdatesCard` when an update is available. | `RemoteCatalogUpdater.kt`, `AppUpdateChecker.kt`, `SettingsScreen.kt`, `MainSubsystemActions.kt` |
| **Observability, preflight, device harness & self-healing** | `ProcessExitDiagnostics` exports `diagnostics/process-exits.txt`; `DiagnosticsBundleExporter` includes kernel `pageSizeBytes`, live `:gpu` summary, `mesa.bundledAvailable`/`installedSource`, and `/home/<user>/` path redaction; `scripts/test-gpu-venus-device.sh` validates device page size, APK libs, `:gpu` summary, and SELinux AVC cleanliness; `StoragePreflight` and `SubsystemRepairHelper` cover preflight and repair. | `ProcessExitDiagnostics.kt`, `DiagnosticsBundleExporter.kt`, `scripts/test-gpu-venus-device.sh`, `StoragePreflight.kt`, `SubsystemRepairHelper.kt` |
| **CDN & KMS manifest tooling** | `prebuilts/generate-rootfs-manifest.py` computes full and 4 MiB `chunkSha256` digests, emits ISO-8601 `expiresAt`, enforces HTTPS URLs, and formats external Cloud KMS/HSM `kid:<id>:<base64>` detached signatures (verified by `--self-test` in CI). | `prebuilts/generate-rootfs-manifest.py`, `prebuilts/verify-rootfs-manifest.sh`, `.github/workflows/ci.yml` |
| **Enterprise MDM (`AppRestrictions`)** | Full Android managed configuration schema with enforcement across `CaracalElevationBroker`, `AppStoreManager`, `DebInstallerActivity`, `CaracalPreferences`, `RemoteCatalogUpdater`, and `AppUpdateChecker`. | `res/xml/app_restrictions.xml`, `EnterprisePolicyManager.kt` |
| **Desktop input & non-US XKB layouts** | `caracal-compositor` accepts validated `CARACAL_XKB_LAYOUT` / `CARACAL_XKB_VARIANT` (derived from effective locale in `GuestLocaleEnv` with US QWERTY fallback). Compact windows include `WindowQuickKeysBar` (`Esc`, `Tab`, sticky `Ctrl`/`Alt`) via `StickyModifierController`, auto-hidden alongside the phone bar in multi-window/Desktop Mode. | `crates/caracal-compositor/src/keymap.rs`, `GuestLocaleEnv.kt`, `WindowQuickKeysBar.kt`, `WindowChromeHelpers.kt` |
| **License, MIT attributions, NOTICE & audit docs** | MIT attributions for `Mesa 25.0.0`, `virglrenderer 1.1.1`, `libdrm 2.4.124`, and `libepoxy 1.5.10` across `NOTICE`, `LicenseRepository.kt`, and all 5 `strings.xml` locales; `scripts/check-licenses.sh --rust` enforces crate and graphics-stack `NOTICE` entries; legal checklist and pentest/KMS runbook live under `docs/`. | `scripts/check-licenses.sh`, `NOTICE`, `docs/legal/THIRD-PARTY-NOTICES-CHECKLIST.md`, `docs/security-audit-scope.md` |

---

## 2. Enterprise MDM (`AppRestrictions`) Reference

Declared in `android/app/src/main/res/xml/app_restrictions.xml` and read by `EnterprisePolicyManager`:

| Key | Type | Default | Enforcement |
| --- | --- | --- | --- |
| `policy_disable_terminal_sudo` | `bool` | `false` | Denies `elevate.sock` requests in `CaracalElevationBroker` and omits `elevate.sock` bind in `AppStoreManager`. |
| `policy_disable_camera_bridge` | `bool` | `false` | Disables `camera.sock` capability bind in `AppStoreManager`. |
| `policy_disable_usb_bridge` | `bool` | `false` | Disables `usb.sock` capability bind in `AppStoreManager`. |
| `policy_disable_external_deb` | `bool` | `false` | Blocks external `debUrl` package installations in `AppStoreManager` and local `.deb` installs in `DebInstallerActivity` with a localized error message. |
| `policy_require_pinned_deb_sha256` | `bool` | `false` | Rejects external `debUrl` installations in `AppStoreManager` unless the catalog entry includes a pinned `debSha256` digest. |
| `policy_disable_turnip` | `bool` | `false` | Disables Turnip (KGSL) selection and `/dev/kgsl-3d0` binding in `AppStoreManager` and locks Settings to Venus. |
| `policy_custom_catalog_url` | `string` | `""` | HTTPS-only URL refreshed via `RemoteCatalogUpdater.refreshFromPolicyIfConfigured` during state refresh; non-HTTPS values are ignored. |
| `policy_custom_update_url` | `string` | `""` | HTTPS-only APK update manifest URL checked via `AppUpdateChecker.checkPolicyUpdate` during update checks; non-HTTPS values are ignored. |
| `policy_custom_apt_mirror` | `string` | `""` | Overrides `CaracalPreferences.getMirrorSelection` to `DebianMirrorPreset.CUSTOM` with the managed mirror URI. |

---

## 3. External Infrastructure, Legal & Product-Scope Checklist

The items below cannot be finished solely inside this repository and require infrastructure,
vendor agreements, hardware labs, or executive product decisions before commercial launch.

### 3.1 Signed Mesa & virglrenderer Pack Publishing

- **Current state in code:** `caracal-gpu` implements real pure-Rust Vulkan 1.0/1.1 `CR3D`
  graphics, compute, blit, and clear execution (`vk_exec.rs`, `;execbuffer=vk_3d+ahb_sync`) and a
  Venus `vtest` supervisor (`venus_vtest.rs`, `venus.sock`, passing `--no-virgl` and
  `RENDER_SERVER_EXEC_PATH`). `prebuilts/build-mesa.sh` pins Mesa `25.0.0`
  (`96a53501fd59679654273258c6c6a1055a20e352ee1429f0b123516c7190e5b0`) and
  `prebuilts/build-virglrenderer.sh` builds a self-contained MIT-only Android cross-sysroot
  (static `libdrm` `2.4.124`, `libepoxy` `1.5.10`, Android NDK `AHardwareBuffer` DMA-BUF `gbm`
  shim `libcaracal_ahb_gbm.a`, unpatched `virglrenderer` `1.1.1`, 16 KB `PT_LOAD`-aligned,
  Android system `DT_NEEDED` only). `prebuilts/stage-apk-gpu-packs.sh` supports QEMU-free
  `x86_64 -> arm64` Mesa `25.0.0` cross-compilation (`softpipe`, zero `libLLVM`, canonical ICD
  symlinks). `release.yml` builds and bundles both the Mesa packs
  (`assets/mesa/<arch>/mesa-pack.tgz`) and both virglrenderer server binaries
  (`lib/<abi>/libcaracal_virgl_{server,render_server}.so`) into release APKs. End-to-end guest
  Venus Vulkan `1.3.269` (`vulkaninfo`) and Zink OpenGL `3.2` / GLES `2.0` (`eglinfo`) are
  verified live on **Pixel 8** (`Android 17`, `Mali-G715 MC7`) with zero SELinux denials.
- **Remaining external step:** Optionally host signed standalone Mesa packs on an owned
  multi-region CDN/release, and expand Venus/Zink & Turnip validation across additional OEM SoCs
  (Snapdragon/Adreno 6xx/7xx, MediaTek/Mali, Exynos/Xclipse).

### 3.2 Owned Multi-Region CDN & Key Management (KMS/HSM)

- Mirror Debian rootfs tarballs, signed `rootfs-manifest.json`, remote `catalog.json`, and
  `update.json` manifests on an owned multi-region CDN (global + mainland China endpoints) so
  first-run provisioning does not depend on `raw.githubusercontent.com/debuerreotype/...` or
  hardcoded repository release assets in `MesaPackDownloader.kt`.
- Generate signed multi-region manifests with `prebuilts/generate-rootfs-manifest.py` (populating
  4 MiB `chunkSha256` arrays and `expiresAt`) once rootfs tarballs are mirrored to owned CDN
  storage.
- Provision Cloud KMS / HSM signing keys and follow the rotation/revocation runbook in
  [security-audit-scope.md](security-audit-scope.md) instead of static CI secrets.

### 3.3 Legal, Trademark & Third-Party App Compliance

- **Proprietary external `.deb` entries (`vscode`, `lark`, `wechat`, `qq`):** Obtain legal review
  for trademark display, EULA compliance, and download endpoint policies. Choose between vendor
  partner agreements, user-initiated external installers with pinned vendor APT/GPG keys or
  SHA-256 digests (`debSha256`), or open-source substitutions (e.g., `VSCodium` for `vscode`).
- **Model & third-party licensing:** Verify commercial distribution terms for `QuickSRNetSmall`
  (`BSD-3-Clause`) and periodically audit generated notices alongside `check-licenses.sh` and
  `:app:checkReleaseLicenses`.
- **Commercial legal documents:** Have legal counsel review and finalize the drafted templates
  ([PRIVACY-POLICY-TEMPLATE.md](legal/PRIVACY-POLICY-TEMPLATE.md),
  [EULA-TEMPLATE.md](legal/EULA-TEMPLATE.md), and
  [THIRD-PARTY-NOTICES-CHECKLIST.md](legal/THIRD-PARTY-NOTICES-CHECKLIST.md)), export-control
  classification notes, and a CLA or DCO if accepting external contributions.

### 3.4 Multi-OEM & 16 KB Hardware Validation + Observability

- Validate across commercial OEM skins and SoCs: Samsung OneUI/DeX, Xiaomi HyperOS, OPPO/OnePlus
  ColorOS, Vivo OriginOS, and Honor MagicOS across Snapdragon/Adreno, MediaTek/Mali,
  Exynos/Xclipse, and Tensor/Mali.
- Run on-device tests on **Android 15+ 16 KB page-size kernels** using
  `scripts/test-gpu-venus-device.sh` to verify `caracal-loader` `PT_LOAD` `mmap` alignment,
  `--anon-exec` rounding, `:gpu` `vk_3d+ahb_sync` / `venus_vtest`, and SELinux AVC cleanliness.
- Archive R8 `mapping.txt` and stripped Rust debug symbols per release build to symbolicate opt-in
  JVM and native crash reports alongside `ApplicationExitInfo` diagnostics.
- Establish a nightly physical-device CI farm executing `run-showcase.sh`, `test-device.sh`,
  upgrade-migration checks (`v(N-1) -> vN`), and performance regression benchmarks
  (`bench-perf-pixel.sh`, `bench-gpu-device.sh`).

### 3.5 Independent Security Audit

Commission an external penetration test against the matrix in
[security-audit-scope.md](security-audit-scope.md) (sandbox/loader, host IPC sockets, GPU/Venus
isolation, elevation broker, documents provider, signed update/catalog verifiers, exported intents,
and diagnostics redaction).

### 3.6 OEM Preinstall Path

- Partnering with an OEM for preinstall grants access to `android.permission.MANAGE_VIRTUAL_MACHINE`,
  unlocking Tier 2 `backend-avf` for native-speed hypervisor-isolated VM execution.
