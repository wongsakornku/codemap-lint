"""Resolve Robot resource imports, local library keywords, and HTTP requests."""
from __future__ import annotations

import ast
import re
from collections import defaultdict
from collections.abc import Iterator
from functools import lru_cache
from ipaddress import ip_address
from pathlib import Path
from typing import TYPE_CHECKING
from urllib.parse import urljoin, urlsplit

from code_map.core.constants import HTTP_VERBS
from code_map.core.models import ApiCall, DiscoveredFiles, LayerFacts
from code_map.frameworks.common import normalize_api_path
from code_map.parsers.robot import RobotCall, keyword_spellings, robot_name

if TYPE_CHECKING:
    from code_map.core.cache import FileCache

_VARIABLE = re.compile(r"(?<!\\)\$\{([^{}]+)\}")
_DYNAMIC = re.compile(r"[$@&%]\{")
_CURDIR = re.compile(r"\$\{CURDIR\}", re.IGNORECASE)
_YAML_SCALAR = re.compile(r"""([\w.-]+):[ \t]+(?:"([^"\\]*)"|'([^']*)'|([^#\s][^#]*?))[ \t]*(?:\s+#.*)?$""")
_HTTP_KEYWORDS = {
    robot_name(f"{verb}{suffix}"): (verb, bool(suffix))
    for verb in HTTP_VERBS for suffix in ("", " On Session", " Request")
}


def _yaml_strings(lines: list[str]) -> dict[str, str]:
    # shortcut: plain, flat YAML strings only; use a YAML parser if structured variables are needed.
    values = {}
    for line in lines:
        match = _YAML_SCALAR.fullmatch(line)
        if match:
            key, double, single, plain = match.groups()
            value = double if double is not None else single if single is not None else plain
            if plain is None or not value.startswith(("[", "{", "|", ">", "!", "&", "*")):
                values[robot_name(key)] = value
    return values


def _python_keywords(path: Path, cache: FileCache) -> dict[str, set[int]]:
    tree = cache.parse_ast(str(path))
    if not isinstance(tree, ast.Module):
        return {}
    classes = [node for node in tree.body if isinstance(node, ast.ClassDef) and node.name == path.stem]
    body = classes[0].body if classes else tree.body
    auto = not any(
        isinstance(node, ast.Assign) and isinstance(node.value, ast.Constant) and node.value.value is False
        and any(isinstance(target, ast.Name) and target.id == "ROBOT_AUTO_KEYWORDS" for target in node.targets)
        for node in body
    )
    result: dict[str, set[int]] = defaultdict(set)
    for node in body:
        if not isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            continue
        name = node.name if auto and not node.name.startswith("_") else ""
        for decorator in node.decorator_list:
            func = decorator.func if isinstance(decorator, ast.Call) else decorator
            if isinstance(func, ast.Name):
                tag = func.id
            else:
                tag = func.attr if isinstance(func, ast.Attribute) else ""
            if tag == "not_keyword":
                name = ""
                break
            if tag == "keyword":
                value = None
                if isinstance(decorator, ast.Call):
                    value = decorator.args[0] if decorator.args else next(
                        (kw.value for kw in decorator.keywords if kw.arg == "name"), None,
                    )
                name = value.value if isinstance(value, ast.Constant) and isinstance(value.value, str) else node.name
        if name:
            result[robot_name(name)].add(node.lineno)
    return result


def _embedded_matches(parts: tuple[str, ...], name: str) -> bool:
    if not name.startswith(parts[0]) or not name.endswith(parts[-1]):
        return False
    start, stop = len(parts[0]), len(name) - len(parts[-1])
    for part in parts[1:-1]:
        index = name.find(part, start + 1, stop)
        if index < 0:
            return False
        start = index + len(part)
    return start < stop


class _KeywordIndex:
    def __init__(self) -> None:
        self.named: dict[str, set[tuple[Path, int]]] = defaultdict(set)
        self.embedded: dict[str, list[tuple[tuple[str, ...], Path, int]]] = defaultdict(list)

    def add(self, path: Path, name: str, line: int) -> None:
        qualifier = robot_name(path.stem) + "."
        variables = _VARIABLE.findall(name)
        if not variables:
            key = robot_name(name)
            self.named[key].add((path, line))
            self.named[qualifier + key].add((path, line))
        elif all(":" not in var for var in variables):
            # shortcut: default embedded patterns only; custom patterns need a Robot-compatible matcher.
            parts = tuple(robot_name(part) for part in _VARIABLE.split(name)[::2])
            self.embedded[parts[0][:1]].append((parts, path, line))
            qualified = (qualifier + parts[0], *parts[1:])
            self.embedded[qualifier[:1]].append((qualified, path, line))

    def merge(self, other: _KeywordIndex) -> None:
        for name, targets in other.named.items():
            self.named[name].update(targets)
        for prefix, entries in other.embedded.items():
            self.embedded[prefix].extend(entries)

    def targets(self, key: str) -> set[tuple[Path, int]]:
        return self.named.get(key) or {
            (path, line) for prefix in {key[:1], ""}
            for parts, path, line in self.embedded.get(prefix, ())
            if _embedded_matches(parts, key)
        }


