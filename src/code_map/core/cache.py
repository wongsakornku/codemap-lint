"""Per-command source cache with optional reuse of parsed data across commands."""
from __future__ import annotations

import ast
import contextlib
import hashlib
import inspect
import json
import os
import sys
import threading
import time
from functools import lru_cache
from pathlib import Path
from typing import TYPE_CHECKING, Any, Optional

from code_map import __version__
from code_map.core.constants import HTTP_VERBS
from code_map.core.models import ApiCall, Diagnostic, DiscoveredFiles, GoCall, LayerFacts, Location, RouteDef

if TYPE_CHECKING:
    from code_map.parsers.go_lang import GoSource
    from code_map.parsers.js_source import JSSource
    from code_map.parsers.robot import RobotSource
    from code_map.parsers.robot_wiring import RobotProject
    from code_map.parsers.rust_lang import RustSource

_RACY_WINDOW_NS = 100_000_000  # 100 ms guard for same-tick edits
_POSIX_CHANGE_TIME = os.name == "posix"

_LOC_DICT_ATTRS: tuple[str, ...] = (
    "go_definitions",
    "dom_defs",
    "dom_refs",
    "event_refs",
    "handler_defs",
    "window_defs",
    "env_reads",
    "env_decls",
    "env_sh",
    "config_ui",
    "config_typo_candidates",
    "py_top_defs",
    "js_defs",
)

_SET_ATTRS: tuple[str, ...] = (
    "proxy_prefixes",
    "window_used",
    "config_defs",
    "config_strict_reads",
    "config_used_keys",
)

_DICT_LIST_ATTRS: tuple[str, ...] = (
    "maven",
    "webclient",
    "unresolved_routes",
    "template_includes",
)


def _source_stamp(st: os.stat_result) -> list[int]:
    return [st.st_mtime_ns, st.st_size, st.st_ctime_ns, st.st_dev, st.st_ino]


def _stamp_matches(stored: Any, current: list[int]) -> bool:
    return isinstance(stored, list) and stored == current and all(type(value) is int for value in stored)


def _needs_content_hash(st: os.stat_result, reference_ns: int) -> bool:
    # Only use the stat fast path where ctime represents an inode change.
    return not _POSIX_CHANGE_TIME or reference_ns - max(st.st_mtime_ns, st.st_ctime_ns) < _RACY_WINDOW_NS


def _pid_alive(pid: int) -> bool:
    if pid <= 0:
        return False
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    except OSError:
        return False
    return True


def sweep_stale_tmp_files(directory: Path, *, min_age_seconds: float = 5.0) -> int:
    """Remove ``*.tmp.<pid>`` or ``*.tmp.<pid>.<tid>`` files left by crashed writers."""
    if not directory.is_dir():
        return 0
    now = time.time()
    removed = 0
    try:
        entries = list(directory.iterdir())
    except OSError:
        return 0
    for item in entries:
        name = item.name
        idx = name.rfind(".tmp.")
        if idx < 0:
            continue
        suffix = name[idx + len(".tmp.") :]
        pid_part = suffix.split(".", 1)[0]
        if not pid_part.isdigit():
            continue
        try:
            if (now - item.stat().st_mtime) < min_age_seconds:
                continue
        except OSError:
            continue
        if _pid_alive(int(pid_part)):
            continue
        try:
            item.unlink()
            removed += 1
        except OSError:
            continue
    return removed


def atomic_write_text(path: Path, data: str, *, mode: int = 0o600, fsync: bool = True) -> None:
    """Write ``data`` atomically via a ``<name>.tmp.<pid>.<tid>`` sibling + optional fsync + replace."""
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    tmp = path.with_name(f"{path.name}.tmp.{os.getpid()}.{threading.get_ident()}")
    try:
        fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, mode)
        with os.fdopen(fd, "w", encoding="utf-8") as handle:
            handle.write(data)
            handle.flush()
            if fsync:
                with contextlib.suppress(OSError):
                    os.fsync(handle.fileno())
        os.replace(tmp, path)
    except BaseException:
        with contextlib.suppress(OSError):
            tmp.unlink(missing_ok=True)
        raise


