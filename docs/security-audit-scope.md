# Security Audit Scope & Key Rotation Runbook

This document defines the external penetration testing scope for commercial Caracal releases and the Ed25519 key rotation/revocation runbook for Cloud KMS / HSM operations.

---

## 1. External Penetration Test Scope Matrix

| Surface | Component / Files | Key Checks |
| --- | --- | --- |
| **Syscall sandbox & loader** | `crates/caracal-tracebox/`, `crates/caracal-loader/` | Path canonicalization and symlink escapes; virtual DAC; `--anon-exec` page rounding (4 KB / 16 KB); `mem_io` bounds; Landlock profile escalation; seccomp-BPF coverage. |
| **Host IPC sockets** | `ctrl.sock`, `input.sock`, `present.sock`, `camera.sock`, `usb.sock`, `portal.sock` | `0700` dir / `0600` socket modes; `SO_PEERCRED` checks; frame length fuzzing; `SCM_RIGHTS` FD caps and leak checks; bounded queues. |
| **GPU isolation & Venus** | `gpu.sock`, `venus.sock`, `/dev/kgsl-3d0`, `crates/caracal-gpu/`, `prebuilts/build-virglrenderer.sh` | `CR3D` batch validation and shader cache eviction; `libcaracal_ahb_gbm.a` FD hygiene; `venus.sock` `0600` re-chmod and 5/60s restart cap; `turnip.rs` probe + `policy_disable_turnip`; crash isolation from `:app`. |
| **Elevation broker** | `elevate.sock`, `CaracalElevationBroker`, `caracal-sudo.rs` | Arg/env sanitization; approval prompt bypass; MDM `policy_disable_terminal_sudo`; rate limiting and PTY teardown. |
| **Documents provider** | `CaracalDocumentsProvider` | Canonical symlink boundary inside guest home; `..` / NUL / encoded-slash traversal; read/write mode checks. |
| **Signed updates & catalog** | `HttpsBoundedFetcher.kt`, `RemoteCatalogUpdater.kt`, `AppUpdateChecker.kt`, `RootfsManifest.kt`, `MesaPackDownloader.kt`, `Ed25519Keyring.kt`, `ManifestFreshnessPolicy.kt` | HTTPS-only redirects (max 5 hops, downgrade rejection); `maxBytes + 1` cap; Ed25519 verification (`kid:` and legacy raw base64); revoked key rejection; monotonic version and `expiresAt` anti-rollback; atomic `0600` writes. |
| **External app installers** | `DebUrlResolver.kt`, `AptPackagesResolver.kt`, `ArchiveUrlResolver.kt`, `DebInstallerActivity.kt`, `ExternalDebDialog.kt`, `AppStoreManager.kt` | 512 MiB cap; `0700`/`0600` staging cleanup in `finally`; optional `debSha256` verification; `#apt:` vendor index, `#jb:` / `archiveUrl`, and `npmPackage` handling; MDM blocks and explicit consent dialog. |
| **Exported intents** | `MainActivity`, `DebInstallerActivity`, `OpenWithLinuxActivity` | Release builds disable debug autostart extras (`BuildConfig.DEBUG`); MIME/URI scheme validation; no unintended `FileProvider` exposure. |
| **Diagnostics export** | `DiagnosticsBundleExporter.kt`, `ProcessExitDiagnostics.kt` | Redaction of secrets, bearer tokens, URL credentials, and `/home/<user>/` paths across `summary.json`, `console.log`, and `runtime-manifest.json`; opt-in export only. |

### Out-of-Scope / Known Platform Constraints

- Hypervisor-backed `backend-avf` requires privileged OEM `MANAGE_VIRTUAL_MACHINE` permission and is labeled experimental in Diagnostics.
- Benign Android 17 `linker64` `avc: denied { search }` logs with `tcontext=u:object_r:shell_test_data_file:s0` under `/data/local/tests/*` are filtered by device scripts. All other Caracal AVC denials are treated as defects.

---

## 2. Cloud KMS / HSM Ed25519 Key Rotation & Revocation Runbook

Caracal verifies catalog, rootfs, Mesa, and APK update manifests using `Ed25519Keyring` with two bundled keyrings:

- `catalog/keyring.json` (app store catalog)
- `prebuilts/rootfs-keyring.json` (Debian rootfs manifest and runtime pack metadata)

Both accept detached signatures formatted as `kid:<key-id>:<base64-64byte-sig>` (preferred for zero-downtime rotation) or legacy raw `<base64-64byte-sig>`.

### 2.1 Planned Key Rotation (Zero Downtime)

1. **Generate a new subkey inside KMS/HSM** (e.g., `kid = "kms-2027"`). Export only the single-line base64 DER-encoded SPKI Ed25519 public key. Never export the private key.
2. **Add the new public key to the keyring** while keeping the active key:
   - Add the entry under `"keys"` in `catalog/keyring.json` and/or `prebuilts/rootfs-keyring.json`.
   - Leave `"revokedKeyIds"` unchanged during rollout.
3. **Verify and ship an APK update** containing the updated keyring:
   - Run `./catalog/verify-catalog.sh` and `./prebuilts/verify-rootfs-manifest.sh`.
   - Ship the release so installed clients trust both old and new key IDs.
4. **Switch signing pipelines to the new `kid`:**
   - For rootfs manifests:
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
   - Update `prebuilts/rootfs-pubkey.ed25519` or `catalog/pubkey.ed25519` if legacy single-key scripts read them.
5. **Confirm and retire the old key:**
   - Confirm old signatures still pass on prior app builds during the overlap window.
   - Add the old `kid` to `"revokedKeyIds"` in the next release once retired.

### 2.2 Emergency Key Revocation (Compromised Key)

1. Disable the compromised key version in Cloud KMS / HSM immediately.
2. Add the compromised `kid` to `"revokedKeyIds"` in `catalog/keyring.json` and/or `prebuilts/rootfs-keyring.json`, ensuring a clean replacement `kid` is present in `"keys"`.
3. Re-sign the catalog, rootfs manifest (incrementing `manifestVersion` and `expiresAt`), and update manifest with the replacement KMS key.
4. Ship an expedited APK release with the updated keyring and notify enterprise MDM admins to trigger checks via `policy_custom_update_url`.
5. Run `./catalog/verify-catalog.sh`, `./prebuilts/verify-rootfs-manifest.sh`, and `scripts/test-gpu-venus-device.sh` before promoting to production.