class RobotProject:
    def __init__(self, discovered: DiscoveredFiles, root: Path, cache: FileCache) -> None:
        self.sources = {Path(fp).relative_to(root): cache.read_robot(fp) for fp in discovered.robot_files}
        self._resources: dict[Path, list[Path]] = defaultdict(list)
        self._libraries: dict[Path, list[tuple[str, Path]]] = defaultdict(list)
        self._requests: dict[Path, set[str]] = defaultdict(set)
        self._variables: dict[Path, list[dict[str, str]]] = defaultdict(list)
        self._keywords: dict[Path, _KeywordIndex] = {}
        self._python: dict[Path, dict[str, set[int]]] = {}
        self._indexes: dict[frozenset[Path], _KeywordIndex] = {}
        self._index_by_file: dict[Path, _KeywordIndex] = {}
        self._scopes: dict[Path, tuple[Path, ...]] = {}
        self._request_aliases: dict[Path, set[str]] = {}
        source_paths = set(self.sources)
        py_paths = {Path(fp).relative_to(root) for fp in discovered.py_files + discovered.py_test_files}
        yaml_paths = {Path(fp).relative_to(root) for fp in discovered.all_files if fp.endswith((".yaml", ".yml"))}
        yaml_values: dict[Path, dict[str, str]] = {}

        @lru_cache(maxsize=None)
        def local(path: Path, name: str) -> Path | None:
            return self._local_path(root, path, name)

        for path, source in self.sources.items():
            self._variables[path].append(source.variables)
            for item in source.definitions:
                if item.kind == "robot_keyword":
                    if path not in self._keywords:
                        self._keywords[path] = _KeywordIndex()
                    self._keywords[path].add(path, item.name, item.start_line)
            for imp in source.imports:
                if imp.kind == "library" and robot_name(imp.name) == "requestslibrary":
                    self._requests[path].add(robot_name(imp.alias or imp.name))
                    continue
                target = local(path, imp.name)
                if imp.kind == "resource" and target in source_paths:
                    self._resources[path].append(target)
                elif imp.kind == "library" and target in py_paths:
                    if target not in self._python:
                        self._python[target] = _python_keywords(root / target, cache)
                    self._libraries[path].append((robot_name(imp.alias or target.stem), target))
                elif imp.kind == "variables" and target in yaml_paths:
                    if target not in yaml_values:
                        yaml_values[target] = _yaml_strings(cache.read_lines(str(root / target)))
                    self._variables[path].append(yaml_values[target])

    @staticmethod
    def _local_path(root: Path, source: Path, name: str) -> Path | None:
        name = _CURDIR.sub(lambda _: str(root / source.parent), name)
        if _DYNAMIC.search(name):
            return None
        try:
            return (root / source.parent / name).resolve().relative_to(root)
        except (OSError, RuntimeError, ValueError):
            return None

    @property
    def python_libraries(self) -> dict[Path, dict[str, set[int]]]:
        return self._python

    def scope(self, path: Path) -> tuple[Path, ...]:
        if path not in self._scopes:
            seen = {path}
            order = [path]
            for current in order:
                for imp in self._resources[current]:
                    if imp not in seen:
                        seen.add(imp)
                        order.append(imp)
            self._scopes[path] = tuple(order)
        return self._scopes[path]

    def _index(self, path: Path) -> _KeywordIndex:
        if path not in self._index_by_file:
            paths = frozenset(fp for fp in self.scope(path) if fp in self._keywords)
            if paths not in self._indexes:
                index = _KeywordIndex()
                for fp in paths:
                    index.merge(self._keywords[fp])
                self._indexes[paths] = index
            self._index_by_file[path] = self._indexes[paths]
        return self._index_by_file[path]

    def keyword_targets(self, path: Path, name: str) -> set[tuple[Path, int]]:
        index = self._index(path)
        local = self._keywords.get(path)
        for spelling in keyword_spellings(name):
            key = robot_name(spelling)
            if _DYNAMIC.search(key):
                continue
            if local is not None and (targets := local.targets(key)):
                return targets
            if targets := index.targets(key):
                return targets
            libraries = {
                (target, line)
                for parent in self.scope(path) for alias, target in self._libraries[parent]
                for line in self._python[target].get(key.removeprefix(f"{alias}."), ())
            }
            if libraries:
                return libraries
        return set()

    def _request_call(self, path: Path, name: str) -> str:
        if path not in self._request_aliases:
            self._request_aliases[path] = set().union(*(self._requests[fp] for fp in self.scope(path)))
        aliases = self._request_aliases[path]
        if not aliases:
            return ""
        for spelling in keyword_spellings(name):
            key = robot_name(spelling)
            qualifier, dot, keyword = key.rpartition(".")
            if (not dot or qualifier in aliases) and (keyword == "createsession" or keyword in _HTTP_KEYWORDS):
                # Robot user keywords can shadow library keywords.
                return "" if self.keyword_targets(path, name) else keyword
        return ""

    def calls(self, path: Path) -> Iterator[RobotCall]:
        shadowed: dict[str, bool] = {}
        for call in self.sources[path].calls:
            for wrapper in call.wrappers:
                if wrapper not in shadowed:
                    qualified = robot_name(keyword_spellings(wrapper)[-1]).startswith("builtin.")
                    shadowed[wrapper] = not qualified and bool(self.keyword_targets(path, wrapper))
                if shadowed[wrapper]:
                    break
            else:
                yield call

    def _value(self, path: Path, owner: int, text: str) -> str:
        def replace(match: re.Match[str]) -> str:
            key = robot_name(match[1])
            if key in self.sources[path].bindings.get(owner, ()):
                return match[0]
            if key == "empty":
                return ""
            local = self.sources[path].variables
            if key in local:
                return local[key]
            values = {mapping[key] for parent in self.scope(path) for mapping in self._variables[parent] if key in mapping}
            return next(iter(values)) if len(values) == 1 else match[0]

        return _VARIABLE.sub(replace, text)

    def requests(self, path: Path) -> list[ApiCall]:
        source = self.sources[path]
        owners = {item.start_line: item.name for item in source.definitions}
        sessions: dict[tuple[int, str], set[str]] = defaultdict(set)
        requests = []
        for call in sorted(self.calls(path), key=lambda call: call.phase):
            keyword = self._request_call(path, call.name)
            if not keyword:
                continue
            if keyword == "createsession":
                alias = self._value(path, call.owner, _argument(call, "alias", 0))
                if alias and not _DYNAMIC.search(alias):
                    key = (call.owner, alias)
                    url = self._value(path, call.owner, _argument(call, "url", 1))
                    if call.conditional:
                        prior = sessions.get(key) or sessions.get((0, alias), {""})
                        sessions[key] = prior | {url}
                    else:
                        sessions[key] = {url}
                continue
            method, on_session = _HTTP_KEYWORDS[keyword]
            is_legacy = keyword.endswith("request")
            raw = _argument(call, "uri" if is_legacy else "url", int(on_session))
            url = self._value(path, call.owner, raw)
            base = ""
            origin_dynamic = False
            if on_session and not url.lower().startswith(("http://", "https://", "//")):
                alias = self._value(path, call.owner, _argument(call, "alias", 0))
                bases = sessions.get((call.owner, alias)) or sessions.get((0, alias), set())
                if len(bases) == 1:
                    base = next(iter(bases))
                origin_dynamic = not _valid_session_base(base)
            norm, host, relative, dynamic = _destination(url, base if not origin_dynamic else "", on_session)
            requests.append(ApiCall(
                raw, norm, method, path.as_posix(), call.line, "robot",
                enclosing_fn=owners.get(call.owner, ""), is_relative=relative, dynamic=dynamic,
                host=host, origin_dynamic=origin_dynamic,
                wrapper=call.name, unresolved_arguments=() if norm else ("path",),
            ))
        return requests


