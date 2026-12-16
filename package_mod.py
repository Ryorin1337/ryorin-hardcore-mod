#!/usr/bin/env python3
"""Package Ryorin's Hardcore Mod for BRMLNeo / Nexus Mods using POSIX forward slashes.

Important: Do NOT use PowerShell Compress-Archive on Windows, because it writes backslash
zip entries that Godot 4.1's ProjectSettings.load_resource_pack() cannot read reliably.
"""

import argparse
import hashlib
import json
import os
import shutil
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent
BIN_SRC = ROOT / "target" / "release" / "ryorin-hardcore-solver.exe"
MOD_DIR = ROOT / "mods-unpacked" / "Ryorin-HardcoreMod"
MANIFEST_PATH = MOD_DIR / "manifest.json"
BIN_DST = MOD_DIR / "bin" / "ryorin_hardcore_solver.exe"


def resolve_version(cli_version: str | None) -> str:
    if cli_version:
        ver = cli_version.strip().lstrip("vV")
        if ver:
            return ver
    manifest = json.loads(MANIFEST_PATH.read_text(encoding="utf-8"))
    return str(manifest.get("version_number", "0.1.0")).strip().lstrip("vV")


def main() -> None:
    parser = argparse.ArgumentParser(description="Package Ryorin's Hardcore Mod for BRMLNeo.")
    parser.add_argument("--version", default=None, help="Override version string (e.g. 0.1.0 or v0.1.0)")
    args = parser.parse_args()

    if not BIN_SRC.exists():
        raise SystemExit(f"Missing release binary: {BIN_SRC}. Run `cargo build --release` first.")

    version = resolve_version(args.version)
    dist_zip = ROOT / "dist" / f"Ryorin-HardcoreMod-v{version}.zip"

    BIN_DST.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(BIN_SRC, BIN_DST)

    dist_zip.parent.mkdir(parents=True, exist_ok=True)
    if dist_zip.exists():
        dist_zip.unlink()

    src_root = ROOT / "mods-unpacked"
    with zipfile.ZipFile(dist_zip, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as zf:
        for dirpath, _, filenames in os.walk(src_root):
            for fname in sorted(filenames):
                full_path = Path(dirpath) / fname
                arcname = full_path.relative_to(ROOT).as_posix()
                if full_path == MANIFEST_PATH:
                    manifest = json.loads(full_path.read_text(encoding="utf-8"))
                    manifest["version_number"] = version
                    zf.writestr(arcname, json.dumps(manifest, indent="\t") + "\n")
                else:
                    zf.write(full_path, arcname)

    sha256 = hashlib.sha256(dist_zip.read_bytes()).hexdigest().upper()
    print(f"Packaged: {dist_zip} ({dist_zip.stat().st_size:,} bytes)")
    print(f"Version : {version}")
    print(f"SHA-256 : {sha256}")


if __name__ == "__main__":
    main()
