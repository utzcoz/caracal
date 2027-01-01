# Third-Party Notices & License Release Checklist

Run this checklist before every commercial release build. All automated gates must pass with zero suppressions or baseline overrides.

## 1. Caracal First-Party Licenses

- [ ] Caracal repository and APK components remain licensed under `Apache-2.0` (`LICENSE`).
- [ ] Optional host-side `crates/caracal-shim` remains dual-licensed `MIT OR Apache-2.0` and is **not** bundled in guest bins or injected via `LD_PRELOAD`.
- [ ] No C/C++ source files or headers have been added under `crates/`.

## 2. Rust Dependencies (`NOTICE` + Allowlist)

- [ ] `./scripts/check-licenses.sh --rust` passes against the permissive allowlist (no GPL/LGPL/AGPL crates in `cargo metadata`).
- [ ] Every external Cargo crate reported by `check-licenses.sh --rust` is listed in `NOTICE`.
- [ ] `./scripts/check-licenses.sh --elf --android-elf` passes: zero `DT_NEEDED` on `caracal-loader` and static `musl` helpers, zero `libgcc_s.so.1` on `libcaracal_shim.so`, and >= 16 KB `PT_LOAD` alignment on every Android `.so`.

## 3. Android Dependencies

- [ ] `cd android && gradle :app:checkReleaseLicenses --no-daemon` passes for all runtime classpath dependencies.
- [ ] Open-source license screen (`LicenseRepository.kt` + `CatalogSummaryResources.kt`) renders accurately across all 5 locales (`values`, `values-zh`, `values-zh-rCN`, `values-zh-rHK`, `values-zh-rTW`).

## 4. Bundled MIT-Only Graphics Stack

Verify versions, pinned SHA-256 digests, and MIT-only build flags match `NOTICE` and build scripts:

- [ ] **Mesa `25.0.0`** (`prebuilts/build-mesa.sh`): built with `-Dllvm=disabled` and `-Dvideo-codecs=`; packaged uncompressed as `assets/mesa/<arch>/mesa-pack.tgz`.
- [ ] **virglrenderer `1.1.1`** (`prebuilts/build-virglrenderer.sh`): built with `-Dvideo=false`, `--no-virgl` Venus server mode, stripped with `llvm-strip --strip-unneeded`, unstripped symbols archived in `release-symbols/<abi>/`, and zero `libLLVM` in `DT_NEEDED`.
- [ ] **libdrm `2.4.124`** and **libepoxy `1.5.10`**: statically linked inside the MIT-only Android cross-sysroot (`prebuilts/build-virglrenderer.sh`); no external GPL/LGPL shared libs linked.
- [ ] Split APKs pruned via `scripts/prune-split-apk-assets.py` so opposite-arch Mesa and guest assets are removed before signing.

## 5. Runtime Boundary & Bundled Assets

- [ ] **Debian 13 (`trixie/slim`) rootfs**: downloaded separately by the user at runtime from pinned mirrors/CDN (`prebuilts/rootfs-manifest.json`), not redistributed inside the APK.
- [ ] **ML Super-Resolution model (`QuickSRNetSmall`)**: verify `BSD-3-Clause` attribution in `NOTICE` and confirm distribution rights cover commercial release.

## 6. External Catalog Entries (Counsel Review)

- [ ] Review trademark display, EULA compliance, and redistribution terms for third-party external entries in `catalog/catalog.json`:
  - `.deb` / `#apt:` installers (`vscode`, `lark`, `wechat`, `qq`, `claude-desktop`, `cursor`).
  - `archiveUrl` / `#jb:` installers (JetBrains Toolbox and 10 IDEs).
  - Global `npmPackage` installers (AI coding CLIs: `claude-code`, `gemini-cli`, `codex-cli`, `grok-cli`, `opencode`).
- [ ] Confirm enterprise deployments requiring pinned digests enable MDM `policy_require_pinned_deb_sha256` (`app_restrictions.xml`), or substitute open-source builds (e.g., `VSCodium` for `vscode`).
- [ ] Finalize counsel-reviewed [PRIVACY-POLICY-TEMPLATE.md](PRIVACY-POLICY-TEMPLATE.md) and [EULA-TEMPLATE.md](EULA-TEMPLATE.md) before public commercial launch.
