#!/usr/bin/env python3
"""Prune mismatched-architecture Mesa and guest-bin assets from per-ABI split APKs."""

import argparse
import os
import shutil
import subprocess
import sys
import tempfile
import zipfile

OPPOSITE_ARCH = {
    "arm64-v8a": "amd64",
    "x86_64": "arm64",
}

KEEP_ARCH = {
    "arm64-v8a": "arm64",
    "x86_64": "amd64",
}


def prune_apk(in_apk: str, abi: str, out_apk: str, zipalign: str = "") -> tuple[int, int]:
    if abi not in OPPOSITE_ARCH:
        raise ValueError(f"Unsupported ABI '{abi}' (expected arm64-v8a or x86_64)")
    drop_arch = OPPOSITE_ARCH[abi]
    drop_prefixes = (
        f"assets/mesa/{drop_arch}/",
        f"assets/guest-bins/{drop_arch}/",
    )
    kept = 0
    dropped = 0
    with tempfile.TemporaryDirectory() as td:
        tmp_out = os.path.join(td, "pruned.apk")
        with zipfile.ZipFile(in_apk, "r") as zin, zipfile.ZipFile(tmp_out, "w") as zout:
            for item in zin.infolist():
                if item.filename.startswith(drop_prefixes):
                    dropped += 1
                    continue
                if item.filename.startswith("META-INF/") and item.filename.endswith(
                    (".RSA", ".DSA", ".EC", ".SF", "MANIFEST.MF")
                ):
                    dropped += 1
                    continue
                data = zin.read(item.filename)
                zout.writestr(item, data, compress_type=item.compress_type)
                kept += 1
        if zipalign:
            aligned = os.path.join(td, "aligned.apk")
            subprocess.run([zipalign, "-P", "16", "-f", "4", tmp_out, aligned], check=True)
            shutil.move(aligned, out_apk)
        else:
            shutil.move(tmp_out, out_apk)
    return kept, dropped


def self_test() -> None:
    with tempfile.TemporaryDirectory() as td:
        src = os.path.join(td, "in.apk")
        out = os.path.join(td, "out.apk")
        with zipfile.ZipFile(src, "w") as zf:
            zf.writestr("assets/mesa/arm64/mesa-pack.tgz", b"arm64-mesa", compress_type=zipfile.ZIP_STORED)
            zf.writestr("assets/mesa/amd64/mesa-pack.tgz", b"amd64-mesa", compress_type=zipfile.ZIP_STORED)
            zf.writestr("assets/guest-bins/arm64/usr/local/bin/caracal-compositor", b"a64")
            zf.writestr("assets/guest-bins/amd64/usr/local/bin/caracal-compositor", b"x64")
            zf.writestr("assets/catalog/catalog.json", b"{}", compress_type=zipfile.ZIP_DEFLATED)
        kept, dropped = prune_apk(src, "arm64-v8a", out)
        assert kept == 3 and dropped == 2, f"Unexpected counts: kept={kept} dropped={dropped}"
        with zipfile.ZipFile(out, "r") as zf:
            names = set(zf.namelist())
            assert "assets/mesa/arm64/mesa-pack.tgz" in names
            assert "assets/guest-bins/arm64/usr/local/bin/caracal-compositor" in names
            assert "assets/catalog/catalog.json" in names
            assert not any(n.startswith("assets/mesa/amd64/") for n in names)
            assert not any(n.startswith("assets/guest-bins/amd64/") for n in names)
            assert zf.getinfo("assets/mesa/arm64/mesa-pack.tgz").compress_type == zipfile.ZIP_STORED
            assert zf.getinfo("assets/catalog/catalog.json").compress_type == zipfile.ZIP_DEFLATED
    print("PRUNE_SPLIT_APK_ASSETS_SELF_TEST_PASS")


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--apk")
    ap.add_argument("--abi", choices=tuple(KEEP_ARCH.keys()))
    ap.add_argument("--out")
    ap.add_argument("--zipalign", default="")
    ap.add_argument("--self-test", action="store_true")
    args = ap.parse_args()
    if args.self_test:
        self_test()
        return 0
    if not args.apk or not args.abi:
        ap.error("--apk and --abi are required unless --self-test is passed")
    out_path = args.out or args.apk
    kept, dropped = prune_apk(args.apk, args.abi, out_path, zipalign=args.zipalign)
    print(f"Pruned {out_path} ({args.abi}): kept={kept} dropped={dropped}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
