"""Zero-config project file discovery with pure-Python .gitignore matching."""
from __future__ import annotations

import fnmatch
import os
import re
from pathlib import Path

from code_map.core.constants import (
    CONFIG_FILENAME,
    HTML_EXTS,
    JS_EXTS,
    JSP_EXTS,
    JVM_EXTS,
    PYPROJECT_FILENAME,
    ROBOT_EXTS,
    TS_EXTS,
)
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
        ".cache",
        ".vite",
        ".output",
        ".astro",
        "storybook-static",
        ".worktrees",
        ".idea",
        ".gradle",
        ".terraform",
        ".angular",
        ".expo",
        ".yarn",
        ".pnpm-store",
        ".npm",
        ".bun",
        ".hypothesis",
        ".ipynb_checkpoints",
        ".docusaurus",
        "playwright-report",
        "test-results",
        "allure-results",
        "bower_components",
        "Pods",
        "DerivedData",
        ".direnv",
        ".pixi",
        ".conda",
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

_VENDOR_JS_SUFFIXES = (".min.js", ".min.mjs", ".min.cjs", ".production.js", ".bundle.js", ".chunk.js", ".umd.js")
_JS_TS_TEST_RE = re.compile(r"\.(?:test|spec)\.(?:ts|tsx|cts|mts|js|jsx|mjs|cjs)$")
_SPRING_CFG_RE = re.compile(r"^application(?:-[\w.-]+)?\.(?:properties|ya?ml)$")
_ROBOT_HTML_GENERATOR = re.compile(
    r"""<meta\b(?=[^>]*\bname\s*=\s*["']generator["'])[^>]*\bcontent\s*=\s*["']Robot Framework\b""",
    re.I,
)
_ROBOT_XML_GENERATOR = re.compile(r"<robot\b[^>]*\bgenerator=[\"']Robot(?: Framework)?\s", re.I)
_ROBOT_OUTPUT_NAMES = {"log.html", "report.html", "output.xml", "rerun.xml", "rerun2.xml"}
_ROBOT_OUTPUT_MARKERS = {
    ".html": _ROBOT_HTML_GENERATOR,
    ".htm": _ROBOT_HTML_GENERATOR,
    ".xml": _ROBOT_XML_GENERATOR,
}
_SQL_BACKUP_RE = re.compile(
    r"^(?:backup|dump)(?:[_.-].*)?\.sql$"
    r"|.*\.(?:bak|backup|dump)\.sql$"
    r"|.*[_-](?:backup|dump)(?:[_-]\d{4}.*)?\.sql$",
    re.I,
)
_LOCKFILE_NAMES: frozenset[str] = frozenset(
    {
        "pnpm-lock.yaml",
        "yarn.lock",
        "package-lock.json",
        "npm-shrinkwrap.json",
        "uv.lock",
        "poetry.lock",
        "Cargo.lock",
        "Gemfile.lock",
        "composer.lock",
        "Pipfile.lock",
        "bun.lock",
    }
)
_GENERATED_PY_SUFFIXES = ("_pb2.py", "_pb2_grpc.py")
_GENERATED_JS_TS_SUFFIXES = ("_pb.js", "_pb.ts")
_IGNORED_TEMP_SUFFIXES = (".swp", ".swo", ".orig", ".bak", ".tmp", ".js.map", ".css.map")
_MINIFIED_CHECK_MIN_BYTES = 16 * 1024
_MINIFIED_LINE_LEN = 2000
_MINIFIED_PROBE_BYTES = 8192


def rel_path(path: str | Path, root: Path) -> str:
    """Return normalized POSIX relative path from root."""
    s = path if isinstance(path, str) else str(path)
    rs = str(root)
    prefix = rs if rs.endswith(os.sep) else rs + os.sep
    if s.startswith(prefix):
        rel = s[len(prefix):]
        if ".." not in rel and "//" not in rel:
            return rel if os.sep == "/" else rel.replace("\\", "/")
    return os.path.relpath(s, rs).replace("\\", "/")


def has_project_marker(path: Path) -> bool:
    """Return True if path directly contains .codemap.toml, pyproject.toml, or .git."""
    return (
        (path / CONFIG_FILENAME).is_file()
        or (path / PYPROJECT_FILENAME).is_file()
        or (path / ".git").exists()
    )


def unsafe_auto_root_reason(root: Path) -> str | None:
    """Return a refusal reason if root is a markerless home, users, or filesystem root."""
    if has_project_marker(root):
        return None
    resolved = root.resolve()
    if resolved == resolved.parent:
        return "filesystem root"
    try:
        home = Path.home().resolve()
    except RuntimeError:
        home = None
    if home is not None:
        if resolved == home:
            return "home directory"
        if resolved == home.parent:
            return "users root directory"
    return None


