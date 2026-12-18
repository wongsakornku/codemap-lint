"""Optional configuration loader supporting .codemap.toml and pyproject.toml [tool.codemap]."""
from __future__ import annotations

import re
import tomllib
from dataclasses import replace
from pathlib import Path, PurePosixPath
from typing import Any

from code_map.core.constants import (
    CONFIG_FILENAME,
    DEFAULT_API_PREFIXES,
    DEFAULT_MAX_FILE_BYTES,
    DEFAULT_OUTPUT_LIMIT,
    JS_TS_EXTS,
    PYPROJECT_FILENAME,
)
from code_map.core.models import (
    DocsConfig,
    DuplicateHelpersConfig,
    HttpWrapper,
    ProjectConfig,
    ServiceConfig,
    SettingsConfig,
)
from code_map.parsers.js_source import is_identifier


def _str_tuple(val: Any, default: tuple[str, ...] = ()) -> tuple[str, ...]:
    if not val:
        return default
    if isinstance(val, (list, tuple)):
        return tuple(str(x) for x in val if str(x).strip())
    return default


def _parse_config_dict(raw: dict[str, Any]) -> ProjectConfig:
    proj = raw.get("project") or {}
    exclude = _str_tuple(proj.get("exclude"))
    api_prefixes = _str_tuple(proj.get("api_prefixes"), default=DEFAULT_API_PREFIXES)
    raw_max_bytes = proj.get("max_file_bytes")
    max_file_bytes = int(raw_max_bytes) if isinstance(raw_max_bytes, int) and not isinstance(raw_max_bytes, bool) and raw_max_bytes >= 0 else DEFAULT_MAX_FILE_BYTES

    st_raw = raw.get("settings") or {}
    settings = SettingsConfig(
        sources=_str_tuple(st_raw.get("sources")),
        strict_getters=_str_tuple(st_raw.get("strict_getters")),
    )

    services: list[ServiceConfig] = []
    for svc in raw.get("services") or []:
        if isinstance(svc, dict) and svc.get("name"):
            services.append(
                ServiceConfig(
                    name=str(svc["name"]),
                    route_files=_str_tuple(svc.get("route_files")),
                    web_files=_str_tuple(svc.get("web_files")),
                )
            )

    dup_raw = raw.get("duplicate_helpers") or {}
    dup_py = {str(k): str(v) for k, v in (dup_raw.get("python") or {}).items()}
    dup_js: dict[str, tuple[str, ...]] = {}
    for k, v in (dup_raw.get("js") or {}).items():
        if isinstance(v, str):
            dup_js[str(k)] = (v,)
        elif isinstance(v, list):
            dup_js[str(k)] = tuple(str(x) for x in v)
    dup_cfg = DuplicateHelpersConfig(python=dup_py, js=dup_js)

    docs_raw = raw.get("docs") or {}
    default_doc_files = DocsConfig().files
    docs = DocsConfig(
        files=_str_tuple(docs_raw.get("files"), default=default_doc_files),
        ignore_tokens=_str_tuple(docs_raw.get("ignore_tokens")),
        history_patterns=_str_tuple(docs_raw.get("history_patterns")),
    )
    if docs.history_patterns:
        try:
            re.compile("|".join(docs.history_patterns), re.I)
        except re.error as exc:
            raise ValueError(f"invalid docs.history_patterns regex: {exc}") from exc

    baseline_raw = raw.get("baseline") or {}
    baseline: dict[str, set[str]] = {}
    if isinstance(baseline_raw, dict):
        for k, v in baseline_raw.items():
            if isinstance(v, list):
                baseline[str(k)] = {str(x) for x in v}

    external_api = raw.get("external_api", {})
    if not isinstance(external_api, dict):
        raise ValueError("external_api must be a table of request signatures and service names")
    for signature, target in external_api.items():
        method, space, path = signature.partition(" ")
        if not space:
            path = method
        if (
            (space and (not method.isascii() or not method.isalpha() or not method.isupper()))
            or not path.startswith("/") or path.startswith("//")
            or any(ch.isspace() or ch in "?#*" for ch in path)
            or not isinstance(target, str) or not target.strip()
        ):
            raise ValueError("external_api entries must use an exact path or 'METHOD /path' and a service name")

    output = raw.get("output", {})
    if not isinstance(output, dict) or any(key != "limit" for key in output):
        raise ValueError("output must be a table with an optional limit")
    output_limit = output.get("limit", DEFAULT_OUTPUT_LIMIT)
    if type(output_limit) is not int or output_limit < 0:
        raise ValueError("output.limit must be a non-negative integer")

    wrappers = raw.get("wrappers", {})
    if not isinstance(wrappers, dict) or any(key != "http" for key in wrappers) or not isinstance(wrappers.get("http", []), list):
        raise ValueError("wrappers.http must be an array of tables")
    http_wrappers = []
    seen_wrappers = set()
    for rule in wrappers.get("http", []):
        if not isinstance(rule, dict) or rule.keys() != {"module", "symbol", "method_arg", "path_arg"}:
            raise ValueError("each wrappers.http entry requires module, symbol, method_arg and path_arg")
        module, symbol, method_arg, path_arg = (rule[key] for key in ("module", "symbol", "method_arg", "path_arg"))
        if not isinstance(module, str) or not isinstance(symbol, str) or not is_identifier(symbol):
            raise ValueError("wrappers.http requires a project-relative module path and an exported symbol")
        relative = PurePosixPath(module)
        if (
            relative.is_absolute() or ".." in relative.parts or "\\" in module
            or relative.suffix not in JS_TS_EXTS
        ):
            raise ValueError("wrappers.http module must be a project-relative JS or TS file")
        if type(method_arg) is not int or type(path_arg) is not int or min(method_arg, path_arg) < 0 or method_arg == path_arg:
            raise ValueError("wrappers.http argument positions must be distinct non-negative integers")
        key = (relative.as_posix(), symbol)
        if key in seen_wrappers:
            raise ValueError(f"duplicate wrappers.http entry for {key[0]}:{symbol}")
        seen_wrappers.add(key)
        http_wrappers.append(HttpWrapper(key[0], symbol, method_arg, path_arg))

    return ProjectConfig(
        exclude=exclude,
        api_prefixes=api_prefixes,
        max_file_bytes=max_file_bytes,
        settings=settings,
        services=tuple(services),
        duplicate_helpers=dup_cfg,
        docs=docs,
        baseline=baseline,
        external_api=external_api,
        output_limit=output_limit,
        http_wrappers=tuple(http_wrappers),
    )


