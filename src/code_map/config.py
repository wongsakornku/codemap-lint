"""Optional configuration loader supporting .codemap.toml and pyproject.toml [tool.codemap]."""
from __future__ import annotations

import re
import tomllib
from pathlib import Path
from typing import Any

from code_map.core.models import (
    DocsConfig,
    DuplicateHelpersConfig,
    ProjectConfig,
    ServiceConfig,
    SettingsConfig,
)


def _str_tuple(val: Any, default: tuple[str, ...] = ()) -> tuple[str, ...]:
    if not val:
        return default
    if isinstance(val, (list, tuple)):
        return tuple(str(x) for x in val if str(x).strip())
    return default


def _parse_config_dict(raw: dict[str, Any]) -> ProjectConfig:
    proj = raw.get("project") or {}
    exclude = _str_tuple(proj.get("exclude"))
    api_prefixes = _str_tuple(proj.get("api_prefixes"), default=("/api/",))
    raw_max_bytes = proj.get("max_file_bytes")
    max_file_bytes = int(raw_max_bytes) if isinstance(raw_max_bytes, int) and not isinstance(raw_max_bytes, bool) and raw_max_bytes >= 0 else 512 * 1024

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
    )


def load_config(root: Path, config_path: Path | None = None) -> ProjectConfig:
    """Load configuration from an explicit path, .codemap.toml, or pyproject.toml [tool.codemap]."""
    if config_path is not None:
        with open(config_path, "rb") as f:
            data = tomllib.load(f)
        if not isinstance(data, dict):
            return ProjectConfig()
        if config_path.name == "pyproject.toml":
            tool_cfg = (data.get("tool") or {}).get("codemap")
            return _parse_config_dict(tool_cfg if isinstance(tool_cfg, dict) else {})
        return _parse_config_dict(data)

    codemap_toml = root / ".codemap.toml"
    if codemap_toml.is_file():
        with open(codemap_toml, "rb") as f:
            data = tomllib.load(f)
        return _parse_config_dict(data if isinstance(data, dict) else {})

    pyproject = root / "pyproject.toml"
    if pyproject.is_file():
        with open(pyproject, "rb") as f:
            data = tomllib.load(f)
        tool_cfg = (data.get("tool") or {}).get("codemap") if isinstance(data, dict) else None
        if isinstance(tool_cfg, dict):
            return _parse_config_dict(tool_cfg)

    return ProjectConfig()
