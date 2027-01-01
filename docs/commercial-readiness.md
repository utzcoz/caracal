# Caracal Commercial Readiness Guide

This guide tracks the commercial-hardening controls already implemented in Caracal, the Enterprise MDM (`AppRestrictions`) schema, and the remaining external items needed before a commercial launch.

---

## 1. Completed In-Repo Hardening

| Area | Summary | Key Files |
| --- | --- | --- |
| **Debug-only automation** | `hasAutostartIntent` and `dispatchAutostartIntent` on exported `MainActivity` are gated behind `BuildConfig.DEBUG`. | `DiagnosticsActivity.kt`, `MainActivity.kt` |
| **Hardened `DebInstallerActivity`** | Runs under `--landlock-profile admin` with `apt-get -y -f install` recovery, enforces `disableExternalDeb`, checks `StoragePreflight`, stages at `0700`/`0600` (512 MiB cap), and cleans up in `finally`. | `DebInstallerActivity.kt`, `DebInstallerActivityTest.kt` |
| **16 KB `PT_LOAD` loader safety** | `caracal-loader` updates protections inside the reserved span (no `MAP_FIXED`) and merges overlapping boundaries in `prot_spans.rs` (zero GOT calls). | `crates/caracal-loader/src/prot_spans.rs`, `main.rs` |
| **Vulkan 3D, Turnip & Venus `vtest`** | Pure-Rust `CR3D` executor (`vk_exec.rs`), `--no-fork` `venus.sock` watchdog (`venus_vtest.rs`), and Adreno 6xx/7xx `turnip.rs` probe. `build-virglrenderer.sh` embeds `libcaracal_ahb_gbm.a`; `stage-apk-gpu-packs.sh` cross-builds MIT-only Mesa `25.0.0` (zero `libLLVM`), synced offline on startup. | `crates/caracal-gpu/src/`, `prebuilts/build-{mesa,virglrenderer}.sh`, `MesaPackManager.kt` |
| **HTTPS transport & caps** | `network_security_config.xml` sets `cleartextTrafficPermitted="false"`. `HttpsBoundedFetcher` caps redirects (max 5, HTTPS-only) and body sizes (`maxBytes + 1`) across all downloaders. | `HttpsBoundedFetcher.kt`, `res/xml/network_security_config.xml`, `build.gradle.kts` |
| **External app installers** | Supports `.deb`, `#apt:` vendor indexes, `archiveUrl` / `#jb:` JetBrains releases, and global `npmPackage` (`--foreground-scripts`). Enforces 512 MiB cap, optional `debSha256`, MDM `policy_require_pinned_deb_sha256`, and consent dialog. | `DebUrlResolver.kt`, `AptPackagesResolver.kt`, `ArchiveUrlResolver.kt`, `ExternalDebDialog.kt`, `AppStoreManager.kt` |
| **R8, splits, 16 KB ELF & CI** | R8 + resource shrinking, per-ABI + `universal` splits, monotonic `deriveVersionCode` (`v0.5.0` -> `50099`), fixed `release.yml` Mesa staging order & split-APK signing env, `prune-split-apk-assets.py`, symbol archiving, and 16 KB `PT_LOAD` checks. | `android/app/build.gradle.kts`, `.github/workflows/*.yml`, `scripts/check-licenses.sh` |
| **ANR & compositor fixes** | `UiProgressCoalescer`, `UiLogBatcher`, 100 ms `ResumableChunkedDownloader` callbacks, off-main I/O, and memoized Compose scans fix installation ANRs. `leave_pointer_surface()` fixes cross-client `wl_pointer` panics. | `UiUpdateCoalescer.kt`, `ResumableChunkedDownloader.kt`, `crates/caracal-compositor/src/main.rs` |
| **Backend routing & labeling** | `DiagnosticsActivity` routes custom commands via `BackendSelector`. `RuntimeBackendCard` labels `AVF`/`ROOT_NS` as experimental Diagnostics tiers across 5 locales. Unused `:bridge-template` dep removed from `:app`. | `DiagnosticsActivity.kt`, `PermissionsAndBackendsCards.kt`, `build.gradle.kts` |
| **Key rotation & anti-rollback** | `Ed25519Keyring` (`catalog/keyring.json`, `prebuilts/rootfs-keyring.json`) supports `kid:` rotation and `revokedKeyIds`. `ManifestFreshnessPolicy` enforces monotonic versions and `expiresAt`. | `Ed25519Keyring.kt`, `ManifestFreshnessPolicy.kt`, `RootfsManifest.kt` |
| **Remote catalog & APK updater** | `RemoteCatalogUpdater` caches verified catalogs atomically (`0600`). `AppUpdateChecker` verifies signed manifests and exposes download/install in `SoftwareUpdatesCard`. | `RemoteCatalogUpdater.kt`, `AppUpdateChecker.kt`, `SettingsScreen.kt` |
| **Observability & self-healing** | `ProcessExitDiagnostics`, redacted `DiagnosticsBundleExporter` (with `pageSizeBytes`, `:gpu` summary, Mesa source), `test-gpu-venus-device.sh`, `StoragePreflight`, and `SubsystemRepairHelper`. | `ProcessExitDiagnostics.kt`, `DiagnosticsBundleExporter.kt`, `scripts/test-gpu-venus-device.sh` |
| **CDN & KMS manifest tooling** | `generate-rootfs-manifest.py` computes 4 MiB `chunkSha256` digests, emits ISO-8601 `expiresAt`, enforces HTTPS, and formats external KMS/HSM `kid:` signatures (`--self-test` in CI). | `prebuilts/generate-rootfs-manifest.py`, `verify-rootfs-manifest.sh` |
| **Enterprise MDM** | Full `AppRestrictions` schema enforced across elevation, bridges, installers, mirrors, catalog, and update checks. | `res/xml/app_restrictions.xml`, `EnterprisePolicyManager.kt` |
| **Desktop input & XKB layouts** | Validated `CARACAL_XKB_LAYOUT` / `CARACAL_XKB_VARIANT` with US fallback. Compact `WindowQuickKeysBar` (`Esc`, `Tab`, sticky `Ctrl`/`Alt`) auto-hides in Desktop Mode. | `crates/caracal-compositor/src/keymap.rs`, `GuestLocaleEnv.kt`, `WindowQuickKeysBar.kt` |
| **Notices & audit docs** | MIT attributions for `Mesa 25.0.0`, `virglrenderer 1.1.1`, `libdrm 2.4.124`, and `libepoxy 1.5.10` in `NOTICE`, `LicenseRepository.kt`, and 5 locales; enforced by `check-licenses.sh`. | `scripts/check-licenses.sh`, `NOTICE`, `docs/legal/`, `docs/security-audit-scope.md` |

