#!/usr/bin/env python3
"""Generate CDN-hosted rootfs-manifest.json with chunk SHA-256 digests and optional KMS signing."""

from __future__ import annotations

import argparse
import base64
import hashlib
import json
import os
import re
import shlex
import subprocess
import sys
import tempfile
from datetime import datetime, timedelta, timezone
from pathlib import Path

SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
DEFAULT_CHUNK_SIZE = 4 * 1024 * 1024


def compute_digests(path: Path, chunk_size: int) -> tuple[str, int, list[str]]:
    if chunk_size <= 0:
        raise ValueError(f"chunk_size must be positive, got {chunk_size}")
    full = hashlib.sha256()
    chunks: list[str] = []
    size = 0
    with path.open("rb") as fh:
        while True:
            buf = fh.read(chunk_size)
            if not buf:
                break
            full.update(buf)
            chunks.append(hashlib.sha256(buf).hexdigest())
            size += len(buf)
    if size <= 0:
        raise ValueError(f"artifact file is empty: {path}")
    return full.hexdigest(), size, chunks


def validate_urls(urls: list[str], allow_http: bool, label: str) -> list[str]:
    if not urls:
        raise ValueError(f"at least one URL is required for {label}")
    cleaned: list[str] = []
    for raw in urls:
        url = raw.strip()
        if url.startswith("https://"):
            cleaned.append(url)
        elif allow_http and url.startswith("http://"):
            cleaned.append(url)
        else:
            raise ValueError(f"non-HTTPS URL rejected for {label}: {url}")
    return cleaned


def iso_utc(dt: datetime) -> str:
    return dt.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def build_artifact(path: Path, urls: list[str], chunk_size: int, allow_http: bool, arch: str) -> dict:
    valid_urls = validate_urls(urls, allow_http=allow_http, label=arch)
    sha256_hex, size_bytes, chunk_hashes = compute_digests(path, chunk_size)
    return {
        "format": "tar.gz",
        "urls": valid_urls,
        "sha256": sha256_hex,
        "sizeBytes": size_bytes,
        "chunkSizeBytes": chunk_size,
        "chunkSha256": chunk_hashes,
    }


def build_manifest(
    *,
    artifacts: dict[str, dict],
    base_image_id: str,
    codename: str,
    debian_major: int,
    snapshot_id: str,
    manifest_version: int,
    min_apk_version_code: int,
    proto_version: int,
    expires_days: int,
    mesa_version: str,
    now_utc: datetime | None = None,
) -> dict:
    if not artifacts:
        raise ValueError("at least one architecture artifact must be provided")
    now = now_utc or datetime.now(timezone.utc)
    doc = {
        "manifestVersion": manifest_version,
        "generatedAt": iso_utc(now),
        "expiresAt": iso_utc(now + timedelta(days=expires_days)),
        "minApkVersionCode": min_apk_version_code,
        "protoVersion": proto_version,
        "baseImages": {
            base_image_id: {
                "codename": codename,
                "debianMajor": debian_major,
                "snapshotId": snapshot_id,
                "artifacts": artifacts,
            }
        },
        "runtimePacks": {
            "mesa-zink-venus": {
                "version": mesa_version,
                "installPrefix": "/usr/local/lib/caracal/mesa",
                "minProtoVersion": proto_version,
                "maxProtoVersion": proto_version,
                "artifacts": {},
            }
        },
    }
    validate_manifest(doc)
    return doc


def validate_manifest(doc: dict) -> None:
    if not isinstance(doc.get("manifestVersion"), int) or doc["manifestVersion"] < 1:
        raise ValueError("manifestVersion must be a positive integer")
    for field in ("generatedAt", "expiresAt"):
        val = doc.get(field, "")
        if not isinstance(val, str) or not val.endswith("Z"):
            raise ValueError(f"{field} must be an ISO-8601 UTC timestamp ending in Z")
    base_images = doc.get("baseImages")
    if not isinstance(base_images, dict) or not base_images:
        raise ValueError("baseImages must be a non-empty object")
    for img_id, img in base_images.items():
        artifacts = img.get("artifacts")
        if not isinstance(artifacts, dict) or not artifacts:
            raise ValueError(f"baseImages.{img_id}.artifacts must be non-empty")
        for arch, art in artifacts.items():
            urls = art.get("urls")
            if not isinstance(urls, list) or not urls:
                raise ValueError(f"{img_id}/{arch}: urls must be non-empty")
            if not SHA256_RE.match(str(art.get("sha256", ""))):
                raise ValueError(f"{img_id}/{arch}: invalid sha256")
            size = art.get("sizeBytes")
            if not isinstance(size, int) or size <= 0:
                raise ValueError(f"{img_id}/{arch}: invalid sizeBytes")
            chunks = art.get("chunkSha256")
            if not isinstance(chunks, list) or not chunks:
                raise ValueError(f"{img_id}/{arch}: chunkSha256 must be non-empty")
            for ch in chunks:
                if not SHA256_RE.match(str(ch)):
                    raise ValueError(f"{img_id}/{arch}: invalid chunkSha256 entry")


