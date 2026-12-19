"""Optional read-only Git change-frequency analysis."""
from __future__ import annotations

import subprocess
from collections import Counter
from pathlib import Path


def git_change_counts(root: Path, *, since_days: int = 90) -> dict[str, int]:
    """Return commit counts per project-relative POSIX path over the last ``since_days`` days."""
    try:
        proc = subprocess.run(
            [
                "git",
                "-C",
                str(root),
                "log",
                f"--since={since_days}.days.ago",
                "--name-only",
                "--pretty=format:",
            ],
            capture_output=True,
            text=True,
            check=False,
        )
    except (OSError, subprocess.SubprocessError):
        return {}
    if proc.returncode != 0:
        return {}
    counts: Counter[str] = Counter()
    for raw in proc.stdout.splitlines():
        rel = raw.strip().replace("\\", "/")
        if rel:
            counts[rel] += 1
    return dict(counts)