def _pyproject_section(data: dict[str, Any]) -> dict[str, Any] | None:
    tool = data.get("tool", {})
    if not isinstance(tool, dict):
        raise ValueError("pyproject.toml tool must be a table")
    section = tool.get("codemap")
    if section is not None and not isinstance(section, dict):
        raise ValueError("pyproject.toml tool.codemap must be a table")
    return section


def load_config(root: Path, config_path: Path | None = None) -> ProjectConfig:
    """Load configuration from an explicit path, .codemap.toml, or pyproject.toml [tool.codemap]."""
    if config_path is not None:
        with open(config_path, "rb") as f:
            data = tomllib.load(f)
        if config_path.name == PYPROJECT_FILENAME:
            data = _pyproject_section(data) or {}
        return replace(_parse_config_dict(data), source=config_path.resolve())

    codemap_toml = root / CONFIG_FILENAME
    if codemap_toml.is_file():
        return load_config(root, config_path=codemap_toml)

    pyproject = root / PYPROJECT_FILENAME
    if pyproject.is_file():
        with open(pyproject, "rb") as f:
            data = tomllib.load(f)
        tool_cfg = _pyproject_section(data)
        if tool_cfg is not None:
            return replace(_parse_config_dict(tool_cfg), source=pyproject.resolve())

    return ProjectConfig()