def sign_manifest_with_kms(kms_cmd: str, manifest_path: Path, sign_kid: str | None) -> str:
    argv = shlex.split(kms_cmd) + [str(manifest_path)]
    raw_out = subprocess.check_output(argv, text=True).strip()
    sig_b64 = raw_out.strip()
    try:
        sig_bytes = base64.b64decode(sig_b64, validate=True)
    except Exception as exc:
        raise ValueError(f"KMS command output is not valid base64: {exc}") from exc
    if len(sig_bytes) != 64:
        raise ValueError(f"expected 64-byte raw Ed25519 signature, got {len(sig_bytes)} bytes")
    canonical_b64 = base64.b64encode(sig_bytes).decode("ascii")
    if sign_kid:
        kid = sign_kid.strip()
        if not kid or ":" in kid:
            raise ValueError(f"invalid --sign-kid value: {sign_kid!r}")
        return f"kid:{kid}:{canonical_b64}"
    return canonical_b64


def run_self_test() -> int:
    with tempfile.TemporaryDirectory(prefix="caracal-manifest-test-") as td:
        tmp = Path(td)
        chunk_size = 64 * 1024
        amd64 = tmp / "debian-amd64.tar.gz"
        arm64 = tmp / "debian-arm64.tar.gz"
        amd64.write_bytes(os.urandom(chunk_size * 2 + 1234))
        arm64.write_bytes(os.urandom(chunk_size + 77))

        out_manifest = tmp / "rootfs-manifest.json"
        out_sig = tmp / "rootfs-manifest.sig"
        mock_signer = tmp / "mock-kms.py"
        mock_signer.write_text(
            "import base64, sys\n"
            "assert len(sys.argv) == 2\n"
            "print(base64.b64encode(bytes(range(64))).decode('ascii'))\n",
            encoding="utf-8",
        )

        artifacts = {
            "amd64": build_artifact(
                amd64,
                [
                    "https://cdn.example.com/debian/amd64/rootfs.tar.gz",
                    "https://cn-cdn.example.com/debian/amd64/rootfs.tar.gz",
                ],
                chunk_size=chunk_size,
                allow_http=False,
                arch="amd64",
            ),
            "arm64": build_artifact(
                arm64,
                [
                    "https://cdn.example.com/debian/arm64/rootfs.tar.gz",
                ],
                chunk_size=chunk_size,
                allow_http=False,
                arch="arm64",
            ),
        }
        doc = build_manifest(
            artifacts=artifacts,
            base_image_id="debian-13-trixie",
            codename="trixie",
            debian_major=13,
            snapshot_id="20260501T000000Z",
            manifest_version=2,
            min_apk_version_code=1,
            proto_version=1,
            expires_days=90,
            mesa_version="25.0.0",
        )
        out_manifest.write_text(json.dumps(doc, indent=2) + "\n", encoding="utf-8")

        parsed = json.loads(out_manifest.read_text(encoding="utf-8"))
        validate_manifest(parsed)
        assert len(parsed["baseImages"]["debian-13-trixie"]["artifacts"]["amd64"]["chunkSha256"]) == 3
        assert len(parsed["baseImages"]["debian-13-trixie"]["artifacts"]["arm64"]["chunkSha256"]) == 2
        assert len(parsed["baseImages"]["debian-13-trixie"]["artifacts"]["amd64"]["urls"]) == 2

        sig_text = sign_manifest_with_kms(
            f"{shlex.quote(sys.executable)} {shlex.quote(str(mock_signer))}",
            out_manifest,
            "kms-2026",
        )
        out_sig.write_text(sig_text + "\n", encoding="utf-8")
        parts = out_sig.read_text(encoding="utf-8").strip().split(":", 2)
        assert len(parts) == 3 and parts[0] == "kid" and parts[1] == "kms-2026"
        assert len(base64.b64decode(parts[2], validate=True)) == 64

        try:
            validate_urls(["http://insecure.example.com/a.tar.gz"], allow_http=False, label="amd64")
            raise AssertionError("expected non-HTTPS URL rejection")
        except ValueError:
            pass

    print("GENERATE_ROOTFS_MANIFEST_SELF_TEST_PASS")
    return 0