def _argument(call: RobotCall, name: str, position: int) -> str:
    for arg in call.args:
        key, sep, value = arg.partition("=")
        if sep and key == name:
            return value
    if position >= len(call.args):
        return ""
    arg = call.args[position]
    if re.match(r"^[a-z_]\w*=", arg):
        return ""
    return arg


def _valid_session_base(base: str) -> bool:
    try:
        parts = urlsplit(base)
        return parts.scheme in ("http", "https") and bool(parts.hostname) and not _DYNAMIC.search(base)
    except ValueError:
        return False


def _destination(url: str, base: str, on_session: bool) -> tuple[str, str, bool, bool]:
    if not url or _DYNAMIC.match(url):
        return "", "", not base, False
    try:
        if base and not url.lower().startswith(("http://", "https://", "//")):
            url = urljoin(base if base.endswith("/") else base + "/", url.removeprefix("/"))
        parts = urlsplit(url)
        host = parts.hostname or ""
    except ValueError:
        return "", "", False, False
    if parts.scheme and parts.scheme not in ("http", "https"):
        return "", "", False, False
    if (parts.scheme and not host) or _DYNAMIC.search(host) or not (host or on_session):
        return "", "", not host, False
    path = parts.path or "/"
    if not path.startswith("/"):
        path = "/" + path
    return normalize_api_path(path), host, not host, bool(_DYNAMIC.search(path))


def is_local_robot_request(call: ApiCall) -> bool:
    if call.origin_dynamic or call.unresolved_arguments:
        return False
    if call.is_relative or call.host == "localhost":
        return True
    try:
        return ip_address(call.host).is_loopback
    except ValueError:
        return False


def extract_robot_facts(discovered: DiscoveredFiles, root: Path, cache: FileCache) -> LayerFacts:
    project = cache.robot_project(discovered, root)
    return LayerFacts(api_calls=[call for path in project.sources for call in project.requests(path)])


def robot_node_id(path: str, line: int) -> str:
    return f"robot:{path}:{line}"
