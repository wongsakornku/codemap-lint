"""Thin Python shim locating the native ``codemap-lint`` binary."""
from __future__ import annotations

import os
import shutil
import sys
import sysconfig

__version__ = "0.2.0"

__all__ = ["__version__", "find_codemap_lint_bin"]


def find_codemap_lint_bin() -> str:
    """Return the path to the installed ``codemap-lint`` executable."""
    env_bin = os.environ.get("CODEMAP_LINT_BIN")
    if env_bin and os.path.isfile(env_bin):
        return env_bin

    bin_name = "codemap-lint.exe" if sys.platform == "win32" else "codemap-lint"

    candidates: list[str] = []
    scripts_dir = sysconfig.get_path("scripts")
    if scripts_dir:
        candidates.append(scripts_dir)

    if sys.executable:
        candidates.append(os.path.dirname(sys.executable))

    try:
        user_scheme = sysconfig.get_preferred_scheme("user")
        user_scripts = sysconfig.get_path("scripts", user_scheme)
        if user_scripts:
            candidates.append(user_scripts)
    except Exception:
        pass

    schemes = set(sysconfig.get_scheme_names())
    for scheme in ("posix_user", "nt_user", "osx_framework_user"):
        if scheme in schemes:
            scheme_scripts = sysconfig.get_path("scripts", scheme)
            if scheme_scripts:
                candidates.append(scheme_scripts)

    seen: set[str] = set()
    for directory in candidates:
        if directory in seen:
            continue
        seen.add(directory)
        candidate = os.path.join(directory, bin_name)
        if os.path.isfile(candidate):
            return candidate

    found = shutil.which("codemap-lint")
    if found:
        return found

    raise FileNotFoundError(
        "Could not find the codemap-lint binary. "
        "Reinstall codemap-lint or ensure its scripts directory is on PATH."
    )
