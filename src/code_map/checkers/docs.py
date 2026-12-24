"""Documentation drift checker (--check-docs) for AGENTS.md, CLAUDE.md, skills, and docs."""
from __future__ import annotations

import fnmatch
import glob
import os
import re
from collections import defaultdict
from pathlib import Path
from typing import Any

from code_map.core.cache import FileCache
from code_map.core.models import DiscoveredFiles, LayerFacts, ProjectConfig
from code_map.discovery import (
    DEFAULT_IGNORED_DIRS,
    DEFAULT_IGNORED_REL_PREFIXES,
    GitIgnoreMatcher,
    _glob_to_regex,
    is_worktree_rel,
    rel_path,
)
from code_map.frameworks.common import RouteMatcher, normalize_api_path, route_match_key

_DOC_TICK_PAT = re.compile(r"`([^`\n]+)`")
_DOC_EXTRA_SOURCE_EXT = (".dart", ".robot", ".resource")
_DOC_PATH_EXT = (
    ".py", ".js", ".mjs", ".ts", ".tsx", ".vue", ".html", ".htm", ".css", ".md", ".sh",
    ".toml", ".txt", ".json", ".yml", ".yaml", ".properties", ".go", ".gohtml", ".tmpl", ".templ",
) + _DOC_EXTRA_SOURCE_EXT
_DOC_PLACEHOLDERS = frozenset({"id", "dom_id", "x", "fn", "key", "name", "query", "file", "path"})
_DOC_SKIP_WORDS = frozenset({"true", "false", "none", "null", "and", "or", "not", "all"})
_DOC_BUILTINS = frozenset({
    "toISOString", "toJSON", "toString", "valueOf", "hasOwnProperty",
    "stringify", "parseInt", "parseFloat", "encodeURIComponent", "decodeURIComponent",
    "addEventListener", "removeEventListener", "querySelector", "querySelectorAll",
    "getElementById", "getElementsByClassName", "createElement", "appendChild",
    "setTimeout", "setInterval", "clearTimeout", "clearInterval",
    "JSON.stringify", "JSON.parse", "Object.keys", "Object.values", "Object.entries",
})
_DEFAULT_HISTORY_RE = re.compile(r"(?i)\b(?:removed|deleted|retired|deprecated|known gap)\b")
_EXTERNAL_HEADING_RE = re.compile(r"(?i)\b(?:mcp|gate)\b")
_HOME_FILE_RE = re.compile(r"~/[^\s`]*?/([A-Za-z0-9._-]+\.[A-Za-z0-9]+)")
_ABS_PATH_RE = re.compile(r"(?<![\w./])(/[^`\s]+)")


def _doc_corpus(discovered: DiscoveredFiles, cache: FileCache, root: Path) -> tuple[set[str], set[str], set[str]]:
    """Return (identifier_words, rel_paths_set, basenames_set)."""
    files = (
        discovered.py_files
        + discovered.py_test_files
        + discovered.html_files
        + discovered.jsp_files
        + discovered.js_files
        + discovered.ts_files
        + discovered.ts_test_files
        + discovered.java_files
        + discovered.java_test_files
        + discovered.go_files
        + discovered.go_test_files
        + discovered.rust_files
        + discovered.rust_test_files
        + discovered.spring_config_files
        + discovered.css_files
        + [fp for fp in discovered.other_files if not fp.endswith(".md")]
        + [fp for fp in discovered.all_files if fp.endswith(_DOC_EXTRA_SOURCE_EXT)]
    )
    words: set[str] = set()
    for fp in files:
        words.update(re.findall(r"[A-Za-z_$][\w$-]*", cache.read_text(fp)))
    for fp in (
        discovered.py_files
        + discovered.py_test_files
        + discovered.js_files
        + discovered.ts_files
        + discovered.ts_test_files
        + discovered.go_files
        + discovered.go_test_files
        + discovered.rust_files
        + discovered.rust_test_files
        + discovered.java_files
        + discovered.java_test_files
        + discovered.shell_files
    ):
        words.add(Path(fp).stem)
    rel_paths = {rel_path(fp, root) for fp in discovered.all_files}
    basenames = {r.rsplit("/", 1)[-1] for r in rel_paths}
    return words, rel_paths, basenames


def _doc_file_path(tok: str) -> str:
    return re.split(r"[#?:]", tok, maxsplit=1)[0]


def _disk_path_index(root: Path, config: ProjectConfig) -> tuple[set[str], set[str]]:
    """Index paths on disk including .gitignored files, honoring project excludes and ignored dirs."""
    matcher = GitIgnoreMatcher(root, config.exclude)
    disk_rels: set[str] = set()
    basenames: set[str] = set()

    def _walk(dir_path: str, cur_rel: str) -> None:
        try:
            with os.scandir(dir_path) as it:
                entries = list(it)
        except OSError:
            return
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
                if matcher.is_excluded(rel, is_dir=True):
                    continue
                _walk(entry.path, rel)
                continue
            try:
                is_file = entry.is_file(follow_symlinks=False)
            except OSError:
                continue
            if not is_file or matcher.is_excluded(rel, is_dir=False):
                continue
            disk_rels.add(rel)
            basenames.add(name)

    _walk(str(root), "")
    return disk_rels, basenames