def find_project_root(start: Path) -> Path:
    """Walk upward from start looking for .codemap.toml, pyproject.toml, or .git."""
    cur = start.resolve()
    if cur.is_file():
        cur = cur.parent
    for candidate in (cur, *cur.parents):
        if has_project_marker(candidate):
            return candidate
    return cur


def find_nested_git_repos(root: Path) -> list[str]:
    """Return child git repo names when root has no project markers but holds 2+ git repos."""
    if has_project_marker(root):
        return []
    repos: list[str] = []
    try:
        with os.scandir(root) as it:
            for entry in it:
                if entry.name in DEFAULT_IGNORED_DIRS or entry.name.startswith("."):
                    continue
                if not entry.is_dir(follow_symlinks=False):
                    continue
                if (Path(entry.path) / ".git").exists():
                    repos.append(entry.name)
    except OSError:
        return []
    repos.sort()
    return repos if len(repos) >= 2 else []


def _glob_pattern(pattern: str) -> str:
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
    return "".join(out)


def _glob_to_regex(pattern: str) -> re.Pattern[str]:
    return re.compile(_glob_pattern(pattern))


class _IgnoreRule:
    __slots__ = ("negated", "dir_only", "base_rel", "anchored", "regex")

    def __init__(self, base_rel: str, negated: bool, dir_only: bool, anchored: bool, patterns: list[str]) -> None:
        self.base_rel = base_rel
        self.negated = negated
        self.dir_only = dir_only
        self.anchored = anchored
        self.regex = re.compile("|".join(patterns))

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


def _git_info_exclude_path(root: Path | str) -> str | None:
    """Resolve $GIT_DIR/info/exclude for regular repos and linked git worktrees."""
    root_path = Path(root)
    git_entry = root_path / ".git"
    try:
        if git_entry.is_dir():
            return str(git_entry / "info" / "exclude")
        if not git_entry.is_file():
            return None
        lines = git_entry.read_text(encoding="utf-8", errors="replace").splitlines()
    except OSError:
        return None
    raw_gitdir = ""
    for line in lines:
        stripped = line.strip()
        if stripped:
            if stripped.startswith("gitdir:"):
                raw_gitdir = stripped.partition(":")[2].strip()
            break
    if not raw_gitdir:
        return None
    git_dir = Path(raw_gitdir)
    if not git_dir.is_absolute():
        git_dir = (root_path / git_dir).resolve()
    common_file = git_dir / "commondir"
    try:
        if common_file.is_file():
            common_rel = common_file.read_text(encoding="utf-8", errors="replace").strip()
            if common_rel:
                common_path = Path(common_rel)
                base_git_dir = common_path if common_path.is_absolute() else (git_dir / common_path).resolve()
            else:
                base_git_dir = git_dir
        else:
            base_git_dir = git_dir
    except OSError:
        return None
    return str(base_git_dir / "info" / "exclude")


