"""Conformance tests covering every registered language and extension.

Mirrors the single-case-per-language contract so adding a new extension to
``src/code_map/core/constants.py`` or ``engine.py`` without a conformance case
fails immediately here instead of silently falling back or misreporting coverage.
"""
from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path

from code_map.core.constants import HTML_EXTS, JS_EXTS, JSP_EXTS, JVM_EXTS, TS_EXTS
from code_map.core.engine import CodeMapEngine
from tests.helpers import FakeRepoTestCase

# All extensions natively dispatched by CodeMapEngine._outline_file (no parser_fallback).
REGISTERED_EXTENSIONS: frozenset[str] = frozenset(
    (*JS_EXTS, *TS_EXTS, *HTML_EXTS, *JSP_EXTS, *JVM_EXTS, ".py", ".go", ".vue", ".sql", ".css")
)


@dataclass(frozen=True, slots=True)
class LanguageConformanceCase:
    """Minimal fixture proving outline, wiring/coverage, and optional SQL support."""

    extensions: tuple[str, ...]
    files: dict[str, str]
    outline_file: str
    expected_outline_names: tuple[str, ...]
    expected_check_coverage: str = "complete"
    expected_routes: tuple[str, ...] = ()
    expected_sql_lang: str | None = None
    expected_sql_coverage: str = "complete"
    # Optional minimal snippet per secondary extension to verify no parser_fallback.
    extra_outline_samples: tuple[tuple[str, str, str], ...] = ()


