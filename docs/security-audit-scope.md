# Security Audit Scope & Key Rotation Runbook

This document scopes independent external penetration testing for commercial Caracal releases and
documents the Ed25519 signing key rotation and revocation runbook for Cloud KMS / HSM operations.

---

## 1. External Penetration Test Scope Matrix

| Surface | Component / Files | Trust Boundary & Key Checks |
| --- | --- | --- |
| **Syscall sandbox & loader** | `crates/caracal-tracebox/`, `crates/caracal-loader/` | Path canonicalization and symlink escape prevention; virtual DAC enforcement; `--anon-exec` page rounding on 4 KB and 16 KB kernels; `mem_io` bounds; Landlock profile escalation checks (`admin` vs user); seccomp-BPF filter completeness. |
| **Host IPC sockets** | `ctrl.sock`, `input.sock`, `present.sock`, `camera.sock`, `usb.sock`, `portal.sock` (`crates/caracal-host/`, `crates/caracal-compositor/`) | Directory `0700` / socket `0600` permissions; `SO_PEERCRED` verification; frame header/length fuzzing; `SCM_RIGHTS` FD count limits and FD leak checks; bounded queues and malformed payload rejection. |
| **GPU isolation & Venus** | `gpu.sock`, `venus.sock`, `/dev/kgsl-3d0` (`crates/caracal-gpu/src/{server,vk_exec,venus_vtest,turnip}.rs`, `prebuilts/build-virglrenderer.sh`) | `CR3D` batch validation (bounds, vertex counts, dispatch dims, SPIR-V magic/alignment); pipeline cache eviction on `destroy_shader`; Android NDK `AHardwareBuffer` DMA-BUF `gbm` shim (`libcaracal_ahb_gbm.a`) FD dup/release hygiene; `venus.sock` `0600` re-chmod on watchdog restart; bounded restart rate (5 per 60 s); `turnip.rs` Adreno 6xx/7xx probing + MDM `policy_disable_turnip` override; crash isolation from main app process. |
| **Elevation broker** | `elevate.sock` (`CaracalElevationBroker`, `crates/caracal-compositor/src/bin/caracal-sudo.rs`) | Argument and environment sanitization; approval prompt bypass attempts; MDM `policy_disable_terminal_sudo` enforcement; rate limiting and PTY teardown. |
| **Documents provider** | `CaracalDocumentsProvider` | Canonical symlink boundary enforcement inside guest storage roots; path traversal (`..`, NUL, encoded slashes); read/write mode enforcement. |
| **Signed updates & catalog** | `HttpsBoundedFetcher.kt`, `RemoteCatalogUpdater.kt`, `AppUpdateChecker.kt`, `RootfsManifest.kt`, `MesaPackDownloader.kt`, `Ed25519Keyring.kt`, `ManifestFreshnessPolicy.kt` | HTTPS-only enforcement and downgrade rejection on `301`/`302`/`303`/`307`/`308` redirects (max 5 hops); `maxBytes + 1` body cap; Ed25519 signature verification (`kid:<id>:<base64>` and legacy raw base64); revoked key rejection; monotonic version and `expiresAt` anti-rollback checks; atomic `0600` cache writes. |
| **External `.deb` install** | `DebUrlResolver.kt`, `DebInstallerActivity.kt`, `ExternalDebDialog.kt`, `AppStoreManager.kt` | 512 MiB cap; `0700`/`0600` staging cleanup in `finally`; optional `debSha256` verification; MDM `policy_disable_external_deb` and `policy_require_pinned_deb_sha256` enforcement; explicit user consent dialog. |
| **Exported Android intents** | `MainActivity`, `DebInstallerActivity`, `OpenWithLinuxActivity` | Release builds must disable debug autostart extras (`BuildConfig.DEBUG`); MIME/URI scheme validation; zero unintended file exposure via `FileProvider`. |
| **Diagnostics export** | `DiagnosticsBundleExporter.kt`, `ProcessExitDiagnostics.kt` | Secret, bearer token, URL credential, and `/home/<user>/` path redaction across `summary.json`, `console.log`, and `runtime-manifest.json`; opt-in user-initiated export only. |