On **Pixel 8** (`arm64-v8a`, Android 17), the R8-shrunk `v0.5.0` release APK (`versionCode=50099`) passed smoke testing with a `167 ms` cold launch and zero crashes, ANRs, or reflection errors.

---

## 2. Enterprise MDM (`AppRestrictions`) Reference

Declared in `android/app/src/main/res/xml/app_restrictions.xml` and read by `EnterprisePolicyManager`:

| Key | Type | Default | Enforcement |
| --- | --- | --- | --- |
| `policy_disable_terminal_sudo` | `bool` | `false` | Denies `elevate.sock` requests and omits the bind in `AppStoreManager`. |
| `policy_disable_camera_bridge` | `bool` | `false` | Disables `camera.sock` bind in `AppStoreManager`. |
| `policy_disable_usb_bridge` | `bool` | `false` | Disables `usb.sock` bind in `AppStoreManager`. |
| `policy_disable_external_deb` | `bool` | `false` | Blocks external `debUrl` installs in `AppStoreManager` and local `.deb` installs in `DebInstallerActivity`. |
| `policy_require_pinned_deb_sha256` | `bool` | `false` | Rejects external `debUrl` installs unless `debSha256` is pinned in the catalog. |
| `policy_disable_turnip` | `bool` | `false` | Disables Turnip (KGSL) and `/dev/kgsl-3d0` binding; locks Settings to Venus. |
| `policy_custom_catalog_url` | `string` | `""` | HTTPS-only URL refreshed by `RemoteCatalogUpdater`; non-HTTPS values are ignored. |
| `policy_custom_update_url` | `string` | `""` | HTTPS-only APK manifest URL checked by `AppUpdateChecker`; non-HTTPS values are ignored. |
| `policy_custom_apt_mirror` | `string` | `""` | Overrides `CaracalPreferences.getMirrorSelection` to `CUSTOM` with the managed URI. |