def parse_args(argv: list[str]) -> argparse.Namespace:
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--self-test", action="store_true", help="Run built-in validation self-test")
    p.add_argument("--amd64-file", type=Path, help="Path to amd64 rootfs tarball")
    p.add_argument("--amd64-url", action="append", default=[], help="CDN HTTPS URL for amd64 (repeatable)")
    p.add_argument("--arm64-file", type=Path, help="Path to arm64 rootfs tarball")
    p.add_argument("--arm64-url", action="append", default=[], help="CDN HTTPS URL for arm64 (repeatable)")
    p.add_argument("--base-image-id", default="debian-13-trixie")
    p.add_argument("--codename", default="trixie")
    p.add_argument("--debian-major", type=int, default=13)
    p.add_argument("--snapshot-id", default=datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ"))
    p.add_argument("--manifest-version", type=int, default=1)
    p.add_argument("--min-apk-version-code", type=int, default=1)
    p.add_argument("--proto-version", type=int, default=1)
    p.add_argument("--chunk-size-bytes", type=int, default=DEFAULT_CHUNK_SIZE)
    p.add_argument("--expires-days", type=int, default=90)
    p.add_argument("--mesa-version", default="25.0.0")
    p.add_argument("--allow-http", action="store_true", help="Allow http:// URLs (testing only)")
    p.add_argument("--output", type=Path, help="Output path for rootfs-manifest.json")
    p.add_argument(
        "--kms-sign-cmd",
        help="External KMS/HSM signing command invoked as '<cmd> <manifest_path>' returning base64 Ed25519 sig",
    )
    p.add_argument("--sign-kid", help="Keyring key ID prefix for detached signature (kid:<id>:<base64>)")
    p.add_argument("--sig-output", type=Path, help="Output path for detached signature file")
    return p.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(sys.argv[1:] if argv is None else argv)
    if args.self_test:
        return run_self_test()

    artifacts: dict[str, dict] = {}
    if args.amd64_file is not None:
        artifacts["amd64"] = build_artifact(
            args.amd64_file, args.amd64_url, args.chunk_size_bytes, args.allow_http, "amd64"
        )
    if args.arm64_file is not None:
        artifacts["arm64"] = build_artifact(
            args.arm64_file, args.arm64_url, args.chunk_size_bytes, args.allow_http, "arm64"
        )
    if not artifacts:
        print("error: provide --amd64-file and/or --arm64-file (or --self-test)", file=sys.stderr)
        return 2
    if args.output is None:
        print("error: --output is required", file=sys.stderr)
        return 2

    doc = build_manifest(
        artifacts=artifacts,
        base_image_id=args.base_image_id,
        codename=args.codename,
        debian_major=args.debian_major,
        snapshot_id=args.snapshot_id,
        manifest_version=args.manifest_version,
        min_apk_version_code=args.min_apk_version_code,
        proto_version=args.proto_version,
        expires_days=args.expires_days,
        mesa_version=args.mesa_version,
    )
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(doc, indent=2) + "\n", encoding="utf-8")
    print(f"wrote {args.output}")

    if args.kms_sign_cmd:
        if args.sig_output is None:
            print("error: --sig-output is required with --kms-sign-cmd", file=sys.stderr)
            return 2
        sig = sign_manifest_with_kms(args.kms_sign_cmd, args.output, args.sign_kid)
        args.sig_output.parent.mkdir(parents=True, exist_ok=True)
        args.sig_output.write_text(sig + "\n", encoding="utf-8")
        print(f"wrote {args.sig_output}")

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