@lru_cache(maxsize=1)
def _python_parser_digest() -> str | None:
    from code_map.parsers import python_ast

    try:
        digest = hashlib.sha256(Path(python_ast.__file__).read_bytes())
    except OSError:
        return None
    digest.update("\0".join(sorted(HTTP_VERBS)).encode())
    return digest.hexdigest()


@lru_cache(maxsize=1)
def _js_parser_digest() -> str | None:
    from code_map.parsers import js_source

    try:
        source = inspect.getsource(js_source)
    except (OSError, TypeError):
        return None
    return hashlib.sha256(source.encode()).hexdigest()


@lru_cache(maxsize=1)
def _go_parser_digest() -> str | None:
    from code_map.parsers import go_lang

    try:
        source = inspect.getsource(go_lang)
    except (OSError, TypeError):
        return None
    return hashlib.sha256(source.encode()).hexdigest()


@lru_cache(maxsize=1)
def _rust_parser_digest() -> str | None:
    from code_map.parsers import rust_lang

    try:
        source = inspect.getsource(rust_lang)
    except (OSError, TypeError):
        return None
    return hashlib.sha256(source.encode()).hexdigest()


@lru_cache(maxsize=1)
def _html_parser_digest() -> str | None:
    from code_map.parsers import html_templates, javascript, vue_sfc

    try:
        digest = hashlib.sha256()
        for mod in (html_templates, javascript, vue_sfc):
            digest.update(Path(mod.__file__).read_bytes())
            digest.update(b"\0")
    except OSError:
        return None
    return digest.hexdigest()


@lru_cache(maxsize=1)
def _code_map_digest() -> str:
    """Deterministic digest of code_map Python sources to invalidate cached facts on edits."""
    pkg_root = Path(__file__).resolve().parent.parent
    h = hashlib.sha256()
    entries: list[tuple[str, int, int]] = []
    for py_file in pkg_root.rglob("*.py"):
        try:
            st = os.stat(py_file)
        except OSError:
            continue
        rel = py_file.relative_to(pkg_root).as_posix()
        entries.append((rel, st.st_mtime_ns, st.st_size))
    for rel, mtime_ns, size in sorted(entries):
        h.update(f"{rel}:{mtime_ns}:{size}\n".encode(errors="surrogatepass"))
    return h.hexdigest()


def _serialize_loc(loc: Location) -> list[Any]:
    return [loc.file, loc.line, loc.enclosing_fn]


def _deserialize_loc(raw: Any) -> Location | None:
    if not (isinstance(raw, list) and len(raw) == 3):
        return None
    f, ln, fn = raw
    if not (isinstance(f, str) and type(ln) is int and isinstance(fn, str)):
        return None
    return Location(f, ln, fn)


def serialize_layer_facts(facts: LayerFacts) -> dict[str, Any]:
    """Serialize a LayerFacts instance into a JSON-compatible dictionary."""
    out: dict[str, Any] = {
        "routes": [
            [
                r.method, r.path, r.norm, r.file, r.line, r.service,
                r.mount_unresolved, r.handler, r.accept, r.order,
                r.handler_line, r.handler_end_line, r.confidence, r.go_handler,
            ]
            for r in facts.routes
        ],
        "api_calls": [
            [
                c.raw, c.norm, c.method, c.file, c.line, c.via,
                c.enclosing_fn, c.is_relative, c.dynamic, c.host,
                c.origin_dynamic, c.wrapper, list(c.unresolved_arguments), c.confidence,
            ]
            for c in facts.api_calls
        ],
        "go_calls": [
            [g.source, g.target, _serialize_loc(g.site)]
            for g in facts.go_calls
        ],
        "dom_fallback_groups": [
            [f, ln, list(ids)]
            for (f, ln), ids in sorted(facts.dom_fallback_groups.items())
        ],
        "py_path_refs": [_serialize_loc(loc) for loc in facts.py_path_refs],
        "diagnostics": [
            [d.code, d.severity, d.message, d.file, d.line, d.producer]
            for d in facts.diagnostics
        ],
        "config_reads": facts.config_reads,
    }
    for attr in _DICT_LIST_ATTRS:
        out[attr] = getattr(facts, attr)
    for attr in _SET_ATTRS:
        out[attr] = sorted(getattr(facts, attr))
    for attr in _LOC_DICT_ATTRS:
        out[attr] = {k: [_serialize_loc(loc) for loc in v] for k, v in getattr(facts, attr).items()}
    return out


