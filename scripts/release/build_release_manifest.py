#!/usr/bin/env python3
"""Build SHA256SUMS.txt and release-manifest.json for Rustata cross-platform releases.

Reads all release artifacts from `--artifacts-dir`, validates that every expected desktop and CLI
artifact is present and non-empty (unless `--allow-partial` is passed for dry-run subsets), computes
SHA-256 digests and exact byte sizes, and writes:
  - `<artifacts-dir>/SHA256SUMS.txt`
  - `<artifacts-dir>/release-manifest.json`: `artifacts` for the downloads
    page of rustata.org and `updates` for its update service

`updates` are the packages installed copies of the desktop app update themselves with. Each is
checked here as the app will check it: signed by the key in `crates/rustata-app/tauri.conf.json`,
for exactly this version. A package the app would refuse stops the release.
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import json
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

TAURI_CONF = Path(__file__).resolve().parents[2] / "crates/rustata-app/tauri.conf.json"
TAG_RE = re.compile(r"^v([0-9]+\.[0-9]+\.[0-9]+(?:-beta\.[0-9]+)?)$")


def expected_specs(version: str) -> list[dict[str, str]]:
    return [
        {
            "filename": f"Rustata_{version}_universal.dmg",
            "platform": "macos",
            "arch": "universal (arm64 + x86_64)",
            "label": "macOS Desktop Workbench (.dmg)",
            "notes": "Signed & notarized universal Apple Silicon + Intel Tauri v2 desktop workbench.",
        },
        {
            "filename": f"rustata-cli-{version}-universal-apple-darwin.tar.gz",
            "platform": "macos",
            "arch": "universal (arm64 + x86_64)",
            "label": "macOS CLI & Remote Serve (.tar.gz)",
            "notes": "Signed & notarized universal macOS rustata-cli binary plus bundled workbench UI assets.",
        },
        {
            "filename": f"Rustata_{version}_x64_en-US.msi",
            "platform": "windows",
            "arch": "x86_64",
            "label": "Windows Desktop Workbench (.msi)",
            "notes": "Unsigned installer. If Windows says it protected your PC, choose More info, then Run anyway.",
        },
        {
            "filename": f"rustata-cli-{version}-x86_64-pc-windows-msvc.zip",
            "platform": "windows",
            "arch": "x86_64",
            "label": "Windows CLI & Remote Serve (.zip)",
            "notes": "Unsigned rustata.exe plus bundled workbench UI assets.",
        },
        {
            "filename": f"Rustata_{version}_amd64.deb",
            "platform": "linux",
            "arch": "x86_64",
            "label": "Linux Desktop Workbench (.deb)",
            "notes": "Debian/Ubuntu desktop package (requires libwebkit2gtk-4.1).",
        },
        {
            "filename": f"Rustata_{version}_amd64.AppImage",
            "platform": "linux",
            "arch": "x86_64",
            "label": "Linux Desktop Workbench (.AppImage)",
            "notes": "Portable Linux AppImage for desktop workstations.",
        },
        {
            "filename": f"rustata-cli-{version}-x86_64-unknown-linux-gnu.tar.gz",
            "platform": "linux",
            "arch": "x86_64",
            "label": "Linux CLI & Remote Serve (.tar.gz)",
            "notes": "Recommended for Linux/HPC clusters (`rustata run` and `rustata serve`).",
        },
    ]


def update_specs(version: str) -> list[dict]:
    """The package an installed copy replaces itself with, by the names its updater uses."""
    return [
        {
            "filename": f"Rustata_{version}_universal.app.tar.gz",
            "system": "darwin",
            "chips": ["aarch64", "x86_64"],
        },
        {
            "filename": f"Rustata_{version}_x64_en-US.msi",
            "system": "windows",
            "chips": ["x86_64"],
        },
        {
            "filename": f"Rustata_{version}_amd64.AppImage",
            "system": "linux",
            "chips": ["x86_64"],
        },
    ]


def ed25519_verifies(public_key: bytes, message: bytes, signature: bytes) -> bool:
    """Ask the `openssl` program: Python's standard library has no Ed25519."""
    # RFC 8410: the fixed start of an Ed25519 public key file.
    key_file = bytes.fromhex("302a300506032b6570032100") + public_key
    with tempfile.TemporaryDirectory() as folder:
        for name, content in (("key", key_file), ("message", message), ("signature", signature)):
            (Path(folder) / name).write_bytes(content)
        command = "openssl pkeyutl -verify -pubin -keyform DER -inkey key -rawin -in message"
        result = subprocess.run(
            [*command.split(), "-sigfile", "signature"], cwd=folder, capture_output=True, check=False
        )
    said = (result.stdout + result.stderr).decode(errors="replace")
    if result.returncode != 0 and "Signature Verification Failure" not in said:
        # The openssl that comes with macOS (LibreSSL) doesn't know `-rawin`.
        raise SystemExit(f"Checking update signatures needs OpenSSL 3. This openssl said: {said.strip()}")
    return result.returncode == 0


