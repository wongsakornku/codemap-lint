#!/usr/bin/env python3
"""Generate platform-specific npm packages for codemap-lint (no postinstall script)."""

from __future__ import annotations

import argparse
import json
import shutil
import stat
from pathlib import Path

PLATFORM_SPECS: list[dict[str, object]] = [
    {
        "pkg": "@codemap-lint/linux-x64",
        "dir": "linux-x64",
        "os": ["linux"],
        "cpu": ["x64"],
        "target": "x86_64-unknown-linux-musl",
        "binary": "codemap-lint",
    },
    {
        "pkg": "@codemap-lint/linux-arm64",
        "dir": "linux-arm64",
        "os": ["linux"],
        "cpu": ["arm64"],
        "target": "aarch64-unknown-linux-musl",
        "binary": "codemap-lint",
    },
    {
        "pkg": "@codemap-lint/darwin-x64",
        "dir": "darwin-x64",
        "os": ["darwin"],
        "cpu": ["x64"],
        "target": "x86_64-apple-darwin",
        "binary": "codemap-lint",
    },
    {
        "pkg": "@codemap-lint/darwin-arm64",
        "dir": "darwin-arm64",
        "os": ["darwin"],
        "cpu": ["arm64"],
        "target": "aarch64-apple-darwin",
        "binary": "codemap-lint",
    },
    {
        "pkg": "@codemap-lint/win32-x64",
        "dir": "win32-x64",
        "os": ["win32"],
        "cpu": ["x64"],
        "target": "x86_64-pc-windows-msvc",
        "binary": "codemap-lint.exe",
    },
]


def build_platform_package(
    spec: dict[str, object], version: str, out_dir: Path, artifacts_dir: Path | None
) -> Path:
    pkg_dir = out_dir / str(spec["dir"])
    bin_dir = pkg_dir / "bin"
    bin_dir.mkdir(parents=True, exist_ok=True)

    binary_name = str(spec["binary"])
    manifest = {
        "name": spec["pkg"],
        "version": version,
        "description": f"Prebuilt codemap-lint binary for {spec['target']}",
        "license": "MIT",
        "repository": {
            "type": "git",
            "url": "https://github.com/wongsakornku/codemap-lint.git",
        },
        "os": spec["os"],
        "cpu": spec["cpu"],
        "files": [f"bin/{binary_name}"],
        "preferUnplugged": True,
    }
    (pkg_dir / "package.json").write_text(
        json.dumps(manifest, indent=2) + "\n", encoding="utf-8"
    )

    if artifacts_dir is not None:
        src = artifacts_dir / str(spec["target"]) / binary_name
        if not src.is_file():
            raise FileNotFoundError(f"Expected binary not found: {src}")
        dst = bin_dir / binary_name
        shutil.copy2(src, dst)
        if not binary_name.endswith(".exe"):
            dst.chmod(dst.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)

    return pkg_dir


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", default="0.2.1", help="Package version")
    parser.add_argument(
        "--artifacts-dir",
        type=Path,
        default=None,
        help="Optional directory containing <target>/<binary> files to copy",
    )
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=Path("npm/platforms"),
        help="Output directory for generated platform packages",
    )
    args = parser.parse_args()

    for spec in PLATFORM_SPECS:
        pkg_dir = build_platform_package(spec, args.version, args.out_dir, args.artifacts_dir)
        print(f"Generated {pkg_dir}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
