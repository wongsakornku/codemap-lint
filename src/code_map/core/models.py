"""Core data models and intermediate representation (LayerFacts) for codemap."""
from __future__ import annotations

from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Literal

from code_map.core.constants import (
    DEFAULT_API_PREFIXES,
    DEFAULT_MAX_FILE_BYTES,
    DEFAULT_OUTPUT_LIMIT,
)

Confidence = Literal["high", "medium", "low"]


@dataclass(frozen=True, slots=True)
class Diagnostic:
    """Non-fatal parser, IO, plugin, or adapter diagnostic."""

    code: str
    severity: str  # "warning" | "error" | "info"
    message: str
    file: str = ""
    line: int = 0
    producer: str = ""

    def to_dict(self) -> dict[str, Any]:
        out: dict[str, Any] = {
            "code": self.code,
            "severity": self.severity,
            "message": self.message,
        }
        if self.file:
            out["file"] = self.file
        if self.line > 0:
            out["line"] = self.line
        if self.producer:
            out["producer"] = self.producer
        return out


@dataclass(frozen=True, slots=True)
class Location:
    """Source location with optional enclosing function/method name."""

    file: str
    line: int
    enclosing_fn: str = ""

    def to_dict(self) -> dict[str, Any]:
        out: dict[str, Any] = {"file": self.file, "line": self.line}
        if self.enclosing_fn:
            out["fn"] = self.enclosing_fn
        return out


@dataclass(frozen=True, slots=True)
class GoCall:
    source: str
    target: str
    site: Location


@dataclass(frozen=True, slots=True)
class OutlineItem:
    """Single symbol or structural landmark entry in --outline."""

    kind: str
    name: str
    start_line: int
    end_line: int
    extra: str = ""
    suspend: bool = False
    operators: tuple[dict[str, Any], ...] = ()
    signature: str = ""
    doc: str = ""
    emits: tuple[str, ...] = ()

    @property
    def lines(self) -> str:
        if self.end_line > self.start_line:
            return f"{self.start_line}-{self.end_line}"
        return str(self.start_line)

    def to_dict(self) -> dict[str, Any]:
        out: dict[str, Any] = {"kind": self.kind, "name": self.name, "lines": self.lines}
        if self.suspend:
            out["suspend"] = True
        if self.operators:
            out["operators"] = list(self.operators)
        if self.extra:
            out["route"] = self.extra
        if self.signature:
            out["signature"] = self.signature
        if self.doc:
            out["doc"] = self.doc
        if self.emits:
            out["emits"] = list(self.emits)
        return out


@dataclass(frozen=True, slots=True)
class RouteDef:
    """Backend HTTP/WebSocket route definition."""

    method: str
    path: str
    norm: str
    file: str
    line: int
    service: str = ""
    mount_unresolved: bool = False
    handler: str = ""
    accept: str = ""
    order: int = 0
    handler_line: int = 0
    handler_end_line: int = 0
    confidence: str = "high"
    go_handler: str = ""

    def to_dict(self) -> dict[str, Any]:
        out: dict[str, Any] = {
            "method": self.method,
            "path": self.path,
            "norm": self.norm,
            "file": self.file,
            "line": self.line,
        }
        if self.service:
            out["service"] = self.service
        if self.accept:
            out["accept"] = self.accept
        if self.order:
            out["order"] = self.order
        if self.handler:
            out["handler"] = self.handler
        if self.handler_line:
            out["handler_line"] = self.handler_line
        if self.mount_unresolved:
            out["mount_unresolved"] = True
        if self.confidence != "high":
            out["confidence"] = self.confidence
        return out