def signature_problem(package: Path, signature: str, pubkey: str, version: str) -> str | None:
    """Why the app would refuse `package`, or None. Key and signature are minisign files in base64."""
    try:
        key = base64.b64decode(base64.b64decode(pubkey).decode().splitlines()[1])
        _, signed_line, comment, seal_line = base64.b64decode(signature).decode().splitlines()[:4]
        signed, seal = base64.b64decode(signed_line), base64.b64decode(seal_line)
    except (ValueError, IndexError):
        return "the signature or the public key can't be read"
    if signed[:2] != b"ED" or len(signed) != 74 or len(key) != 42:
        return "the signature has an unknown format"
    if signed[2:10] != key[2:10]:
        return "it was signed with another key than the one in tauri.conf.json"
    digest = hashlib.blake2b()
    with package.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1024 * 1024), b""):
            digest.update(chunk)
    if not ed25519_verifies(key[10:], digest.digest(), signed[10:]):
        return "the signature doesn't belong to this file"
    trusted = comment.removeprefix("trusted comment: ")
    if not ed25519_verifies(key[10:], signed[10:] + trusted.encode(), seal):
        return "the signed version was changed afterwards"
    if f"version:{version}" not in trusted.split("\t"):
        return f"it was not signed for version {version}"
    return None


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def main() -> int:
    parser = argparse.ArgumentParser(description="Build Rustata release checksums and manifest.")
    parser.add_argument("--tag", required=True, help="Release tag, e.g. v0.2.0-beta.1")
    parser.add_argument("--artifacts-dir", required=True, help="Directory holding normalized artifacts")
    parser.add_argument(
        "--r2-prefix",
        default=None,
        help="R2 key prefix (default: releases/<tag>)",
    )
    parser.add_argument(
        "--allow-partial",
        action="store_true",
        help="Allow missing artifacts (for dry-run/single-OS testing)",
    )
    args = parser.parse_args()

    m = TAG_RE.match(args.tag)
    if not m:
        sys.exit(f"build_release_manifest: invalid tag {args.tag!r}; expected vX.Y.Z or vX.Y.Z-beta.N")
    version = m.group(1)
    r2_prefix = (args.r2_prefix or f"releases/{args.tag}").strip("/")
    artifacts_dir = Path(args.artifacts_dir)
    if not artifacts_dir.is_dir():
        sys.exit(f"build_release_manifest: artifacts directory does not exist: {artifacts_dir}")

    published_at_ms = int(time.time() * 1000)
    entries = []
    missing = []
    checksum_lines = []

    for spec in expected_specs(version):
        fpath = artifacts_dir / spec["filename"]
        if not fpath.is_file():
            missing.append(spec["filename"])
            continue
        size = fpath.stat().st_size
        if size <= 0:
            sys.exit(f"build_release_manifest: artifact is empty (0 bytes): {fpath}")
        digest = sha256_file(fpath)
        checksum_lines.append(f"{digest}  {spec['filename']}\n")
        entries.append(
            {
                "version": version,
                "platform": spec["platform"],
                "arch": spec["arch"],
                "label": spec["label"],
                "filename": spec["filename"],
                "sha256": digest,
                "sizeBytes": size,
                "r2Key": f"{r2_prefix}/{spec['filename']}",
                "notes": spec["notes"],
                "active": True,
                "publishedAt": published_at_ms,
            }
        )

    updates = []
    pubkey = json.loads(TAURI_CONF.read_text(encoding="utf-8"))["plugins"]["updater"]["pubkey"]
    for spec in update_specs(version):
        package = artifacts_dir / spec["filename"]
        signature_file = artifacts_dir / f"{spec['filename']}.sig"
        absent = [path.name for path in (package, signature_file) if not path.is_file()]
        if absent:
            missing.extend(name for name in absent if name not in missing)
            continue
        signature = signature_file.read_text(encoding="utf-8").strip()
        problem = signature_problem(package, signature, pubkey, version)
        if problem:
            sys.exit(f"build_release_manifest: the app would refuse {package.name}: {problem}")
        updates.append(
            {
                **spec,
                "r2Key": f"{r2_prefix}/{spec['filename']}",
                "signature": signature,
                "sha256": sha256_file(package),
                "sizeBytes": package.stat().st_size,
            }
        )

    if missing and not args.allow_partial:
        sys.exit(f"build_release_manifest: missing required artifacts: {', '.join(missing)}")
    if not entries:
        sys.exit("build_release_manifest: found zero matching release artifacts")

    sums_path = artifacts_dir / "SHA256SUMS.txt"
    sums_path.write_text("".join(checksum_lines), encoding="utf-8")

    manifest = {
        "schemaVersion": 1,
        "tag": args.tag,
        "version": version,
        "r2Prefix": r2_prefix,
        "publishedAt": published_at_ms,
        "artifacts": entries,
        "updates": updates,
    }
    manifest_path = artifacts_dir / "release-manifest.json"
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")

    print(
        f"build_release_manifest: wrote {sums_path.name} and {manifest_path.name} "
        f"for {len(entries)} artifact(s) and {len(updates)} update package(s) ({args.tag})"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
