"""Shared constants and configuration defaults across codemap."""
from __future__ import annotations

CONFIG_FILENAME = ".codemap.toml"
PYPROJECT_FILENAME = "pyproject.toml"

DEFAULT_API_PREFIXES: tuple[str, ...] = ("/api/",)
DEFAULT_MAX_FILE_BYTES: int = 512 * 1024
DEFAULT_OUTPUT_LIMIT: int = 40

JS_EXTS: tuple[str, ...] = (".js", ".mjs", ".cjs")
TS_EXTS: tuple[str, ...] = (".ts", ".tsx", ".jsx", ".cts", ".mts")
JS_TS_EXTS: tuple[str, ...] = JS_EXTS + TS_EXTS
HTML_EXTS: tuple[str, ...] = (".html", ".htm", ".jinja", ".jinja2", ".gohtml", ".tmpl", ".templ")
JSP_EXTS: tuple[str, ...] = (".jsp", ".jspx")
JVM_EXTS: tuple[str, ...] = (".java", ".kt")

ROBOT_EXTS: tuple[str, ...] = (".robot", ".resource")

HTTP_VERBS: frozenset[str] = frozenset({"GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"})
