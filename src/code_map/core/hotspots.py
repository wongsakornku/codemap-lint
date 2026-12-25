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
        proc = subprocess.run(
            ["git", "-C", str(root), *args],
            capture_output=True,
            check=False,
        )
    except (OSError, subprocess.SubprocessError):
        return None
    # Text mode translates carriage returns even inside NUL-delimited Git paths.
    return subprocess.CompletedProcess(
        proc.args, proc.returncode,
        proc.stdout.decode("utf-8", errors="surrogateescape"),
        proc.stderr.decode("utf-8", errors="surrogateescape"),
    )


def _parse_name_status(output: str) -> list[dict[str, str]]:
    entries: list[dict[str, str]] = []
    fields = iter(output.split("\0"))
    for code in fields:
        if not code or not (path := next(fields, "")):
            break
        if code[0] in ("R", "C"):
            if not (new_path := next(fields, "")):
                break
            entries.append({"file": new_path, "status": code[0], "old_file": path})
        else:
            entries.append({"file": path, "status": code[0]})
    return entries


def _parse_porcelain(output: str, prefix: str) -> list[dict[str, str]]:
    entries: list[dict[str, str]] = []
    fields = iter(output.split("\0"))
    for line in fields:
        if len(line) < 4:
            continue
        xy = line[:2]
        path_part = line[3:]
        old_file = next(fields, "") if "R" in xy or "C" in xy else ""
        if xy == "??" or "A" in xy:
            status = "A"
        elif old_file:
            status = "R" if "R" in xy else "C"
        elif "D" in xy:
            status = "D"
        else:
            status = "M"
        if prefix:
            if not path_part.startswith(prefix):
                continue
            path_part = path_part[len(prefix):]
            old_file = old_file[len(prefix):] if old_file.startswith(prefix) else ""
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
        git_root = Path(toplevel_proc.stdout.removesuffix("\n")).resolve()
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
            diff_proc = _run_git(root, ["diff", "--name-status", "-z", "--relative", "HEAD", "--"])
            if diff_proc is None or diff_proc.returncode != 0:
                return {
                    "ref": "HEAD",
                    "error": "invalid git ref: HEAD",
                    "reason": "invalid_git_ref",
                }
            raw_entries.extend(_parse_name_status(diff_proc.stdout))
            untracked_proc = _run_git(root, ["ls-files", "-z", "--others", "--exclude-standard"])
            if untracked_proc is not None and untracked_proc.returncode == 0:
                seen_paths = {entry["file"] for entry in raw_entries}
                for path in untracked_proc.stdout.split("\0"):
                    if path and path not in seen_paths:
                        raw_entries.append({"file": path, "status": "A"})
                        seen_paths.add(path)
        else:
            status_proc = _run_git(root, ["status", "--porcelain", "-z", "--untracked-files=all"])
            if status_proc is not None and status_proc.returncode == 0:
                raw_entries.extend(_parse_porcelain(status_proc.stdout, prefix))
    else:
        diff_proc = _run_git(root, ["diff", "--name-status", "-z", "--relative", ref, "--"])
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


def git_previous_text(root: Path, ref: str, path: str) -> str | None:
    """Read a former project-relative file without changing the worktree."""
    proc = _run_git(root, ["show", "--no-textconv", f"{ref}:./{path}"])
    if proc is not None and proc.returncode == 0 and "\0" not in proc.stdout:
        return proc.stdout.encode("utf-8", errors="surrogateescape").decode("utf-8", errors="replace")
    return None