@dataclass(frozen=True, slots=True)
class ApiCall:
    """Frontend or client API call / URL literal reference."""

    raw: str
    norm: str
    method: str | None
    file: str
    line: int
    via: str
    enclosing_fn: str = ""
    is_relative: bool = True
    dynamic: bool = False
    host: str = ""
    origin_dynamic: bool = False
    wrapper: str = ""
    unresolved_arguments: tuple[str, ...] = ()
    confidence: str = "high"

    @property
    def effective_confidence(self) -> str:
        """Computed confidence grade for static route/wiring resolution."""
        if self.confidence in ("low", "medium"):
            return self.confidence
        if self.origin_dynamic or self.unresolved_arguments:
            return "low"
        if self.dynamic or self.via in ("ref", "path_ref") or "{}" in self.norm or "{*" in self.norm:
            return "medium"
        return "high"

    def to_dict(self) -> dict[str, Any]:
        out: dict[str, Any] = {
            "file": self.file,
            "line": self.line,
            "raw": self.raw,
            "norm": self.norm,
            "via": self.via,
            "confidence": self.effective_confidence,
        }
        if self.method is not None:
            out["method"] = self.method
        if self.host:
            out["host"] = self.host
        if self.origin_dynamic:
            out["origin_dynamic"] = True
        if self.dynamic:
            out["dynamic"] = True
        if self.enclosing_fn:
            out["fn"] = self.enclosing_fn
        if self.wrapper:
            out["wrapper"] = self.wrapper
        if self.unresolved_arguments:
            out["unresolved_arguments"] = list(self.unresolved_arguments)
        return out


@dataclass(frozen=True, slots=True)
class Finding:
    """Single lint/contract check finding."""

    rule_id: str
    severity: str  # "error" | "info"
    message: str
    location: Location | None = None
    meta: dict[str, Any] = field(default_factory=dict)


@dataclass(slots=True)
class LayerFacts:
    """Language-agnostic intermediate representation shared between adapters and checkers."""

    routes: list[RouteDef] = field(default_factory=list)
    maven: list[dict[str, Any]] = field(default_factory=list)
    webclient: list[dict[str, Any]] = field(default_factory=list)
    unresolved_routes: list[dict[str, Any]] = field(default_factory=list)
    proxy_prefixes: set[str] = field(default_factory=set)
    api_calls: list[ApiCall] = field(default_factory=list)
    go_definitions: dict[str, list[Location]] = field(default_factory=dict)
    go_calls: list[GoCall] = field(default_factory=list)
    dom_defs: dict[str, list[Location]] = field(default_factory=dict)
    dom_refs: dict[str, list[Location]] = field(default_factory=dict)
    dom_fallback_groups: dict[tuple[str, int], tuple[str, ...]] = field(default_factory=dict)
    event_refs: dict[str, list[Location]] = field(default_factory=dict)
    handler_defs: dict[str, list[Location]] = field(default_factory=dict)
    window_defs: dict[str, list[Location]] = field(default_factory=dict)
    window_used: set[str] = field(default_factory=set)
    env_reads: dict[str, list[Location]] = field(default_factory=dict)
    env_decls: dict[str, list[Location]] = field(default_factory=dict)
    env_sh: dict[str, list[Location]] = field(default_factory=dict)
    config_defs: set[str] = field(default_factory=set)
    config_reads: dict[str, list[dict[str, Any]]] = field(default_factory=dict)
    config_strict_reads: set[str] = field(default_factory=set)
    config_ui: dict[str, list[Location]] = field(default_factory=dict)
    config_used_keys: set[str] = field(default_factory=set)
    config_typo_candidates: dict[str, list[Location]] = field(default_factory=dict)
    template_includes: list[dict[str, Any]] = field(default_factory=list)
    py_top_defs: dict[str, list[Location]] = field(default_factory=dict)
    js_defs: dict[str, list[Location]] = field(default_factory=dict)
    py_path_refs: list[Location] = field(default_factory=list)
    diagnostics: list[Diagnostic] = field(default_factory=list)

    def merge(self, other: LayerFacts) -> None:
        """Merge facts from another adapter into this instance."""
        self.routes.extend(other.routes)
        self.maven.extend(other.maven)
        self.webclient.extend(other.webclient)
        self.unresolved_routes.extend(other.unresolved_routes)
        self.proxy_prefixes.update(other.proxy_prefixes)
        self.api_calls.extend(other.api_calls)
        self.go_calls.extend(other.go_calls)
        self.template_includes.extend(other.template_includes)
        self.py_path_refs.extend(other.py_path_refs)
        self.diagnostics.extend(other.diagnostics)
        self.window_used.update(other.window_used)
        self.config_defs.update(other.config_defs)
        self.config_strict_reads.update(other.config_strict_reads)
        self.config_used_keys.update(other.config_used_keys)
        self.dom_fallback_groups.update(other.dom_fallback_groups)
        for attr in (
            "dom_defs",
            "go_definitions",
            "dom_refs",
            "event_refs",
            "handler_defs",
            "window_defs",
            "env_reads",
            "env_decls",
            "env_sh",
            "config_reads",
            "config_ui",
            "config_typo_candidates",
            "py_top_defs",
            "js_defs",
        ):
            target = getattr(self, attr)
            for k, v in getattr(other, attr).items():
                target.setdefault(k, []).extend(v)