CONFORMANCE_CASES: dict[str, LanguageConformanceCase] = {
    "python": LanguageConformanceCase(
        extensions=(".py",),
        files={
            "app.py": (
                "from fastapi import FastAPI\n"
                "app = FastAPI()\n"
                "QUERY = 'SELECT id FROM items'\n"
                "@app.get('/api/items')\n"
                "def list_items():\n"
                "    return []\n"
            ),
            "web/app.js": "fetch('/api/items')\n",
        },
        outline_file="app.py",
        expected_outline_names=("list_items",),
        expected_routes=("GET /api/items",),
        expected_sql_lang="python",
    ),
    "go": LanguageConformanceCase(
        extensions=(".go",),
        files={
            "go.mod": "module example.com/app\n",
            "main.go": (
                "package main\n"
                'import "net/http"\n'
                'const listItemsSQL = "SELECT id FROM items"\n'
                "func listItems(w http.ResponseWriter, r *http.Request) {}\n"
                "func main() {\n"
                '\thttp.HandleFunc("GET /api/items", listItems)\n'
                "}\n"
            ),
            "web/app.js": "fetch('/api/items')\n",
        },
        outline_file="main.go",
        expected_outline_names=("listItems", "main"),
        expected_routes=("GET /api/items",),
        expected_sql_lang="go",
    ),
    "javascript": LanguageConformanceCase(
        extensions=JS_EXTS,
        files={
            "client.js": (
                "const SQL = 'SELECT id FROM items';\n"
                "export function loadItems() {\n"
                "  return fetch('/api/items');\n"
                "}\n"
            ),
            "server.py": (
                "from fastapi import FastAPI\n"
                "app = FastAPI()\n"
                "@app.get('/api/items')\n"
                "def list_items():\n"
                "    return []\n"
            ),
        },
        outline_file="client.js",
        expected_outline_names=("loadItems",),
        expected_routes=("GET /api/items",),
        expected_sql_lang="js",
        extra_outline_samples=(
            ("mod.mjs", "export function loadMjs() { return 1; }\n", "loadMjs"),
            ("mod.cjs", "function loadCjs() { return 1; }\nmodule.exports = { loadCjs };\n", "loadCjs"),
        ),
    ),
    "typescript": LanguageConformanceCase(
        extensions=TS_EXTS,
        files={
            "app/api/items/route.ts": (
                "const SQL = 'SELECT id FROM items';\n"
                "export async function GET() {\n"
                "  return Response.json([]);\n"
                "}\n"
            ),
            "app/page.tsx": (
                "export default function Page() {\n"
                "  fetch('/api/items');\n"
                "  return null;\n"
                "}\n"
            ),
        },
        outline_file="app/api/items/route.ts",
        expected_outline_names=("GET",),
        expected_routes=("GET /api/items",),
        expected_sql_lang="ts",
        extra_outline_samples=(
            ("comp.jsx", "export function Card() { return <div />; }\n", "Card"),
            ("types.cts", "export function readCts() { return 1; }\n", "readCts"),
            ("types.mts", "export function readMts() { return 1; }\n", "readMts"),
        ),
    ),
    "vue": LanguageConformanceCase(
        extensions=(".vue",),
        files={
            "src/ItemsView.vue": (
                "<template><section id=\"items-panel\"></section></template>\n"
                "<script setup lang=\"ts\">\n"
                "export function fetchItems() {\n"
                "  return fetch('/api/items');\n"
                "}\n"
                "</script>\n"
            ),
            "server.py": (
                "from fastapi import FastAPI\n"
                "app = FastAPI()\n"
                "@app.get('/api/items')\n"
                "def list_items():\n"
                "    return []\n"
            ),
        },
        outline_file="src/ItemsView.vue",
        expected_outline_names=("fetchItems",),
        expected_routes=("GET /api/items",),
    ),
    "html": LanguageConformanceCase(
        extensions=HTML_EXTS,
        files={
            "templates/index.html": (
                "<section id=\"items-panel\">\n"
                "  <button id=\"btn-load\">Load</button>\n"
                "</section>\n"
            ),
        },
        outline_file="templates/index.html",
        expected_outline_names=("#items-panel",),
        extra_outline_samples=(
            ("templates/a.htm", "<main id=\"main-panel\"></main>\n", "#main-panel"),
            ("templates/a.jinja", "{% include \"part.jinja\" %}\n", "part.jinja"),
            ("templates/a.jinja2", "{% extends \"base.jinja2\" %}\n", "base.jinja2"),
            ("templates/a.gohtml", "{{ template \"header\" . }}\n", "header"),
            ("templates/a.tmpl", "{{ block \"body\" . }}{{ end }}\n", "body"),
            ("templates/a.templ", "templ ItemsPage() {\n  <main id=\"items\"></main>\n}\n", "ItemsPage"),
        ),
    ),
    "jsp": LanguageConformanceCase(
        extensions=JSP_EXTS,
        files={
            "src/main/webapp/WEB-INF/items.jsp": (
                "<section id=\"items-panel\"></section>\n"
            ),
        },
        outline_file="src/main/webapp/WEB-INF/items.jsp",
        expected_outline_names=("#items-panel",),
        extra_outline_samples=(
            ("src/main/webapp/WEB-INF/items.jspx", "<main id=\"jspx-panel\"></main>\n", "#jspx-panel"),
        ),
    ),
    "java": LanguageConformanceCase(
        extensions=(".java",),
        files={
            "src/main/java/app/ItemController.java": (
                "package app;\n"
                "public class ItemController {\n"
                '    static final String SQL = "SELECT id FROM items";\n'
                '    @GetMapping("/api/items")\n'
                "    public String listItems() {\n"
                '        return "ok";\n'
                "    }\n"
                "}\n"
            ),
            "web/app.js": "fetch('/api/items')\n",
        },
        outline_file="src/main/java/app/ItemController.java",
        expected_outline_names=("ItemController", "ItemController.listItems"),
        expected_routes=("GET /api/items",),
        expected_sql_lang="java",
    ),
    "kotlin": LanguageConformanceCase(
        extensions=(".kt",),
        files={
            "src/main/kotlin/app/ItemController.kt": (
                "package app\n"
                "class ItemController {\n"
                '    val sql = "SELECT id FROM items"\n'
                '    @GetMapping("/api/items")\n'
                "    fun listItems(): String {\n"
                '        return "ok"\n'
                "    }\n"
                "}\n"
            ),
            "web/app.js": "fetch('/api/items')\n",
        },
        outline_file="src/main/kotlin/app/ItemController.kt",
        expected_outline_names=("ItemController", "ItemController.listItems"),
        expected_routes=("GET /api/items",),
        expected_sql_lang="kotlin",
    ),
    "sql": LanguageConformanceCase(
        extensions=(".sql",),
        files={
            "migrations/001_init.sql": (
                "CREATE TABLE items (\n"
                "    id INTEGER PRIMARY KEY\n"
                ");\n"
                "SELECT id FROM items;\n"
            ),
        },
        outline_file="migrations/001_init.sql",
        expected_outline_names=("items",),
        expected_sql_lang="sql",
    ),
    "css": LanguageConformanceCase(
        extensions=(".css",),
        files={
            "src/style.css": (
                "/* Layout */\n"
                "#items-panel {\n"
                "    color: #fff;\n"
                "}\n"
            ),
        },
        outline_file="src/style.css",
        expected_outline_names=("Layout", "#items-panel"),
        expected_sql_lang=None,
    ),
}


def _coverage_status(payload: dict) -> str:
    return payload.get("scan_coverage", {}).get("status", "complete")