def _doc_path_exists(tok: str, root: Path, rel_paths: set[str], basenames: set[str]) -> bool:
    t = _doc_file_path(tok).rstrip("/")
    if not t:
        return True
    if t in rel_paths:
        return True
    cand = root / t
    if cand.exists() or glob.glob(str(cand)):
        return True
    if "/" not in t:
        return t in basenames
    return any(rp.endswith("/" + t) for rp in rel_paths)


def _name_known(val: str, words: set[str]) -> bool:
    if val in words or val in _DOC_BUILTINS:
        return True
    prefix = val + "_"
    return any(word.startswith(prefix) for word in words)


def _is_sibling_path(val: str, root: Path) -> bool:
    rel = _doc_file_path(val).rstrip("/")
    first = rel.split("/", 1)[0]
    if not first or (root / first).exists():
        return False
    return (root.parent / rel).exists()


def _line_has_external_abs_path(line: str, root: Path) -> bool:
    root_text = str(root)
    for match in _ABS_PATH_RE.findall(line):
        path = Path(match)
        if path.exists() and not str(path.resolve()).startswith(root_text):
            return True
    return False


def _is_non_repo_slash_token(val: str, root: Path, words: set[str], repo_dirs: set[str]) -> bool:
    """Return True if a slash token without a file extension is identifiers or an external package subpath."""
    if (
        "/" not in val
        or val.endswith("/")
        or val.startswith(".")
        or val.endswith(_DOC_PATH_EXT)
        or "." in val.rsplit("/", 1)[-1]
    ):
        return False
    segs = val.split("/")
    if segs and all(re.fullmatch(r"[A-Za-z_$][\w$-]*", s) and s in words for s in segs):
        return True
    first = segs[0]
    if first and first not in repo_dirs and not (root / first).is_dir():
        return True
    return False


def _doc_candidates(tok: str, root: Path, api_prefixes: tuple[str, ...]) -> list[tuple[str, str]]:
    t = tok.strip().rstrip(".,;")
    if not t or " " in t or any(c in t for c in "<>{}|*…") or t.startswith(("-", "$", "http", "~")) or "..." in t:
        return []
    for pref in api_prefixes:
        if t.startswith(pref):
            return [("route", t)] if t.rstrip("/") != pref.rstrip("/") else []
    if t.startswith("/"):
        return []
    if t.startswith("#") and re.fullmatch(r"#[A-Za-z][\w-]*", t):
        return [("dom_id", t[1:])] if t[1:] not in _DOC_PLACEHOLDERS else []
    if re.fullmatch(r"[A-Z0-9/]+", t):
        return []
    if "/" in t or _doc_file_path(t).endswith(_DOC_PATH_EXT) or t.startswith("."):
        if t in _DOC_PATH_EXT:
            return []  # bare extension mention like `.py` or `.tsx`
        if t.endswith("/") and t.rstrip("/") in DEFAULT_IGNORED_DIRS:
            return []
        if re.fullmatch(r"\.[\w-]+", t) and not (root / t).exists() and not t.endswith(_DOC_PATH_EXT):
            return []
        return [("path", t)]
    if "=" in t:
        t = t.split("=")[0].strip()
    t = re.sub(r"\(.*\)$", "", t)
    if t.startswith("mcp__") and "__" in t[5:]:
        return []
    if not re.fullmatch(r"[A-Za-z_$][\w$]*(?:\.[A-Za-z_$][\w$]*)*", t):
        return []
    parts = t.split(".")
    last = parts[-1]
    if len(last) < 4 or last.lower() in _DOC_SKIP_WORDS:
        return []
    if len(parts) == 1 and not (
        re.search(r"_", last) or re.search(r"[a-z][A-Z]", last) or re.fullmatch(r"[A-Z][a-z]+[A-Z]\w*", last)
    ):
        return []
    return [("name", p) for p in parts if len(p) >= 3 and p.lower() not in _DOC_SKIP_WORDS]


