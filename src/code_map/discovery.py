"""Zero-config project file discovery with pure-Python .gitignore matching."""
from __future__ import annotations

import fnmatch
import os
from pathlib import Path
import re

from code_map.core.models import DiscoveredFiles, ProjectConfig

DEFAULT_IGNORED_DIRS: frozenset[str] = frozenset(
    {
        ".git",
        ".hg",
        ".svn",
        ".venv",
        "venv",
        "env",
        "node_modules",
        "__pycache__",
        ".pytest_cache",
        ".mypy_cache",
        ".ruff_cache",
        ".tox",
        ".nox",
        "dist",
        "build",
        ".next",
        ".nuxt",
        "target",
        "htmlcov",
        ".eggs",
        "graphify-out",
        "coverage",
        ".svelte-kit",
        ".turbo",
        ".parcel-cache",
        "storybook-static",
        ".worktrees",
    }
)

DEFAULT_IGNORED_REL_PREFIXES: tuple[str, ...] = (".claude/worktrees/",)


def is_worktree_rel(path_rel: str) -> bool:
    """Return True if path_rel falls under `.worktrees/` or `.<tool>/worktrees/`."""
    parts = path_rel.replace("\\", "/").split("/")
    if ".worktrees" in parts:
        return True
    return any(
        parts[i].startswith(".") and parts[i + 1] == "worktrees"
        for i in range(len(parts) - 1)
    )

_VENDOR_JS_SUFFIXES = (".min.js", ".production.js", ".bundle.js")
_JS_TS_TEST_RE = re.compile(r"\.(?:test|spec)\.(?:ts|tsx|js|jsx|mjs)$")
_SPRING_CFG_RE = re.compile(r"^application(?:-[\w.-]+)?\.(?:properties|ya?ml)$")
_MINIFIED_CHECK_MIN_BYTES = 16 * 1024
_MINIFIED_LINE_LEN = 2000
_MINIFIED_PROBE_BYTES = 8192


def rel_path(path: str | Path, root: Path) -> str:
    """Return normalized POSIX relative path from root."""
    return os.path.relpath(str(path), str(root)).replace("\\", "/")


def find_project_root(start: Path) -> Path:
    """Walk upward from start looking for .codemap.toml, pyproject.toml, or .git."""
    cur = start.resolve()
    if cur.is_file():
        cur = cur.parent
    for candidate in (cur, *cur.parents):
        if (
            (candidate / ".codemap.toml").is_file()
            or (candidate / "pyproject.toml").is_file()
            or (candidate / ".git").exists()
        ):
            return candidate
    return cur


def _glob_to_regex(pattern: str) -> re.Pattern[str]:
    """Translate a gitignore glob pattern into an anchored regex."""
    i = 0
    n = len(pattern)
    out = ["^"]
    while i < n:
        ch = pattern[i]
        if ch == "*":
            if i + 1 < n and pattern[i + 1] == "*":
                if i + 2 < n and pattern[i + 2] == "/":
                    out.append("(?:.+/)?")
                    i += 3
                    continue
                out.append(".*")
                i += 2
                continue
            out.append("[^/]*")
        elif ch == "?":
            out.append("[^/]")
        elif ch == "[":
            j = pattern.find("]", i + 1)
            if j == -1:
                out.append(re.escape(ch))
            else:
                cls = pattern[i + 1 : j]
                if cls.startswith("!"):
                    cls = "^" + cls[1:]
                out.append(f"[{cls}]")
                i = j
        else:
            out.append(re.escape(ch))
        i += 1
    out.append("$")
    return re.compile("".join(out))


class _IgnoreRule:
    __slots__ = ("negated", "dir_only", "base_rel", "anchored", "regex")

    def __init__(self, raw: str, base_rel: str) -> None:
        line = raw.rstrip("\r\n")
        self.negated = line.startswith("!")
        if self.negated:
            line = line[1:]
        self.dir_only = line.endswith("/")
        if self.dir_only:
            line = line[:-1]
        self.anchored = line.startswith("/") or "/" in line
        if line.startswith("/"):
            line = line[1:]
        self.base_rel = base_rel
        self.regex = _glob_to_regex(line)

    def matches(self, path_rel: str, is_dir: bool) -> bool:
        if self.dir_only and not is_dir:
            return False
        if self.base_rel:
            prefix = self.base_rel + "/"
            if not path_rel.startswith(prefix):
                return False
            sub = path_rel[len(prefix) :]
        else:
            sub = path_rel
        if self.anchored:
            return bool(self.regex.match(sub))
        name = sub.rsplit("/", 1)[-1]
        return bool(self.regex.match(name) or self.regex.match(sub))


class GitIgnoreMatcher:
    """Evaluates root and nested .gitignore rules plus config exclusions."""

    def __init__(self, root: Path, extra_excludes: tuple[str, ...] = ()) -> None:
        self.root = root
        self._rules: list[_IgnoreRule] = []
        self._loaded_dirs: set[str] = set()
        self._extra_excludes = extra_excludes
        self.load_dir(root, "")

    def load_dir(self, dir_path: Path, dir_rel: str) -> None:
        if dir_rel in self._loaded_dirs:
            return
        self._loaded_dirs.add(dir_rel)
        gi = dir_path / ".gitignore"
        if not gi.is_file():
            return
        try:
            lines = gi.read_text(encoding="utf-8", errors="replace").splitlines()
        except OSError:
            return
        for raw in lines:
            stripped = raw.strip()
            if not stripped or stripped.startswith("#"):
                continue
            self._rules.append(_IgnoreRule(raw, dir_rel))

    def is_ignored(self, path_rel: str, is_dir: bool) -> bool:
        parts = path_rel.split("/")
        if any(p in DEFAULT_IGNORED_DIRS or p.endswith(".egg-info") for p in parts):
            return True
        if any(path_rel.startswith(pref) for pref in DEFAULT_IGNORED_REL_PREFIXES):
            return True
        if is_worktree_rel(path_rel):
            return True
        for pat in self._extra_excludes:
            p = pat.rstrip("/")
            if fnmatch.fnmatch(path_rel, p) or fnmatch.fnmatch(path_rel + "/", pat):
                return True
            if is_dir and (path_rel == p or path_rel.startswith(p + "/")):
                return True
            if p.endswith("/**") and path_rel.startswith(p[:-2]):
                return True
        ignored = False
        for rule in self._rules:
            if rule.matches(path_rel, is_dir):
                ignored = not rule.negated
        return ignored


