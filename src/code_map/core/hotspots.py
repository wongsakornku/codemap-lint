"""Optional read-only Git change-frequency and diff analysis."""
from __future__ import annotations

import subprocess
from collections import Counter
from pathlib import Path
from typing import Any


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


def _run_git(root: Path, args: list[str]) -> subprocess.CompletedProcess[str] | None:
    try:
        return subprocess.run(
            ["git", "-C", str(root), *args],
            capture_output=True,
            text=True,
            check=False,
        )
    except (OSError, subprocess.SubprocessError):
        return None


def _parse_name_status(output: str) -> list[dict[str, str]]:
    entries: list[dict[str, str]] = []
    for raw in output.splitlines():
        line = raw.rstrip("\r\n")
        if not line:
            continue
        parts = line.split("\t")
        code = parts[0].strip()
        if not code:
            continue
        status = code[0]
        if status in ("R", "C") and len(parts) >= 3:
            old_path = parts[1].replace("\\", "/")
            new_path = parts[2].replace("\\", "/")
            entries.append({"file": new_path, "status": status, "old_file": old_path})
        elif len(parts) >= 2:
            path = parts[1].replace("\\", "/")
            entries.append({"file": path, "status": status})
    return entries


def _parse_porcelain(output: str, prefix: str) -> list[dict[str, str]]:
    entries: list[dict[str, str]] = []
    for raw in output.splitlines():
        line = raw.rstrip("\r\n")
        if len(line) < 4:
            continue
        xy = line[:2]
        path_part = line[3:].replace("\\", "/")
        if xy == "??" or "A" in xy:
            status = "A"
            old_file = ""
        elif "R" in xy and " -> " in path_part:
            old_file, path_part = path_part.split(" -> ", 1)
            status = "R"
        elif "D" in xy:
            status = "D"
            old_file = ""
        else:
            status = "M"
            old_file = ""
        if prefix:
            if not path_part.startswith(prefix):
                continue
            path_part = path_part[len(prefix):]
            if old_file and old_file.startswith(prefix):
                old_file = old_file[len(prefix):]
        if not path_part:
            continue
        entry: dict[str, str] = {"file": path_part, "status": status}
        if old_file:
            entry["old_file"] = old_file
        entries.append(entry)
    return entries


def git_diff_files(root: Path, ref: str = "") -> dict[str, Any]:
    """Return changed files relative to ``root`` via git diff (or error/reason dict)."""
    if ref and ref.startswith("-"):
        return {
            "ref": ref,
            "error": f"invalid git ref: {ref}",
            "reason": "invalid_git_ref",
        }
    inside = _run_git(root, ["rev-parse", "--is-inside-work-tree"])
    if inside is None or inside.returncode != 0 or inside.stdout.strip() != "true":
        return {
            "ref": ref or "HEAD",
            "error": "not a git repository (or git unavailable)",
            "reason": "git_unavailable",
        }
    toplevel_proc = _run_git(root, ["rev-parse", "--show-toplevel"])
    prefix = ""
    if toplevel_proc is not None and toplevel_proc.returncode == 0:
        git_root = Path(toplevel_proc.stdout.strip()).resolve()
        resolved_root = root.resolve()
        if resolved_root != git_root:
            try:
                rel = resolved_root.relative_to(git_root).as_posix()
                if rel and rel != ".":
                    prefix = f"{rel}/"
            except ValueError:
                prefix = ""

    raw_entries: list[dict[str, str]] = []
    if not ref:
        head_proc = _run_git(root, ["rev-parse", "--verify", "HEAD"])
        if head_proc is not None and head_proc.returncode == 0:
            diff_proc = _run_git(root, ["-c", "core.quotepath=false", "diff", "--name-status", "--relative", "HEAD", "--"])
            if diff_proc is None or diff_proc.returncode != 0:
                return {
                    "ref": "HEAD",
                    "error": "invalid git ref: HEAD",
                    "reason": "invalid_git_ref",
                }
            raw_entries.extend(_parse_name_status(diff_proc.stdout))
            untracked_proc = _run_git(root, ["-c", "core.quotepath=false", "ls-files", "--others", "--exclude-standard"])
            if untracked_proc is not None and untracked_proc.returncode == 0:
                seen_paths = {entry["file"] for entry in raw_entries}
                for raw in untracked_proc.stdout.splitlines():
                    path = raw.strip().replace("\\", "/")
                    if path and path not in seen_paths:
                        raw_entries.append({"file": path, "status": "A"})
                        seen_paths.add(path)
        else:
            status_proc = _run_git(root, ["-c", "core.quotepath=false", "status", "--porcelain", "--untracked-files=all"])
            if status_proc is not None and status_proc.returncode == 0:
                raw_entries.extend(_parse_porcelain(status_proc.stdout, prefix))
    else:
        diff_proc = _run_git(root, ["-c", "core.quotepath=false", "diff", "--name-status", "--relative", ref, "--"])
        if diff_proc is None or diff_proc.returncode != 0:
            return {
                "ref": ref,
                "error": f"invalid git ref: {ref}",
                "reason": "invalid_git_ref",
            }
        raw_entries.extend(_parse_name_status(diff_proc.stdout))

    dedup: dict[str, dict[str, str]] = {}
    for entry in raw_entries:
        path = entry["file"]
        if path and path not in dedup:
            dedup[path] = entry
    changed = [dedup[k] for k in sorted(dedup)]
    return {"ref": ref or "HEAD", "files": changed}