class GitIgnoreMatcher:
    """Evaluates root and nested .gitignore rules plus config exclusions."""

    def __init__(self, root: Path, extra_excludes: tuple[str, ...] = ()) -> None:
        self.root = root
        self._rules: list[_IgnoreRule] = []
        self._rules_by_dir: dict[str, list[_IgnoreRule]] = {}
        self._parsed_excludes: list[tuple[str, str]] = [(pat, pat.rstrip("/")) for pat in extra_excludes]
        self.load_dir(root, "")

    @staticmethod
    def _read_ignore_file(path: str, base_rel: str) -> list[_IgnoreRule]:
        if not os.path.isfile(path):
            return []
        try:
            with open(path, "r", encoding="utf-8", errors="replace") as f:
                lines = f.read().splitlines()
        except OSError:
            return []
        # Within a run of the same polarity the order cannot change the result.
        # Keep negation boundaries and matching scopes separate.
        groups: list[dict[tuple[bool, bool, bool], list[str]]] = []
        previous = None
        for raw in lines:
            stripped = raw.strip()
            if not stripped or stripped.startswith("#"):
                continue
            negated = raw.startswith("!")
            if negated != previous:
                groups.append({})
                previous = negated
            line = raw.removeprefix("!")
            dir_only = line.endswith("/")
            line = line.removesuffix("/")
            key = (negated, dir_only, "/" in line)
            groups[-1].setdefault(key, []).append(_glob_pattern(line.removeprefix("/")))
        return [_IgnoreRule(base_rel, *key, patterns) for group in groups for key, patterns in group.items()]

    def load_dir(self, dir_path: Path | str, dir_rel: str) -> list[_IgnoreRule]:
        cached = self._rules_by_dir.get(dir_rel)
        if cached is not None:
            return cached
        local_rules: list[_IgnoreRule] = []
        if not dir_rel:
            exclude_path = _git_info_exclude_path(dir_path)
            if exclude_path:
                local_rules.extend(self._read_ignore_file(exclude_path, dir_rel))
        local_rules.extend(self._read_ignore_file(os.path.join(str(dir_path), ".gitignore"), dir_rel))
        self._rules_by_dir[dir_rel] = local_rules
        if local_rules:
            self._rules.extend(local_rules)
        return local_rules

    def is_ignored(
        self,
        path_rel: str,
        is_dir: bool,
        *,
        active_rules: list[_IgnoreRule] | None = None,
        skip_ancestor_checks: bool = False,
    ) -> bool:
        if not skip_ancestor_checks:
            parts = path_rel.split("/")
            if any(p in DEFAULT_IGNORED_DIRS or p.endswith(".egg-info") for p in parts):
                return True
            if any(path_rel.startswith(pref) for pref in DEFAULT_IGNORED_REL_PREFIXES):
                return True
            if is_worktree_rel(path_rel):
                return True
        if self.is_excluded(path_rel, is_dir):
            return True
        rules = self._rules if active_rules is None else active_rules
        for rule in reversed(rules):
            if rule.matches(path_rel, is_dir):
                return not rule.negated
        return False

    def is_excluded(self, path_rel: str, is_dir: bool) -> bool:
        for pat, p in self._parsed_excludes:
            if fnmatch.fnmatch(path_rel, p) or fnmatch.fnmatch(path_rel + "/", pat):
                return True
            if is_dir and (path_rel == p or path_rel.startswith(p + "/")):
                return True
            if p.endswith("/**") and (path_rel == p[:-3] or path_rel.startswith(p[:-2])):
                return True
        return False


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
    return (
        "/vendor/" in norm
        or "/third_party/" in norm
        or "/third-party/" in norm
        or rel.endswith(_VENDOR_JS_SUFFIXES)
    )


def _is_test_rust(rel: str, name: str) -> bool:
    return (
        rel.startswith("tests/")
        or "/tests/" in rel
        or name.endswith("_test.rs")
        or name.endswith("_tests.rs")
    )


def _is_other_text(rel: str) -> bool:
    name = rel.rsplit("/", 1)[-1]
    if name in _LOCKFILE_NAMES:
        return False
    if name in ("requirements.txt", ".gitignore", "Dockerfile", "Makefile") or name.startswith(".env."):
        return True
    if rel.endswith(".sql") and _SQL_BACKUP_RE.match(name):
        return False
    if name.endswith(".min.json"):
        return False
    return rel.endswith((".md", ".sh", ".toml", ".yml", ".yaml", ".txt", ".properties", ".sql", ".json"))


def _is_large_or_minified_bundle(
    abs_fp: str,
    fname: str,
    max_bytes: int,
    *,
    size: int | None = None,
) -> bool:
    if size is None:
        try:
            size = os.path.getsize(abs_fp)
        except OSError:
            return False
    if max_bytes > 0 and size > max_bytes:
        return True
    if fname.endswith((*JS_EXTS, ".html", ".htm", ".css", ".json")) and size >= _MINIFIED_CHECK_MIN_BYTES:
        try:
            with open(abs_fp, "rb") as f:
                sample = f.read(_MINIFIED_PROBE_BYTES).decode("utf-8", errors="replace")
        except OSError:
            return False
        if any(len(line) > _MINIFIED_LINE_LEN for line in sample.split("\n")):
            return True
    return False


def is_robot_artifact(fp: str | Path) -> bool:
    """Identify generated Robot output from a bounded header probe."""
    marker = _ROBOT_OUTPUT_MARKERS.get(os.path.splitext(fp)[1].lower())
    if marker is None:
        return False
    try:
        with open(fp, "rb") as f:
            head = f.read(_MINIFIED_PROBE_BYTES).decode("utf-8", errors="replace")
    except OSError:
        return False
    return marker.search(head) is not None