def _is_test_py(rel: str) -> bool:
    parts = rel.split("/")
    name = parts[-1]
    if "tests" in parts[:-1] or "test" in parts[:-1]:
        return True
    return name.startswith("test_") or name.endswith("_test.py")


def _is_test_js_ts(rel: str) -> bool:
    parts = rel.split("/")
    if "__tests__" in parts[:-1]:
        return True
    return bool(_JS_TS_TEST_RE.search(parts[-1]))


def _is_test_java(rel: str, fname: str) -> bool:
    return "/src/test/" in "/" + rel or fname.endswith(
        ("Test.java", "Tests.java", "IT.java", "Test.kt", "Tests.kt", "Spec.kt", "IT.kt")
    )


def _is_vendor_js(rel: str) -> bool:
    norm = "/" + rel
    return "/vendor/" in norm or rel.endswith(_VENDOR_JS_SUFFIXES)


def _is_other_text(rel: str) -> bool:
    name = rel.rsplit("/", 1)[-1]
    if name in ("requirements.txt", ".gitignore", "Dockerfile", "Makefile") or name.startswith(".env."):
        return True
    return rel.endswith((".md", ".sh", ".toml", ".yml", ".yaml", ".txt", ".properties"))


def _is_large_or_minified_bundle(abs_fp: str, fname: str, max_bytes: int) -> bool:
    try:
        size = os.path.getsize(abs_fp)
    except OSError:
        return False
    if max_bytes > 0 and size > max_bytes:
        return True
    if fname.endswith((".js", ".mjs", ".html", ".htm")) and size >= _MINIFIED_CHECK_MIN_BYTES:
        try:
            with open(abs_fp, "rb") as f:
                sample = f.read(_MINIFIED_PROBE_BYTES).decode("utf-8", errors="replace")
        except OSError:
            return False
        if any(len(line) > _MINIFIED_LINE_LEN for line in sample.split("\n")):
            return True
    return False


def discover_files(root: Path, config: ProjectConfig) -> DiscoveredFiles:
    """Walk root respecting .gitignore and classify discovered files."""
    matcher = GitIgnoreMatcher(root, config.exclude)
    out = DiscoveredFiles()

    for cur_root, dirs, files in os.walk(str(root), topdown=True):
        cur_path = Path(cur_root)
        cur_rel = "" if cur_path == root else rel_path(cur_path, root)
        if cur_rel:
            matcher.load_dir(cur_path, cur_rel)

        kept_dirs: list[str] = []
        for d in sorted(dirs):
            d_rel = f"{cur_rel}/{d}" if cur_rel else d
            if not matcher.is_ignored(d_rel, is_dir=True):
                kept_dirs.append(d)
        dirs[:] = kept_dirs

        for fname in sorted(files):
            f_rel = f"{cur_rel}/{fname}" if cur_rel else fname
            if matcher.is_ignored(f_rel, is_dir=False):
                continue
            abs_fp = os.path.join(cur_root, fname)
            if _is_large_or_minified_bundle(abs_fp, fname, config.max_file_bytes):
                continue
            out.all_files.append(abs_fp)

            if fname.endswith(".py"):
                if _is_test_py(f_rel):
                    out.py_test_files.append(abs_fp)
                else:
                    out.py_files.append(abs_fp)
            elif fname.endswith((".html", ".htm", ".jinja", ".jinja2")):
                out.html_files.append(abs_fp)
            elif fname.endswith((".jsp", ".jspx")):
                out.jsp_files.append(abs_fp)
            elif fname.endswith((".ts", ".tsx", ".jsx")):
                if _is_test_js_ts(f_rel):
                    out.ts_test_files.append(abs_fp)
                else:
                    out.ts_files.append(abs_fp)
            elif fname.endswith((".js", ".mjs")):
                if _is_test_js_ts(f_rel):
                    out.ts_test_files.append(abs_fp)
                else:
                    out.js_files.append(abs_fp)
                    if not _is_vendor_js(f_rel):
                        out.js_non_vendor_files.append(abs_fp)
            elif fname.endswith((".java", ".kt")):
                if _is_test_java(f_rel, fname):
                    out.java_test_files.append(abs_fp)
                else:
                    out.java_files.append(abs_fp)
            elif _SPRING_CFG_RE.match(fname):
                out.spring_config_files.append(abs_fp)
            elif fname.endswith(".css"):
                out.css_files.append(abs_fp)
            elif fname in (".env.example", ".env.sample", ".env.template", ".env.local.example"):
                out.env_files.append(abs_fp)
            elif fname.endswith(".sh"):
                out.shell_files.append(abs_fp)

            if fname.endswith(".md") or fname == ".cursorrules":
                out.doc_files.append(abs_fp)
            if _is_other_text(f_rel):
                out.other_files.append(abs_fp)

    return out