@dataclass(frozen=True, slots=True)
class ServiceConfig:
    """Optional service boundary definition for cross-port / multi-server checking."""

    name: str
    route_files: tuple[str, ...] = ()
    web_files: tuple[str, ...] = ()


@dataclass(frozen=True, slots=True)
class SettingsConfig:
    """Opt-in static config/settings key contract settings."""

    sources: tuple[str, ...] = ()
    strict_getters: tuple[str, ...] = ()


@dataclass(frozen=True, slots=True)
class DuplicateHelpersConfig:
    """Opt-in canonical helper ownership mapping."""

    python: dict[str, str] = field(default_factory=dict)
    js: dict[str, tuple[str, ...]] = field(default_factory=dict)


@dataclass(frozen=True, slots=True)
class DocsConfig:
    """Configuration for --check-docs."""

    files: tuple[str, ...] = (
        "AGENTS.md",
        "CLAUDE.md",
        ".cursorrules",
        "docs/*.md",
        ".claude/skills/**/*.md",
    )
    ignore_tokens: tuple[str, ...] = ()
    history_patterns: tuple[str, ...] = ()


@dataclass(frozen=True, slots=True)
class HttpWrapper:
    """Positional HTTP arguments on a project's imported JavaScript function."""

    module: str
    symbol: str
    method_arg: int
    path_arg: int


@dataclass(frozen=True, slots=True)
class ProjectConfig:
    """Resolved codemap configuration."""

    exclude: tuple[str, ...] = ()
    api_prefixes: tuple[str, ...] = DEFAULT_API_PREFIXES
    max_file_bytes: int = DEFAULT_MAX_FILE_BYTES
    settings: SettingsConfig = field(default_factory=SettingsConfig)
    services: tuple[ServiceConfig, ...] = ()
    duplicate_helpers: DuplicateHelpersConfig = field(default_factory=DuplicateHelpersConfig)
    docs: DocsConfig = field(default_factory=DocsConfig)
    baseline: dict[str, set[str]] = field(default_factory=dict)
    external_api: dict[str, str] = field(default_factory=dict)
    output_limit: int = DEFAULT_OUTPUT_LIMIT
    http_wrappers: tuple[HttpWrapper, ...] = ()
    source: Path | None = None


@dataclass(slots=True)
class DiscoveredFiles:
    """Files discovered in a project root, categorized by role."""

    py_files: list[str] = field(default_factory=list)
    py_test_files: list[str] = field(default_factory=list)
    html_files: list[str] = field(default_factory=list)
    js_files: list[str] = field(default_factory=list)
    js_non_vendor_files: list[str] = field(default_factory=list)
    ts_files: list[str] = field(default_factory=list)
    ts_test_files: list[str] = field(default_factory=list)
    java_files: list[str] = field(default_factory=list)
    java_test_files: list[str] = field(default_factory=list)
    go_files: list[str] = field(default_factory=list)
    go_test_files: list[str] = field(default_factory=list)
    rust_files: list[str] = field(default_factory=list)
    rust_test_files: list[str] = field(default_factory=list)
    jsp_files: list[str] = field(default_factory=list)
    spring_config_files: list[str] = field(default_factory=list)
    css_files: list[str] = field(default_factory=list)
    env_files: list[str] = field(default_factory=list)
    shell_files: list[str] = field(default_factory=list)
    doc_files: list[str] = field(default_factory=list)
    robot_files: list[str] = field(default_factory=list)
    other_files: list[str] = field(default_factory=list)
    all_files: list[str] = field(default_factory=list)
    skipped_oversized: list[str] = field(default_factory=list)

    @property
    def web_files(self) -> list[str]:
        return self.html_files + self.js_files + self.ts_files + self.jsp_files

    @property
    def all_test_files(self) -> list[str]:
        return self.py_test_files + self.ts_test_files + self.java_test_files + self.go_test_files + self.rust_test_files
