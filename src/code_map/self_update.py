"""Reinstall the pipx copy of codemap-lint that is currently running."""
from __future__ import annotations

import json
import shutil
import subprocess
import sys
from dataclasses import dataclass
from importlib.metadata import PackageNotFoundError, distribution
from pathlib import Path
from urllib.parse import urlparse
from urllib.request import url2pathname


@dataclass(frozen=True)
class UpdatePlan:
    """A pipx command to run, or a finished result when ``argv`` is empty."""

    argv: tuple[str, ...]
    message: str
    code: int


def in_pipx_venv(prefix: Path) -> bool:
    parts = prefix.parts
    return ("pipx" in parts and "venvs" in parts) or (prefix / "pipx_metadata.json").is_file()


def _direct_url_data(direct_url_json: str | None) -> dict[str, object] | None:
    if not direct_url_json:
        return None
    try:
        data = json.loads(direct_url_json)
    except json.JSONDecodeError:
        return None
    return data if isinstance(data, dict) else None


def local_install_path(direct_url_json: str | None) -> Path | None:
    """Return the local directory or file recorded in ``direct_url.json``."""
    data = _direct_url_data(direct_url_json)
    if data is None:
        return None
    url = data.get("url")
    if not isinstance(url, str) or not url.startswith("file:"):
        return None
    return Path(url2pathname(urlparse(url).path))


def _editable(direct_url_json: str | None) -> bool:
    data = _direct_url_data(direct_url_json)
    if data is None:
        return False
    info = data.get("dir_info")
    return isinstance(info, dict) and bool(info.get("editable"))


def plan_update(prefix: Path, direct_url_json: str | None, pipx: str | None) -> UpdatePlan:
    """Decide how to refresh this install. ``code`` applies when there is no command."""
    if not in_pipx_venv(prefix):
        return UpdatePlan((), f"codemap-lint update refreshes a pipx install. This copy's prefix is {prefix}.", 2)
    if pipx is None:
        return UpdatePlan((), "codemap-lint update needs the pipx executable on PATH.", 2)
    if _editable(direct_url_json):
        path = local_install_path(direct_url_json)
        where = str(path) if path else "its checkout"
        return UpdatePlan((), f"editable install at {where}. This checkout is the running command.", 0)
    path = local_install_path(direct_url_json)
    if path is not None:
        if not path.is_dir():
            return UpdatePlan((), f"install path is missing: {path}", 2)
        return UpdatePlan((pipx, "install", "--force", str(path)), f"reinstalling from {path}", 0)
    return UpdatePlan((pipx, "upgrade", prefix.name), f"upgrading pipx package {prefix.name}", 0)


def read_direct_url() -> str | None:
    try:
        dist = distribution("codemap-lint")
    except PackageNotFoundError:
        return None
    return dist.read_text("direct_url.json")


def run_self_update() -> int:
    plan = plan_update(Path(sys.prefix), read_direct_url(), shutil.which("pipx"))
    stream = sys.stdout if plan.code == 0 else sys.stderr
    print(f"codemap-lint: {plan.message}", file=stream)
    if not plan.argv:
        return plan.code
    try:
        return subprocess.run(plan.argv).returncode
    except OSError as exc:
        print(f"codemap-lint: could not run pipx: {exc}", file=sys.stderr)
        return 2