def check_docs(
    root: Path,
    cache: FileCache,
    discovered: DiscoveredFiles,
    facts: LayerFacts,
    config: ProjectConfig,
    doc_files: list[str] | None = None,
) -> dict[str, Any]:
    """Check backticked names, paths, routes, and #dom_ids in docs against the live repo."""
    words, rel_paths, basenames = _doc_corpus(discovered, cache, root)
    repo_dirs: set[str] = {seg for rp in rel_paths for seg in rp.split("/")[:-1]}
    route_methods: dict[str, set[str]] = defaultdict(set)
    for r in facts.routes:
        if not r.mount_unresolved:
            key = route_match_key(r.path, r.norm)
            route_methods[key].update(m.strip().upper() for m in r.method.split(",") if m.strip())
    route_matcher = RouteMatcher(route_methods)
    dom_defined = set(facts.dom_defs.keys())
    exact_ignores = {tok for tok in config.docs.ignore_tokens if not any(ch in tok for ch in "*?[")}
    glob_ignores = [tok for tok in config.docs.ignore_tokens if any(ch in tok for ch in "*?[")]

    def _is_ignored(value: str) -> bool:
        return value in exact_ignores or any(fnmatch.fnmatchcase(value, pat) for pat in glob_ignores)

    extra_hist = (
        re.compile("|".join(config.docs.history_patterns), re.I) if config.docs.history_patterns else None
    )

    doc_rel_pairs = [(fp, rel_path(fp, root)) for fp in discovered.doc_files]
    matcher: GitIgnoreMatcher | None = None
    targets: list[str] = []
    missing_docs: list[str] = []
    seen_fp: set[str] = set()
    for g in (doc_files if doc_files else list(config.docs.files)):
        norm_g = g.replace("\\", "/")
        while norm_g.startswith("./"):
            norm_g = norm_g[2:]
        if os.path.isabs(g):
            matched = [g]
        elif "*" not in norm_g and "?" not in norm_g and "[" not in norm_g:
            cand = root / norm_g
            matched = [str(cand)] if cand.is_file() else []
        else:
            pat = _glob_to_regex(norm_g)
            matched = [fp for fp, r in doc_rel_pairs if pat.match(r)]
            if not matched and doc_files:
                matched = sorted(glob.glob(str(root / g), recursive=True))
                if matcher is None:
                    matcher = GitIgnoreMatcher(root, config.exclude)
                filtered: list[str] = []
                for fp in matched:
                    rel_candidate = rel_path(fp, root)
                    if not matcher.is_ignored(rel_candidate, is_dir=False):
                        filtered.append(fp)
                matched = filtered
        found = False
        for fp in matched:
            abs_fp = os.path.abspath(fp)
            rel_fp = rel_path(abs_fp, root)
            if os.path.isfile(abs_fp) and not is_worktree_rel(rel_fp):
                found = True
                if abs_fp not in seen_fp:
                    seen_fp.add(abs_fp)
                    targets.append(abs_fp)
        if doc_files and not found:
            missing_docs.append(g)

    disk_index: tuple[set[str], set[str]] | None = None
    missing: list[dict[str, Any]] = []
    home_basenames = {
        name
        for fp in targets
        for line in cache.read_lines(fp)
        for name in _HOME_FILE_RE.findall(line)
    }
    for fp in targets:
        rel = rel_path(fp, root)
        in_fence = False
        in_gaps = False
        in_external = False
        doc_lines = cache.read_lines(fp)
        for lineno, line in enumerate(doc_lines, 1):
            if line.lstrip().startswith("```"):
                in_fence = not in_fence
                continue
            if line.startswith("#") and not in_fence:
                in_gaps = bool(re.search(r"(?i)known gaps", line))
                in_external = bool(_EXTERNAL_HEADING_RE.search(line))
            if in_fence or in_gaps or _DEFAULT_HISTORY_RE.search(line):
                continue
            if extra_hist and extra_hist.search(line):
                continue
            line_external = "~/" in line or _line_has_external_abs_path(line, root)
            sibling_on_line = any(
                _is_sibling_path(tok, root) for tok in _DOC_TICK_PAT.findall(line)
            )
            for tok in _DOC_TICK_PAT.findall(line):
                if _is_ignored(tok):
                    continue
                clean_tok = tok.strip().rstrip(".,;")
                if (
                    "/" not in clean_tok
                    and "." in clean_tok
                    and not _doc_file_path(clean_tok).endswith(_DOC_PATH_EXT)
                    and re.fullmatch(r"[A-Za-z_$][\w$]*(?:\.[A-Za-z_$][\w$]*)+", clean_tok)
                ):
                    head = clean_tok.split(".", 1)[0]
                    if head not in words and head not in _DOC_BUILTINS:
                        continue
                for kind, val in _doc_candidates(tok, root, config.api_prefixes):
                    if _is_ignored(val) or (kind == "path" and _is_ignored(_doc_file_path(val))):
                        continue
                    ok = (
                        _name_known(val, words) or (in_external and kind == "name")
                        if kind == "name"
                        else _doc_path_exists(val, root, rel_paths, basenames)
                        or _is_non_repo_slash_token(val, root, words, repo_dirs)
                        if kind == "path"
                        else route_matcher.match(normalize_api_path(val)) is not None
                        if kind == "route"
                        else val in dom_defined
                    )
                    if not ok and kind == "path":
                        if disk_index is None:
                            disk_index = _disk_path_index(root, config)
                        ok = _doc_path_exists(val, root, disk_index[0], disk_index[1])
                    if not ok and kind == "path":
                        path_name = _doc_file_path(val).rstrip("/").rsplit("/", 1)[-1]
                        ok = (
                            line_external
                            or sibling_on_line
                            or _is_sibling_path(val, root)
                            or path_name in home_basenames
                        )
                    if not ok:
                        missing.append(
                            {"file": rel, "line": lineno, "kind": kind, "token": tok, "missing": val}
                        )

    result = {"docs_checked": [rel_path(f, root) for f in targets], "missing": missing}
    if missing_docs:
        result["missing_docs"] = missing_docs
    return result