class LanguageConformanceTests(FakeRepoTestCase):
    def test_conformance_covers_every_registered_extension(self) -> None:
        seen: dict[str, str] = {}
        duplicates: list[str] = []
        for lang, case in CONFORMANCE_CASES.items():
            for ext in case.extensions:
                if ext in seen:
                    duplicates.append(f"{ext} ({seen[ext]}, {lang})")
                seen[ext] = lang
        missing = sorted(REGISTERED_EXTENSIONS - set(seen))
        extra = sorted(set(seen) - REGISTERED_EXTENSIONS)
        self.assertEqual(duplicates, [], f"duplicate conformance extensions: {duplicates}")
        self.assertEqual(missing, [], f"registered extensions with no conformance case: {missing}")
        self.assertEqual(extra, [], f"conformance cases reference unregistered extensions: {extra}")

    def test_outline_and_no_fallback_for_every_extension(self) -> None:
        for lang, case in CONFORMANCE_CASES.items():
            with self.subTest(lang=lang):
                for rel, body in case.files.items():
                    self.write(f"{lang}/{rel}", body)
                for rel, body, _expected in case.extra_outline_samples:
                    self.write(f"{lang}/{rel}", body)
                covered = {Path(case.outline_file).suffix} | {
                    Path(rel).suffix for rel, _body, _expected in case.extra_outline_samples
                }
                # Any secondary extension in case.extensions must be exercised explicitly.
                case_root = self.root / lang
                engine = CodeMapEngine(case_root)
                res = engine.outline(case_root / case.outline_file)
                self.assertNotIn("parser_fallback", res, f"{case.outline_file} unexpectedly used fallback")
                names = {item["name"] for item in res["items"]}
                for expected in case.expected_outline_names:
                    self.assertIn(expected, names, f"missing outline item {expected!r} in {names}")
                for rel, _body, expected in case.extra_outline_samples:
                    extra_res = engine.outline(case_root / rel)
                    self.assertNotIn("parser_fallback", extra_res, f"{rel} unexpectedly used fallback")
                    extra_names = {item["name"] for item in extra_res["items"]}
                    self.assertIn(expected, extra_names, f"missing outline item {expected!r} in {rel}: {extra_names}")
                for rel in case.files:
                    suffix = Path(rel).suffix
                    if suffix in case.extensions and suffix not in covered:
                        self.assertNotIn("parser_fallback", engine.outline(case_root / rel))
                        covered.add(suffix)
                missing_exts = sorted(set(case.extensions) - covered)
                self.assertEqual(missing_exts, [], f"{lang}: extensions not outline-tested: {missing_exts}")

    def test_check_coverage_and_routes(self) -> None:
        for lang, case in CONFORMANCE_CASES.items():
            with self.subTest(lang=lang):
                case_root = self.root / f"check_{lang}"
                for rel, body in case.files.items():
                    self.write(f"check_{lang}/{rel}", body)
                engine = CodeMapEngine(case_root)
                check_res = engine.check()
                self.assertEqual(_coverage_status(check_res), case.expected_check_coverage)
                if case.expected_routes:
                    self.assertEqual(check_res["unmapped_fetches"], [])
                    self.assertEqual(check_res["method_mismatches"], [])
                    find_res = engine.find("/api/items")
                    self.assertEqual(_coverage_status(find_res), case.expected_check_coverage)
                    routes = {f"{r['method']} {r['path']}" for r in find_res.get("routes", [])}
                    for expected_route in case.expected_routes:
                        self.assertIn(expected_route, routes, f"missing route {expected_route!r} in {routes}")
                    matched_fetches = [
                        f for f in find_res.get("fetches", [])
                        if f.get("route_trace", {}).get("status") == "matched"
                    ]
                    self.assertGreaterEqual(
                        len(matched_fetches),
                        1,
                        f"expected matched fetch->route edge for {lang}, got fetches={find_res.get('fetches')}",
                    )

    def test_sql_inventory_and_coverage(self) -> None:
        for lang, case in CONFORMANCE_CASES.items():
            if case.expected_sql_lang is None:
                continue
            with self.subTest(lang=lang):
                case_root = self.root / f"sql_{lang}"
                for rel, body in case.files.items():
                    self.write(f"sql_{lang}/{rel}", body)
                engine = CodeMapEngine(case_root)
                res = engine.extract_sql()
                self.assertEqual(_coverage_status(res), case.expected_sql_coverage)
                self.assertGreaterEqual(
                    res["by_lang"].get(case.expected_sql_lang, 0),
                    1,
                    f"expected SQL snippet for lang={case.expected_sql_lang!r}, got by_lang={res['by_lang']}",
                )