def deserialize_layer_facts(data: Any) -> LayerFacts | None:
    """Strictly validate and deserialize a JSON dictionary back into LayerFacts."""
    if not isinstance(data, dict):
        return None
    facts = LayerFacts()

    raw_routes = data.get("routes")
    if not isinstance(raw_routes, list):
        return None
    for row in raw_routes:
        if not (isinstance(row, list) and len(row) == 14):
            return None
        (
            method, path, norm, f, ln, service, mount_unresolved,
            handler, accept, order, handler_line, handler_end_line,
            confidence, go_handler,
        ) = row
        if not (
            isinstance(method, str)
            and isinstance(path, str)
            and isinstance(norm, str)
            and isinstance(f, str)
            and type(ln) is int
            and isinstance(service, str)
            and type(mount_unresolved) is bool
            and isinstance(handler, str)
            and isinstance(accept, str)
            and type(order) is int
            and type(handler_line) is int
            and type(handler_end_line) is int
            and isinstance(confidence, str)
            and isinstance(go_handler, str)
        ):
            return None
        facts.routes.append(
            RouteDef(
                method, path, norm, f, ln, service, mount_unresolved,
                handler, accept, order, handler_line, handler_end_line,
                confidence, go_handler,
            )
        )

    raw_calls = data.get("api_calls")
    if not isinstance(raw_calls, list):
        return None
    for row in raw_calls:
        if not (isinstance(row, list) and len(row) == 14):
            return None
        (
            raw_url, norm, method, f, ln, via, enclosing_fn,
            is_relative, dynamic, host, origin_dynamic, wrapper,
            unresolved_args, confidence,
        ) = row
        if not (
            isinstance(raw_url, str)
            and isinstance(norm, str)
            and (method is None or isinstance(method, str))
            and isinstance(f, str)
            and type(ln) is int
            and isinstance(via, str)
            and isinstance(enclosing_fn, str)
            and type(is_relative) is bool
            and type(dynamic) is bool
            and isinstance(host, str)
            and type(origin_dynamic) is bool
            and isinstance(wrapper, str)
            and isinstance(unresolved_args, list)
            and all(isinstance(a, str) for a in unresolved_args)
            and isinstance(confidence, str)
        ):
            return None
        facts.api_calls.append(
            ApiCall(
                raw_url, norm, method, f, ln, via, enclosing_fn,
                is_relative, dynamic, host, origin_dynamic, wrapper,
                tuple(unresolved_args), confidence,
            )
        )

    raw_go_calls = data.get("go_calls")
    if not isinstance(raw_go_calls, list):
        return None
    for row in raw_go_calls:
        if not (isinstance(row, list) and len(row) == 3):
            return None
        src, tgt, raw_site = row
        site = _deserialize_loc(raw_site)
        if not (isinstance(src, str) and isinstance(tgt, str) and site is not None):
            return None
        facts.go_calls.append(GoCall(src, tgt, site))

    raw_groups = data.get("dom_fallback_groups")
    if not isinstance(raw_groups, list):
        return None
    for row in raw_groups:
        if not (isinstance(row, list) and len(row) == 3):
            return None
        f, ln, ids = row
        if not (isinstance(f, str) and type(ln) is int and isinstance(ids, list) and all(isinstance(i, str) for i in ids)):
            return None
        facts.dom_fallback_groups[(f, ln)] = tuple(ids)

    raw_refs = data.get("py_path_refs")
    if not isinstance(raw_refs, list):
        return None
    for row in raw_refs:
        loc = _deserialize_loc(row)
        if loc is None:
            return None
        facts.py_path_refs.append(loc)

    raw_diags = data.get("diagnostics")
    if not isinstance(raw_diags, list):
        return None
    for row in raw_diags:
        if not (isinstance(row, list) and len(row) == 6):
            return None
        code, severity, message, f, ln, producer = row
        if not (
            isinstance(code, str)
            and isinstance(severity, str)
            and isinstance(message, str)
            and isinstance(f, str)
            and type(ln) is int
            and isinstance(producer, str)
        ):
            return None
        facts.diagnostics.append(Diagnostic(code, severity, message, f, ln, producer))

    raw_cfg_reads = data.get("config_reads")
    if not isinstance(raw_cfg_reads, dict):
        return None
    for k, items in raw_cfg_reads.items():
        if not (isinstance(k, str) and isinstance(items, list) and all(isinstance(it, dict) for it in items)):
            return None
        facts.config_reads[k] = items

    for attr in _DICT_LIST_ATTRS:
        val = data.get(attr)
        if not (isinstance(val, list) and all(isinstance(it, dict) for it in val)):
            return None
        setattr(facts, attr, val)

    for attr in _SET_ATTRS:
        val = data.get(attr)
        if not (isinstance(val, list) and all(isinstance(it, str) for it in val)):
            return None
        setattr(facts, attr, set(val))

    for attr in _LOC_DICT_ATTRS:
        val = data.get(attr)
        if not isinstance(val, dict):
            return None
        bucket: dict[str, list[Location]] = {}
        for k, raw_locs in val.items():
            if not (isinstance(k, str) and isinstance(raw_locs, list)):
                return None
            locs: list[Location] = []
            for raw_loc in raw_locs:
                loc = _deserialize_loc(raw_loc)
                if loc is None:
                    return None
                locs.append(loc)
            bucket[k] = locs
        setattr(facts, attr, bucket)

    return facts