def discover_files(root: Path, config: ProjectConfig) -> DiscoveredFiles:
    """Walk root via os.scandir respecting scoped .gitignore rules and classify discovered files."""
    matcher = GitIgnoreMatcher(root, config.exclude)
    out = DiscoveredFiles()
    max_bytes = config.max_file_bytes
    root_rules = list(matcher.load_dir(root, ""))

    def _walk(dir_path: str, cur_rel: str, active_rules: list[_IgnoreRule]) -> None:
        if cur_rel:
            local = matcher.load_dir(dir_path, cur_rel)
            if local:
                active_rules = active_rules + local

        try:
            with os.scandir(dir_path) as it:
                entries = sorted(it, key=lambda e: e.name)
        except OSError:
            return

        sub_dirs: list[tuple[str, str]] = []
        for entry in entries:
            name = entry.name
            try:
                is_dir = entry.is_dir(follow_symlinks=False)
            except OSError:
                continue

            rel = f"{cur_rel}/{name}" if cur_rel else name
            if is_dir:
                if name in DEFAULT_IGNORED_DIRS or name.endswith(".egg-info"):
                    continue
                if any(rel.startswith(pref) for pref in DEFAULT_IGNORED_REL_PREFIXES) or is_worktree_rel(rel):
                    continue
                if matcher.is_ignored(rel, is_dir=True, active_rules=active_rules, skip_ancestor_checks=True):
                    continue
                sub_dirs.append((entry.path, rel))
                continue

            try:
                is_file = entry.is_file(follow_symlinks=False)
            except OSError:
                continue
            if not is_file or name == ".git":
                continue
            if matcher.is_ignored(rel, is_dir=False, active_rules=active_rules, skip_ancestor_checks=True):
                # Spring services often gitignore application*.yml while @Value still names those keys.
                if not _SPRING_CFG_RE.match(name) or matcher.is_excluded(rel, is_dir=False):
                    continue
            if name.endswith(_IGNORED_TEMP_SUFFIXES) or name.endswith("~"):
                continue
            abs_fp = entry.path
            if name.lower() in _ROBOT_OUTPUT_NAMES and is_robot_artifact(abs_fp):
                continue
            try:
                fsize = entry.stat(follow_symlinks=False).st_size
            except OSError:
                fsize = None
            if _is_large_or_minified_bundle(abs_fp, name, max_bytes, size=fsize):
                if max_bytes > 0 and fsize is not None and fsize > max_bytes:
                    out.skipped_oversized.append(rel)
                continue
            out.all_files.append(abs_fp)

            if name.endswith(".py"):
                if name.endswith(_GENERATED_PY_SUFFIXES):
                    continue
                if _is_test_py(rel):
                    out.py_test_files.append(abs_fp)
                else:
                    out.py_files.append(abs_fp)
            elif name.endswith(ROBOT_EXTS):
                out.robot_files.append(abs_fp)
            elif name.endswith((*HTML_EXTS, ".vue")):
                out.html_files.append(abs_fp)
            elif name.endswith(JSP_EXTS):
                out.jsp_files.append(abs_fp)
            elif name.endswith(TS_EXTS):
                if name.endswith(_GENERATED_JS_TS_SUFFIXES):
                    continue
                if _is_test_js_ts(rel):
                    out.ts_test_files.append(abs_fp)
                else:
                    out.ts_files.append(abs_fp)
            elif name.endswith(JS_EXTS):
                if name.endswith(_GENERATED_JS_TS_SUFFIXES):
                    continue
                if _is_test_js_ts(rel):
                    out.ts_test_files.append(abs_fp)
                else:
                    out.js_files.append(abs_fp)
                    if not _is_vendor_js(rel):
                        out.js_non_vendor_files.append(abs_fp)
            elif name.endswith(".go"):
                if "/vendor/" in "/" + rel or name.endswith(("_templ.go", ".pb.go")):
                    continue
                if name.endswith("_test.go"):
                    out.go_test_files.append(abs_fp)
                else:
                    out.go_files.append(abs_fp)
            elif name.endswith(".rs"):
                if _is_test_rust(rel, name):
                    out.rust_test_files.append(abs_fp)
                else:
                    out.rust_files.append(abs_fp)
            elif name.endswith(JVM_EXTS):
                if _is_test_java(rel, name):
                    out.java_test_files.append(abs_fp)
                else:
                    out.java_files.append(abs_fp)
            elif _SPRING_CFG_RE.match(name):
                out.spring_config_files.append(abs_fp)
            elif name.endswith(".css") and not name.endswith(".min.css"):
                out.css_files.append(abs_fp)
            elif name in (".env.example", ".env.sample", ".env.template", ".env.local.example"):
                out.env_files.append(abs_fp)
            elif name.endswith(".sh"):
                out.shell_files.append(abs_fp)

            if name.endswith(".md") or name == ".cursorrules":
                out.doc_files.append(abs_fp)
            if _is_other_text(rel):
                out.other_files.append(abs_fp)

        for sub_path, sub_rel in sub_dirs:
            _walk(sub_path, sub_rel, active_rules)

    _walk(str(root), "", root_rules)
    return out
