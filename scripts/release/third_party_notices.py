#!/usr/bin/env python3
"""Collect the licences of everything inside a Rustata release.

    python3 scripts/release/third_party_notices.py --target x86_64-unknown-linux-gnu [--target ...]

Writes `target/licenses/`: Rustata's own two licences and `THIRD_PARTY_NOTICES.txt`, which holds the
licence of every Rust crate compiled into the command line or the desktop app for these targets, of
every npm package in the workbench (`npm ci` must have run in `ui/`), and of code this repository
adapted from others. The release puts the folder into every installer and archive.

Stops when a package names no licence at all, so nothing ships without one unnoticed.
"""

from __future__ import annotations

import argparse
import json
import re
import shutil
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MANIFESTS = {"rustata-cli": ROOT / "Cargo.toml", "rustata-app": ROOT / "crates/rustata-app/Cargo.toml"}
LICENCE_FILE = re.compile(r"(?i)^(licen[cs]e|copying|notice|unlicense|copyright)")
# Code in this repository that follows someone else's: what, and the file with the terms.
ADAPTED = [
    (
        "LAPACK (parts of crates/rustata-mata/src/eigen.rs and linalg.rs follow its routines)",
        ROOT / "crates/rustata-mata/LICENSE-LAPACK",
    ),
    (
        "Arm Optimized Routines and fdlibm (crates/rustata-mata/src/vmath.rs)",
        ROOT / "crates/rustata-mata/LICENSE-VMATH",
    ),
]


def crates(program: str, manifest: Path, target: str) -> dict[str, dict]:
    """The packages `program` links for `target`, itself and the workspace's own crates left out."""
    command = ["cargo", "metadata", "--format-version", "1", "--locked"]
    command += ["--filter-platform", target, "--manifest-path", str(manifest)]
    done = subprocess.run(command, check=True, capture_output=True, text=True, encoding="utf-8")
    metadata = json.loads(done.stdout)
    packages = {package["id"]: package for package in metadata["packages"]}
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    todo = [id for id, package in packages.items() if package["name"] == program]
    seen = set(todo)
    while todo:
        for dependency in nodes[todo.pop()]["deps"]:
            linked = any(kind["kind"] is None for kind in dependency["dep_kinds"])
            if linked and dependency["pkg"] not in seen:
                seen.add(dependency["pkg"])
                todo.append(dependency["pkg"])
    ours = re.compile(r"^rustata-|^rayon-wasm$")
    return {id: packages[id] for id in seen if not ours.match(packages[id]["name"])}


def licence_texts(folder: Path) -> list[str]:
    """The licence files at the top of a package, or in its LICENSES folder."""
    places = [folder, *(folder / name for name in ("LICENSES", "licenses") if (folder / name).is_dir())]
    files = sorted(
        {file for place in places for file in place.iterdir() if file.is_file()
         and (LICENCE_FILE.match(file.name) or place != folder)}
    )
    texts = [file.read_text(encoding="utf-8", errors="replace").strip() for file in files]
    return [text.replace("\r\n", "\n") for text in texts if text]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    parser.add_argument("--target", action="append", required=True, help="Rust target of the release")
    parser.add_argument("--out", type=Path, default=ROOT / "target/licenses")
    args = parser.parse_args()

    found: dict[str, tuple[str, str, list[str]]] = {}
    for target in args.target:
        for program, manifest in MANIFESTS.items():
            for package in crates(program, manifest, target).values():
                name = f"{package['name']} {package['version']}"
                where = package["repository"] or package["homepage"] or ""
                terms = package["license"] or (package["license_file"] and "see its licence file") or ""
                found[name] = (terms, where, licence_texts(Path(package["manifest_path"]).parent))

    lock = json.loads((ROOT / "ui/package-lock.json").read_text(encoding="utf-8"))
    for path, entry in lock["packages"].items():
        folder = ROOT / "ui" / path
        if not path or entry.get("dev") or (entry.get("optional") and not folder.is_dir()):
            continue
        if not folder.is_dir():
            sys.exit(f"{path} is not installed. Run `npm ci` in ui/ first.")
        package = json.loads((folder / "package.json").read_text(encoding="utf-8"))
        repository = package.get("repository") or ""
        where = repository.get("url", "") if isinstance(repository, dict) else repository
        found[f"{package['name']} {package['version']} (npm)"] = (
            str(entry.get("license") or package.get("license") or ""), where, licence_texts(folder),
        )

    unknown = sorted(name for name, (terms, _, texts) in found.items() if not terms and not texts)
    if unknown:
        sys.exit("No licence known for: " + ", ".join(unknown))

    by_text: dict[str, list[str]] = defaultdict(list)
    without = []
    for name, (terms, where, texts) in sorted(found.items(), key=lambda item: item[0].lower()):
        line = f"{name}: {terms}" + (f" ({where})" if where else "")
        for text in texts:
            by_text[text].append(line)
        if not texts:
            without.append(line)

    rule = "=" * 80
    parts = [
        "Rustata is available under the MIT licence or the Apache licence 2.0, at your choice:\n"
        "see LICENSE-MIT and LICENSE-APACHE. It contains the work of others, under these terms.",
    ]
    for what, file in ADAPTED:
        parts.append(f"{rule}\n{what}\n{rule}\n\n{file.read_text(encoding='utf-8').strip()}")
    if without:
        parts.append(
            f"{rule}\nThese packages name their licence without carrying its text. The texts of the MIT\n"
            f"and Apache licences are in the files beside this one.\n{rule}\n\n" + "\n".join(without)
        )
    for text, names in sorted(by_text.items(), key=lambda item: item[1][0].lower()):
        parts.append(f"{rule}\n" + "\n".join(names) + f"\n{rule}\n\n{text}")

    args.out.mkdir(parents=True, exist_ok=True)
    for name in ("LICENSE-MIT", "LICENSE-APACHE"):
        shutil.copyfile(ROOT / name, args.out / name)
    notices = args.out / "THIRD_PARTY_NOTICES.txt"
    notices.write_text("\n\n\n".join(parts) + "\n", encoding="utf-8", newline="\n")
    size = notices.stat().st_size / 1e6
    print(f"{notices}: {len(found)} packages, {len(without)} without a text, {size:.1f} MB")
    return 0


if __name__ == "__main__":
    sys.exit(main())