class FileCache:
    """Caches source text, parser results, and per-file diagnostics for one invocation."""

    def __init__(self, parse_cache: Path | None = None, *, source_text: dict[str, str] | None = None) -> None:
        self._parse_cache = parse_cache
        self._text: dict[str, str] = dict(source_text or ())
        self._lowercase: dict[str, str] = {}
        self._lines: dict[str, list[str]] = {}
        self._ast: dict[str, Optional[ast.AST]] = {}
        self._go: dict[str, GoSource] = {}
        self._rust: dict[str, RustSource] = {}
        self._robot: dict[str, RobotSource] = {}
        self._robot_project: tuple[DiscoveredFiles, Path, RobotProject] | None = None
        self._js: dict[str, JSSource] = {}
        self._js_spans: dict[str, list[tuple[int, int, str]]] = {}
        self.diagnostics: list[Diagnostic] = []
        if parse_cache is not None:
            sweep_stale_tmp_files(parse_cache)

    def clear(self) -> None:
        self._text.clear()
        self._lowercase.clear()
        self._lines.clear()
        self._ast.clear()
        self._js_spans.clear()
        self._go.clear()
        self._rust.clear()
        self._robot.clear()
        self._robot_project = None
        self._js.clear()
        self.diagnostics.clear()

    def robot_project(self, discovered: DiscoveredFiles, root: Path) -> RobotProject:
        project = self._robot_project
        if project is None or project[0] is not discovered or project[1] != root:
            from code_map.parsers.robot_wiring import RobotProject

            project = self._robot_project = (discovered, root, RobotProject(discovered, root, self))
        return project[2]

    def read_robot(self, fp: str) -> RobotSource:
        if fp not in self._robot:
            from code_map.parsers.robot import parse_robot

            self._robot[fp] = parse_robot(self.read_lines(fp))
        return self._robot[fp]

    def read_text(self, fp: str) -> str:
        if fp not in self._text:
            try:
                with open(fp, "r", encoding="utf-8", errors="replace") as f:
                    self._text[fp] = f.read()
            except OSError as exc:
                self._text[fp] = ""
                self.diagnostics.append(
                    Diagnostic(
                        code="IO001",
                        severity="warning",
                        message=f"cannot read file: {exc}",
                        file=fp,
                        producer="file_cache",
                    )
                )
        return self._text[fp]

    def lowercase_text(self, fp: str) -> str:
        if fp not in self._lowercase:
            self._lowercase[fp] = self.read_text(fp).lower()
        return self._lowercase[fp]

    def read_lines(self, fp: str) -> list[str]:
        if fp not in self._lines:
            self._lines[fp] = self.read_text(fp).splitlines()
        return self._lines[fp]

    def parse_ast(self, fp: str) -> Optional[ast.AST]:
        if fp not in self._ast:
            try:
                self._ast[fp] = ast.parse(self.read_text(fp), filename=fp)
            except SyntaxError as exc:
                self._ast[fp] = None
                self.diagnostics.append(
                    Diagnostic(
                        code="PY001",
                        severity="warning",
                        message=f"syntax error: {exc.msg}",
                        file=fp,
                        line=exc.lineno or 0,
                        producer="python_ast",
                    )
                )
        return self._ast[fp]

    def get_js_spans(self, fp: str) -> Optional[list[tuple[int, int, str]]]:
        return self._js_spans.get(fp)

    def set_js_spans(self, fp: str, spans: list[tuple[int, int, str]]) -> None:
        self._js_spans[fp] = spans

    def read_go(self, fp: str) -> GoSource:
        from code_map.parsers.go_lang import GoSource

        if fp not in self._go:
            self._go[fp] = GoSource(self.read_text(fp)) if self._parse_cache is None else self._cached_go(fp)
        return self._go[fp]

    def read_rust(self, fp: str) -> RustSource:
        from code_map.parsers.rust_lang import RustSource

        if fp not in self._rust:
            self._rust[fp] = RustSource(self.read_text(fp)) if self._parse_cache is None else self._cached_rust(fp)
        return self._rust[fp]

    def _cached_rust(self, fp: str) -> RustSource:
        from code_map.parsers.rust_lang import RustSource, RustToken

        assert self._parse_cache is not None
        digest = _rust_parser_digest()
        if digest is None:
            return RustSource(self.read_text(fp))
        try:
            st = os.stat(fp)
        except OSError:
            return RustSource(self.read_text(fp))
        # A text snapshot already read by another parser may predate this stat.
        stamp = None if fp in self._text else _source_stamp(st)
        path_key = hashlib.sha256(str(Path(fp).absolute()).encode(errors="surrogatepass")).hexdigest()
        entry = self._parse_cache / f"rust-{path_key}.json"
        prefix = ["rust-1", __version__, list(sys.version_info[:3]), digest]
        source: str | None = None
        content_sha: str | None = None
        try:
            with entry.open("rb") as handle:
                entry_mtime_ns = os.fstat(handle.fileno()).st_mtime_ns
                stored_meta, records, pairs = json.loads(handle.read())
            if (
                isinstance(stored_meta, list)
                and len(stored_meta) == 6
                and stored_meta[:4] == prefix
                and isinstance(records, list)
                and isinstance(pairs, list)
            ):
                matched = (
                    stamp is not None
                    and _stamp_matches(stored_meta[4], stamp)
                    and not _needs_content_hash(st, entry_mtime_ns)
                )
                if not matched:
                    source = self.read_text(fp)
                    content_sha = hashlib.sha256(source.encode()).hexdigest()
                    matched = stored_meta[5] == content_sha
                if matched:
                    tokens: list[RustToken] = []
                    valid = True
                    for record in records:
                        tok = RustToken(*record)
                        if not (isinstance(tok.text, str) and tok.text and type(tok.line) is int and tok.line >= 1):
                            valid = False
                            break
                        tokens.append(tok)
                    if valid:
                        n_tokens = len(tokens)
                        closes: dict[int, int] = {}
                        for a, b in pairs:
                            if not (type(a) is int and type(b) is int and 0 <= a < b < n_tokens):
                                valid = False
                                break
                            closes[a] = b
                        if valid:
                            return RustSource.from_tokens(tokens, closes)
        except (OSError, ValueError, TypeError, RecursionError):
            pass

        if source is None:
            source = self.read_text(fp)
        if content_sha is None:
            content_sha = hashlib.sha256(source.encode()).hexdigest()
        rs = RustSource(source)
        meta = [*prefix, stamp, content_sha]
        try:
            atomic_write_text(
                entry, json.dumps([meta, rs.tokens, list(rs.closes.items())], separators=(",", ":")), fsync=False,
            )
        except OSError:
            pass
        return rs

    def fork_with_overrides(
        self, overrides: dict[str, str], *, exclude_paths: set[str] | None = None,
    ) -> FileCache:
        """Clone cached unchanged entries while overriding or excluding modified paths."""
        cloned = FileCache(parse_cache=None, source_text=overrides)
        blocked = set(overrides) if exclude_paths is None else (set(overrides) | exclude_paths)
        for attr in ("_text", "_lowercase", "_lines", "_ast", "_go", "_rust", "_robot", "_js", "_js_spans"):
            src = getattr(self, attr)
            if src:
                dst = getattr(cloned, attr)
                for k, v in src.items():
                    if k not in blocked:
                        dst[k] = v
        return cloned

    def _cached_go(self, fp: str) -> GoSource:
        from code_map.parsers.go_lang import GoSource, GoToken

        assert self._parse_cache is not None
        digest = _go_parser_digest()
        if digest is None:
            return GoSource(self.read_text(fp))
        try:
            st = os.stat(fp)
        except OSError:
            return GoSource(self.read_text(fp))
        # A text snapshot already read by another parser may predate this stat.
        stamp = None if fp in self._text else _source_stamp(st)
        path_key = hashlib.sha256(str(Path(fp).absolute()).encode(errors="surrogatepass")).hexdigest()
        entry = self._parse_cache / f"go-{path_key}.json"
        prefix = ["go-3", __version__, list(sys.version_info[:3]), digest]
        source: str | None = None
        content_sha: str | None = None
        try:
            with entry.open("rb") as handle:
                entry_mtime_ns = os.fstat(handle.fileno()).st_mtime_ns
                stored_meta, records, pairs = json.loads(handle.read())
            if (
                isinstance(stored_meta, list)
                and len(stored_meta) == 6
                and stored_meta[:4] == prefix
                and isinstance(records, list)
                and isinstance(pairs, list)
            ):
                matched = (
                    stamp is not None
                    and _stamp_matches(stored_meta[4], stamp)
                    and not _needs_content_hash(st, entry_mtime_ns)
                )
                if not matched:
                    source = self.read_text(fp)
                    content_sha = hashlib.sha256(source.encode()).hexdigest()
                    matched = stored_meta[5] == content_sha
                if matched:
                    tokens: list[GoToken] = []
                    valid = True
                    for record in records:
                        tok = GoToken(*record)
                        if not (isinstance(tok.text, str) and tok.text and type(tok.line) is int and tok.line >= 1):
                            valid = False
                            break
                        tokens.append(tok)
                    if valid:
                        n_tokens = len(tokens)
                        closes: dict[int, int] = {}
                        for a, b in pairs:
                            if not (type(a) is int and type(b) is int and 0 <= a < b < n_tokens):
                                valid = False
                                break
                            closes[a] = b
                        if valid:
                            return GoSource.from_tokens(tokens, closes)
        except (OSError, ValueError, TypeError, RecursionError):
            pass

        if source is None:
            source = self.read_text(fp)
        if content_sha is None:
            content_sha = hashlib.sha256(source.encode()).hexdigest()
        go = GoSource(source)
        meta = [*prefix, stamp, content_sha]
        try:
            atomic_write_text(
                entry, json.dumps([meta, go.tokens, list(go.closes.items())], separators=(",", ":")), fsync=False,
            )
        except OSError:
            pass
        return go

    def read_js(self, fp: str) -> JSSource:
        from code_map.parsers.js_source import JSSource

        if fp not in self._js:
            self._js[fp] = JSSource(self.read_text(fp)) if self._parse_cache is None else self._cached_js(fp)
        return self._js[fp]

    def _cached_js(self, fp: str) -> JSSource:
        from code_map.parsers.js_source import JSSource, Token

        assert self._parse_cache is not None
        parser_digest = _js_parser_digest()
        if parser_digest is None:
            return JSSource(self.read_text(fp))
        try:
            st = os.stat(fp)
        except OSError:
            return JSSource(self.read_text(fp))
        # A text snapshot already read by another parser may predate this stat.
        stamp = None if fp in self._text else _source_stamp(st)
        path_key = hashlib.sha256(str(Path(fp).absolute()).encode(errors="surrogatepass")).hexdigest()
        entry = self._parse_cache / f"js-{path_key}.json"
        prefix = ["js-3", __version__, list(sys.version_info[:3]), parser_digest]
        source: str | None = None
        content_sha: str | None = None
        try:
            with entry.open("rb") as handle:
                entry_mtime_ns = os.fstat(handle.fileno()).st_mtime_ns
                stored_meta, records, pairs = json.loads(handle.read())
            if (
                isinstance(stored_meta, list)
                and len(stored_meta) == 6
                and stored_meta[:4] == prefix
                and isinstance(records, list)
                and isinstance(pairs, list)
            ):
                matched = (
                    stamp is not None
                    and _stamp_matches(stored_meta[4], stamp)
                    and not _needs_content_hash(st, entry_mtime_ns)
                )
                if not matched:
                    source = self.read_text(fp)
                    content_sha = hashlib.sha256(source.encode()).hexdigest()
                    matched = stored_meta[5] == content_sha
                if matched:
                    tokens: list[Token] = []
                    valid = True
                    for record in records:
                        tok = Token(*record)
                        if not (
                            isinstance(tok.text, str)
                            and tok.text
                            and type(tok.line) is int
                            and type(tok.column) is int
                            and tok.line >= 1
                            and tok.column >= 0
                        ):
                            valid = False
                            break
                        tokens.append(tok)
                    if valid:
                        n_tokens = len(tokens)
                        closes: dict[int, int] = {}
                        for a, b in pairs:
                            if not (type(a) is int and type(b) is int and 0 <= a < b < n_tokens):
                                valid = False
                                break
                            closes[a] = b
                        if valid:
                            js = JSSource("")
                            js.tokens, js.closes = tokens, closes
                            return js
        except (OSError, ValueError, TypeError, RecursionError):
            pass

        if source is None:
            source = self.read_text(fp)
        if content_sha is None:
            content_sha = hashlib.sha256(source.encode()).hexdigest()
        js = JSSource(source)
        meta = [*prefix, stamp, content_sha]
        try:
            atomic_write_text(
                entry,
                json.dumps([meta, js.tokens, list(js.closes.items())], separators=(",", ":")),
                fsync=False,
            )
        except OSError:
            pass
        return js

    def python_wrapper_entry(self, fp: str, kind: str) -> tuple[Path, list[Any]] | None:
        """Identify a Python wrapper or call-site entry using the prefilter's text."""
        if self._parse_cache is None or (digest := _python_parser_digest()) is None:
            return None
        path = hashlib.sha256(os.fsencode(os.path.abspath(fp))).hexdigest()
        # The prefilter already loaded this exact text. Validate that snapshot
        # directly so a same-size replacement cannot be mistaken for a cache hit.
        text_digest = hashlib.sha256(self.read_text(fp).encode()).hexdigest()
        return (
            self._parse_cache / f"py-{kind}-{path}.json",
            ["python-wrappers-1", __version__, list(sys.version_info[:3]), digest, text_digest],
        )

    def window_summary_entry(self, fp: str, kind: str, parser_digest: str) -> tuple[Path, list[Any]] | None:
        """Identify a per-file JS/HTML window-global summary entry using the loaded text."""
        if self._parse_cache is None:
            return None
        path = hashlib.sha256(os.fsencode(os.path.abspath(fp))).hexdigest()
        text_digest = hashlib.sha256(self.read_text(fp).encode()).hexdigest()
        return (
            self._parse_cache / f"win-{kind}-{path}.json",
            ["window-1", __version__, list(sys.version_info[:3]), parser_digest, text_digest],
        )

    def html_facts_entry(
        self,
        fp: str,
        rel: str,
        api_prefixes: tuple[str, ...],
        collect_js_defs: bool,
    ) -> tuple[Path, list[Any]] | None:
        """Identify a per-file HTML check-mode facts entry using the loaded text."""
        if self._parse_cache is None or (digest := _html_parser_digest()) is None:
            return None
        path = hashlib.sha256(os.fsencode(os.path.abspath(fp))).hexdigest()
        text_digest = hashlib.sha256(self.read_text(fp).encode()).hexdigest()
        return (
            self._parse_cache / f"html-{path}.json",
            [
                "html-facts-1",
                __version__,
                list(sys.version_info[:3]),
                digest,
                rel,
                list(api_prefixes),
                collect_js_defs,
                text_digest,
            ],
        )

    def _facts_entry(self, root: Path, mode: str, config_digest: str) -> Path:
        assert self._parse_cache is not None
        facts_key = hashlib.sha256(
            f"{root.resolve()}\0{mode}\0{config_digest}".encode(errors="surrogatepass")
        ).hexdigest()
        return self._parse_cache / f"facts-{facts_key}.json"

    def load_facts(
        self,
        root: Path,
        mode: str,
        config_digest: str,
        manifest_files: list[tuple[str, str]],
    ) -> LayerFacts | None:
        """Load cached LayerFacts if metadata and all manifest files still match."""
        if self._parse_cache is None:
            return None
        entry = self._facts_entry(root, mode, config_digest)
        expected_meta = ["facts-2", __version__, list(sys.version_info[:3]), _code_map_digest(), mode, config_digest]
        try:
            stored_meta, stored_manifest, payload = json.loads(entry.read_bytes())
        except (OSError, ValueError, TypeError, RecursionError):
            return None
        if stored_meta != expected_meta:
            return None
        if isinstance(stored_manifest, list) and self._facts_inputs_match(manifest_files, stored_manifest):
            return deserialize_layer_facts(payload)
        return None

    @staticmethod
    def snapshot_facts_inputs(manifest_files: list[tuple[str, str]]) -> list[list[Any]] | None:
        """Record the inputs before analysis so a concurrent edit can't be cached as current."""
        started_ns = time.time_ns()
        manifest: list[list[Any]] = []
        try:
            for rel, abs_fp in manifest_files:
                st = os.stat(abs_fp)
                sha = hashlib.sha256(Path(abs_fp).read_bytes()).hexdigest() if _needs_content_hash(st, started_ns) else ""
                manifest.append([rel, _source_stamp(st), sha])
        except OSError:
            return None
        return manifest

    @staticmethod
    def _facts_inputs_match(manifest_files: list[tuple[str, str]], manifest: list[list[Any]]) -> bool:
        if len(manifest_files) != len(manifest):
            return False
        try:
            for (rel, abs_fp), row in zip(manifest_files, manifest, strict=True):
                if not (isinstance(row, list) and len(row) == 3):
                    return False
                path, stamp, sha = row
                if path != rel or not isinstance(sha, str) or not _stamp_matches(stamp, _source_stamp(os.stat(abs_fp))):
                    return False
                if sha or not _POSIX_CHANGE_TIME:
                    if hashlib.sha256(Path(abs_fp).read_bytes()).hexdigest() != sha:
                        return False
        except OSError:
            return False
        return True

    def save_facts(
        self,
        root: Path,
        mode: str,
        config_digest: str,
        manifest_files: list[tuple[str, str]],
        manifest: list[list[Any]],
        facts: LayerFacts,
    ) -> None:
        """Persist LayerFacts only if their input snapshot is still current."""
        if self._parse_cache is None or not self._facts_inputs_match(manifest_files, manifest):
            return
        entry = self._facts_entry(root, mode, config_digest)
        meta = ["facts-2", __version__, list(sys.version_info[:3]), _code_map_digest(), mode, config_digest]
        try:
            atomic_write_text(
                entry,
                json.dumps([meta, manifest, serialize_layer_facts(facts)], separators=(",", ":")),
                fsync=False,
            )
        except OSError:
            pass