### Out-of-Scope / Known Platform Constraints

- Hypervisor-backed `backend-avf` requires privileged OEM `MANAGE_VIRTUAL_MACHINE` permission and
  is labeled experimental in Diagnostics.
- Benign Android 17 `linker64` `avc: denied { search }` logs with
  `tcontext=u:object_r:shell_test_data_file:s0` under `/data/local/tests/*` are filtered in device
  test scripts; all other Caracal AVC denials are treated as defects.

---

## 2. Cloud KMS / HSM Ed25519 Key Rotation & Revocation Runbook

Caracal verifies catalog, rootfs, Mesa, and APK update manifests using `Ed25519Keyring` with two
repo-bundled keyrings:

- `catalog/keyring.json` (app store catalog)
- `prebuilts/rootfs-keyring.json` (Debian rootfs manifest and runtime pack metadata)

Both accept detached signatures formatted as `kid:<key-id>:<base64-64byte-sig>` (preferred for
zero-downtime rotation) or legacy raw `<base64-64byte-sig>`.

### 2.1 Planned Key Rotation (Zero Downtime)

1. **Generate new signing subkey inside KMS/HSM** (e.g., `kid = "kms-2027"`). Export only the
   DER-encoded SPKI Ed25519 public key (base64, single line). Never export the private key.
2. **Add the new public key to the keyring** while keeping the current active key untouched:
   - Update `catalog/keyring.json` and/or `prebuilts/rootfs-keyring.json` under `"keys"`.
   - Keep `"revokedKeyIds"` unchanged during the rollout window.
3. **Verify & ship an APK update** containing the updated keyring:
   - Run `./catalog/verify-catalog.sh` and `./prebuilts/verify-rootfs-manifest.sh`.
   - Ship the release so installed clients trust both old and new key IDs.
4. **Switch signing pipelines to the new `kid`:**
   - For rootfs manifests, invoke:
     ```bash
     python3 prebuilts/generate-rootfs-manifest.py \
       --amd64-file <amd64.tar.gz> --amd64-url https://cdn.example.com/debian/amd64/rootfs.tar.gz \
       --arm64-file <arm64.tar.gz> --arm64-url https://cdn.example.com/debian/arm64/rootfs.tar.gz \
       --manifest-version <next-version> --expires-days 90 \
       --output prebuilts/rootfs-manifest.json \
       --kms-sign-cmd "<kms-ed25519-sign-wrapper>" \
       --sign-kid kms-2027 \
       --sig-output prebuilts/rootfs-manifest.sig
     ```
   - Update `prebuilts/rootfs-pubkey.ed25519` (or `catalog/pubkey.ed25519`) to match the active key
     if legacy verification scripts check a single pubkey file.
5. **Confirm verification and retire the old key:**
   - Verify old signatures still validate on previous app builds during the overlap window.
   - Once the old key is no longer needed, add its `kid` to `"revokedKeyIds"` in the next release.

### 2.2 Emergency Key Revocation (Compromised Key)

1. Immediately disable the compromised key version in Cloud KMS / HSM.
2. Add the compromised `kid` to `"revokedKeyIds"` in `catalog/keyring.json` and/or
   `prebuilts/rootfs-keyring.json`, and ensure a clean replacement `kid` is present in `"keys"`.
3. Re-sign the latest catalog, rootfs manifest (with incremented `manifestVersion` and fresh
   `expiresAt`), and update manifest using the replacement KMS key.
4. Ship an expedited APK release containing the updated keyring and notify enterprise MDM admins
   to force update checks via `policy_custom_update_url`.
5. Validate with `./catalog/verify-catalog.sh`, `./prebuilts/verify-rootfs-manifest.sh`, and
   `scripts/test-gpu-venus-device.sh` before promoting to production.