---

## 3. External Launch Checklist

These items require infrastructure, vendor agreements, hardware labs, or legal counsel outside this repository.

### 3.1 Mesa & `virglrenderer` Validation Across SoCs
- **Done in-repo:** `caracal-gpu` runs pure-Rust `CR3D` Vulkan 1.0/1.1 (`vk_exec.rs`) and supervises MIT-only `virglrenderer 1.1.1` Venus `vtest` (`libcaracal_ahb_gbm.a`, 16 KB aligned, zero `libLLVM`). `release.yml` bundles Mesa `25.0.0` packs and virglrenderer servers into release APKs.
- **Verified baseline:** Pixel 8 (`Android 17`, `Mali-G715 MC7`) passes guest Venus Vulkan `1.3.269` (`vulkaninfo`) and Zink OpenGL `3.2` / GLES `2.0` (`eglinfo`) with zero SELinux denials.
- **Remaining:** Optionally mirror signed Mesa packs on an owned CDN, and validate Venus/Zink and Turnip on Snapdragon/Adreno 6xx/7xx, MediaTek/Mali, and Exynos/Xclipse hardware.

### 3.2 Owned Multi-Region CDN & KMS/HSM
- Mirror Debian rootfs tarballs, `rootfs-manifest.json`, remote `catalog.json`, and `update.json` on an owned multi-region CDN (global + mainland China) instead of `raw.githubusercontent.com/debuerreotype/...` or hardcoded release assets in `MesaPackDownloader.kt`.
- Generate manifests with 4 MiB `chunkSha256` arrays and `expiresAt` using `prebuilts/generate-rootfs-manifest.py`.
- Provision Cloud KMS / HSM keys and follow [security-audit-scope.md](security-audit-scope.md) instead of static CI secrets.

### 3.3 Legal, Trademark & Third-Party Apps
- **External catalog entries:** Obtain legal review for trademark display, EULA compliance, and download policies covering `.deb`/`#apt:` apps (`vscode`, `lark`, `wechat`, `qq`, `claude-desktop`, `cursor`), `archiveUrl`/`#jb:` JetBrains IDEs & Toolbox, and `npmPackage` AI CLIs (`claude-code`, `gemini-cli`, `codex-cli`, `grok-cli`, `opencode`). Consider vendor agreements, pinned digests (`debSha256`), or open-source alternatives (e.g., `VSCodium`).
- **Model licensing:** Confirm commercial redistribution rights for `QuickSRNetSmall` (`BSD-3-Clause`) alongside `check-licenses.sh` and `:app:checkReleaseLicenses`.
- **Legal documents:** Have counsel finalize [PRIVACY-POLICY-TEMPLATE.md](legal/PRIVACY-POLICY-TEMPLATE.md), [EULA-TEMPLATE.md](legal/EULA-TEMPLATE.md), and [THIRD-PARTY-NOTICES-CHECKLIST.md](legal/THIRD-PARTY-NOTICES-CHECKLIST.md), plus export-control notes and a CLA/DCO.

### 3.4 Multi-OEM, 16 KB Hardware & CI Farm
- Test across Samsung OneUI/DeX, Xiaomi HyperOS, OPPO/OnePlus ColorOS, Vivo OriginOS, and Honor MagicOS.
- Run `scripts/test-gpu-venus-device.sh` on Android 15+ **16 KB page-size kernels** to verify `caracal-loader` `PT_LOAD` alignment, `--anon-exec`, `:gpu`, and SELinux AVC cleanliness.
- Archive R8 `mapping.txt` and stripped Rust symbols per release for opt-in crash symbolication.
- Set up a nightly device farm running `run-showcase.sh`, `test-device.sh`, `v(N-1) -> vN` migrations, `bench-perf-pixel.sh`, and `bench-gpu-device.sh`.

### 3.5 External Security Audit
Commission a penetration test against [security-audit-scope.md](security-audit-scope.md) (sandbox/loader, IPC sockets, GPU/Venus, elevation broker, documents provider, signed updaters, exported intents, and diagnostics redaction).

### 3.6 OEM Preinstall Path
An OEM preinstall partnership grants `android.permission.MANAGE_VIRTUAL_MACHINE`, unlocking Tier 2 `backend-avf` for hypervisor-isolated VM execution.
