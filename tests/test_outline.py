"""Tests for --outline across Python, JS, and HTML/Jinja2."""
from __future__ import annotations

from code_map import cli
from code_map.core.engine import CodeMapEngine
from code_map.formatters.text import format_outline
from tests.helpers import FakeRepoTestCase


class OutlineTests(FakeRepoTestCase):
    def test_outline_reads_edits_between_calls_on_the_same_engine(self) -> None:
        engine = CodeMapEngine(self.root)
        self.write("service.py", "def before(): pass")
        self.assertEqual(engine.outline("service.py")["items"][0]["name"], "before")
        self.write("service.py", "def after(): pass")
        self.assertEqual(engine.outline("service.py")["items"][0]["name"], "after")

    def test_kotlin_outline_skips_expression_body_call_between_overloads(self) -> None:
        self.write("EntryStore.kt", """
            class EntryStore {
                fun loadEntries(id: String): List<String> =
                    loadEntries(id, false)

                fun loadEntries(id: String, includeArchived: Boolean): List<String> {
                    return listOf(id)
                }
            }
        """)
        items = CodeMapEngine(self.root).outline("EntryStore.kt")["items"]
        self.assertEqual([item["lines"] for item in items if item["name"] == "EntryStore.loadEntries"], ["2-3", "5-7"])

    def test_outline_python_with_routes_and_consts(self) -> None:
        self.write(
            "api.py",
            """
            from fastapi import FastAPI
            app = FastAPI()
            MAX_ITEMS = 50

            @app.get("/api/items")
            async def list_items():
                return []

            class ItemService:
                def validate(self):
                    return True
            """,
        )
        res = CodeMapEngine(self.root).outline("api.py")
        items = res["items"]
        by_name = {it["name"]: it for it in items}
        self.assertEqual(by_name["MAX_ITEMS"]["kind"], "const")
        self.assertEqual(by_name["list_items"]["kind"], "fn")
        self.assertEqual(by_name["list_items"]["route"], "GET /api/items")
        self.assertEqual(by_name["ItemService"]["kind"], "class")
        self.assertEqual(by_name["ItemService.validate"]["kind"], "method")

    def test_outline_js_arrows_classes_and_shorthand(self) -> None:
        self.write(
            "static/ui.js",
            """
            export function renderCard(x) {
              return x;
            }
            const helper = (a) => a + 1;
            window.openDialog = function () {
              return true;
            };
            class Panel {
              draw() {
                if (true) {
                  return 1;
                }
              }
            }
            const api = {
              fetchAll() {
                for (let i = 0; i < 2; i++) { return i; }
              }
            };
            """,
        )
        res = CodeMapEngine(self.root).outline("static/ui.js")
        names = {it["name"] for it in res["items"]}
        self.assertTrue({"renderCard", "helper", "openDialog", "Panel", "draw", "api", "fetchAll"} <= names)
        self.assertNotIn("if", names)
        self.assertNotIn("for", names)

    def test_outline_js_omits_inner_function_callbacks(self) -> None:
        self.write(
            "static/panel.js",
            """
            export function setupPanel() {
              const handleInnerClick = () => {
                return 1;
              };
              function innerHelper() {
                return handleInnerClick();
              }
              return innerHelper;
            }

            class Controller {
              mount() {
                const onMount = () => 1;
                return onMount();
              }
            }
            """,
        )
        res = CodeMapEngine(self.root).outline("static/panel.js")
        names = [it["name"] for it in res["items"]]
        self.assertEqual(names, ["setupPanel", "Controller", "mount"])

    def test_outline_html_jinja_blocks_and_inline_js(self) -> None:
        self.write(
            "templates/page.html",
            """
            {% extends "base.html" %}
            {% include "partials/nav.html" %}
            <style>.x { color: red; }</style>
            <section id="main-panel">
              <div id="order-modal"></div>
            </section>
            <script>
              function initPage() {
                return 1;
              }
            </script>
            """,
        )
        res = CodeMapEngine(self.root).outline("templates/page.html")
        pairs = {(it["kind"], it["name"]) for it in res["items"]}
        self.assertIn(("extends", "base.html"), pairs)
        self.assertIn(("include", "partials/nav.html"), pairs)
        self.assertIn(("style", "<style>"), pairs)
        self.assertIn(("dom", "#main-panel"), pairs)
        self.assertIn(("dom", "#order-modal"), pairs)
        self.assertIn(("script", "<script>"), pairs)
        self.assertIn(("fn", "initPage"), pairs)

    def test_outline_js_iife_functions_and_omits_nested_callbacks(self) -> None:
        self.write(
            "static/module_iife.js",
            """
            (function(window) {
              function toggleBanner() {
                const onInner = () => 1;
                return onInner();
              }
              const formatStatus = (ok) => ok ? "ok" : "err";
              class Widget {
                render() {
                  return 1;
                }
              }
              window.openBanner = toggleBanner;
            })(window);

            (() => {
              function arrowInit() {
                return true;
              }
            })();
            """,
        )
        res = CodeMapEngine(self.root).outline("static/module_iife.js")
        names = [it["name"] for it in res["items"]]
        self.assertEqual(names, ["toggleBanner", "formatStatus", "Widget", "render", "openBanner", "arrowInit"])
        self.assertNotIn("onInner", names)

    def test_outline_directory_and_detail_levels(self) -> None:
        self.write(
            "src/service.py",
            '''
            MAX_RETRIES = 3

            class OrderService:
                """Manages customer orders."""

                async def fetch_order(self, order_id: str) -> dict:
                    """Load a single order by id."""
                    return {"id": order_id}

            def helper(x: int) -> int:
                """Double the input."""
                return x * 2
            ''',
        )
        self.write(
            "src/ui.ts",
            """
            /** Render an order badge. */
            export function renderBadge(label: string): string {
              return label;
            }
            """,
        )
        self.write(
            "src/routes.go",
            """
            package routes

            // ListOrders returns all visible orders.
            func ListOrders(limit int) []string {
                return nil
            }
            """,
        )
        self.write(
            "tests/test_service.py",
            """
            def test_ok():
                assert True
            """,
        )

        engine = CodeMapEngine(self.root)
        # Structure (default) preserves existing shape
        struct_py = engine.outline("src/service.py", detail="structure")
        self.assertIn("MAX_RETRIES", [it["name"] for it in struct_py["items"]])
        self.assertNotIn("signature", struct_py["items"][1])
        self.assertNotIn("doc", struct_py["items"][1])

        # Signatures omits const and attaches signatures
        sig_py = engine.outline("src/service.py", detail="signatures")
        sig_by_name = {it["name"]: it for it in sig_py["items"]}
        self.assertNotIn("MAX_RETRIES", sig_by_name)
        self.assertEqual(sig_by_name["OrderService.fetch_order"]["signature"], "async (self, order_id: str) -> dict")
        self.assertEqual(sig_by_name["helper"]["signature"], "(x: int) -> int")

        # Docs includes const, signatures, and doc summaries across Python/TS/Go
        doc_py = engine.outline("src/service.py", detail="docs")
        doc_by_name = {it["name"]: it for it in doc_py["items"]}
        self.assertIn("MAX_RETRIES", doc_by_name)
        self.assertEqual(doc_by_name["OrderService"]["doc"], "Manages customer orders.")
        self.assertEqual(doc_by_name["OrderService.fetch_order"]["doc"], "Load a single order by id.")
        self.assertEqual(doc_by_name["helper"]["doc"], "Double the input.")

        doc_ts = engine.outline("src/ui.ts", detail="docs")
        ts_fn = next(it for it in doc_ts["items"] if it["name"] == "renderBadge")
        self.assertIn("label: string", ts_fn["signature"])
        self.assertEqual(ts_fn["doc"], "Render an order badge.")

        doc_go = engine.outline("src/routes.go", detail="docs")
        go_fn = next(it for it in doc_go["items"] if it["name"] == "ListOrders")
        self.assertIn("limit int", go_fn["signature"])
        self.assertEqual(go_fn["doc"], "ListOrders returns all visible orders.")

        # Directory outline skips tests when app files exist, respects limit
        dir_full = engine.outline(".", detail="docs", limit=0)
        self.assertEqual(dir_full["directory"], ".")
        self.assertEqual(dir_full["detail"], "docs")
        self.assertEqual([f["file"] for f in dir_full["files"]], ["src/routes.go", "src/service.py", "src/ui.ts"])
        dir_text = format_outline(dir_full)
        self.assertIn("# outline: . (3 file(s), detail=docs)", dir_text)
        self.assertIn("## src/service.py", dir_text)
        self.assertIn("# Load a single order by id.", dir_text)

        dir_limited = engine.outline("src", detail="signatures", limit=1)
        self.assertEqual(dir_limited["total_files"], 3)
        self.assertEqual(len(dir_limited["files"]), 1)
        self.assertEqual(dir_limited["truncated"], 2)
        self.assertIn("... +2 more file(s) (use --all to show all)", format_outline(dir_limited))

        # Test-only subdirectory falls back to test files
        dir_tests = engine.outline("tests")
        self.assertEqual([f["file"] for f in dir_tests["files"]], ["tests/test_service.py"])

        # CLI rejects --detail without --outline
        import contextlib
        import io

        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            rc = cli.main(["--root", str(self.root), "--detail", "docs"])
        self.assertEqual(rc, 2)
        self.assertIn("--detail requires --outline", err.getvalue())

    def test_outline_go_receiver_signatures_and_blank_line_doc_guard(self) -> None:
        self.write(
            "srv.go",
            """
            package main

            type Server struct{}

            func (s *Server) HandleUsers(w http.ResponseWriter, r *http.Request, extra string) error {
                return nil
            }

            func (s *Server) Short(id int) error {
                return nil
            }
            """,
        )
        self.write(
            "util.js",
            """
            // File copyright header


            export function helper(a, b) {
              return a + b;
            }
            """,
        )
        engine = CodeMapEngine(self.root)
        go_items = {it["name"]: it for it in engine.outline("srv.go", detail="signatures")["items"]}
        self.assertEqual(
            go_items["Server.HandleUsers"]["signature"],
            "(w http.ResponseWriter, r *http.Request, extra string) error",
        )
        self.assertEqual(go_items["Server.Short"]["signature"], "(id int) error")

        js_items = {it["name"]: it for it in engine.outline("util.js", detail="docs")["items"]}
        self.assertNotIn("doc", js_items["helper"])

    def test_outline_html_multiline_tags_landmarks_comments_and_docs_detail(self) -> None:
        self.write(
            "small.html",
            """
            <main>
              <canvas
                id="course-canvas"
                aria-label="a > b"
              ></canvas>
              <span id="tiny-label">ok</span>
              <!-- <div id="hidden-panel"></div> -->
            </main>
            """,
        )
        items_small = CodeMapEngine(self.root).outline("small.html")["items"]
        by_name_small = {it["name"]: it for it in items_small}
        self.assertEqual(by_name_small["#course-canvas"]["lines"], "3")
        self.assertIn("#tiny-label", by_name_small)
        self.assertNotIn("#hidden-panel", by_name_small)

        extra_divs = "\n".join(f'  <div id="item-{i}"></div>' for i in range(22))
        self.write(
            "large.html",
            f"""
            <section id="hole-result">
              <span id="result-badge"></span>
              <div id="shot-hud"></div>
              <fieldset id="physics-tools"></fieldset>
              <button id="plain-btn"></button>
            {extra_divs}
            </section>
            """,
        )
        engine = CodeMapEngine(self.root)
        struct_names = {it["name"] for it in engine.outline("large.html")["items"]}
        self.assertTrue({"#hole-result", "#shot-hud", "#physics-tools"} <= struct_names)
        self.assertNotIn("#result-badge", struct_names)
        self.assertNotIn("#plain-btn", struct_names)

        docs_names = {it["name"] for it in engine.outline("large.html", detail="docs")["items"]}
        self.assertTrue({"#result-badge", "#plain-btn", "#item-0"} <= docs_names)

    def test_outline_css_sections_at_rules_and_selectors(self) -> None:
        many_classes = "\n".join(f".cls-{i} {{ color: #fff; }}" for i in range(28))
        self.write(
            "src/style.css",
            f"""
            /* Top Layout */
            /* stylelint-disable no-descending-specificity */
            :root {{
              --accent: #d8f28c;
            }}
            #shot-timing-stop {{
              color: #fff;
            }}
            #shot-timing-stop:hover:not(:disabled) {{
              color: #000;
            }}
            @keyframes callout-pop {{
              from {{ opacity: 0; }}
              to {{ opacity: 1; }}
            }}
            @media (max-width: 720px) {{
              #shot-hud {{
                padding: 8px;
              }}
            }}
            {many_classes}
            """,
        )
        self.write("src/small.css", ".card { padding: 4px; }\n.badge { color: #fff; }\n")
        engine = CodeMapEngine(self.root)

        struct = engine.outline("src/style.css")
        self.assertNotIn("parser_fallback", struct)
        struct_pairs = [(it["kind"], it["name"]) for it in struct["items"]]
        self.assertIn(("section", "Top Layout"), struct_pairs)
        self.assertNotIn(("section", "stylelint-disable no-descending-specificity"), struct_pairs)
        self.assertIn(("selector", ":root"), struct_pairs)
        self.assertIn(("selector", "#shot-timing-stop"), struct_pairs)
        self.assertNotIn(("selector", "#shot-timing-stop:hover:not(:disabled)"), struct_pairs)
        self.assertIn(("at-rule", "@keyframes callout-pop"), struct_pairs)
        self.assertNotIn(("selector", "from"), struct_pairs)
        self.assertIn(("at-rule", "@media (max-width: 720px)"), struct_pairs)
        self.assertIn(("selector", "#shot-hud"), struct_pairs)
        self.assertNotIn(("selector", ".cls-0"), struct_pairs)

        sigs = engine.outline("src/style.css", detail="signatures")
        self.assertFalse(any(it["kind"] == "section" for it in sigs["items"]))

        docs = engine.outline("src/style.css", detail="docs")
        docs_names = {it["name"] for it in docs["items"]}
        self.assertIn("#shot-timing-stop:hover:not(:disabled)", docs_names)
        self.assertIn(".cls-0", docs_names)

        small = engine.outline("src/small.css")
        self.assertNotIn("parser_fallback", small)
        self.assertEqual([it["name"] for it in small["items"]], [".card", ".badge"])

    def test_outline_html_ignores_data_id_and_css_preserves_quotes_and_multiline_comments(self) -> None:
        self.write(
            "data_id.html",
            """
            <main>
              <div data-id="wrong" id="right"></div>
              <button data-id="123"></button>
            </main>
            """,
        )
        html_names = {it["name"] for it in CodeMapEngine(self.root).outline("data_id.html")["items"]}
        self.assertIn("#right", html_names)
        self.assertNotIn("#wrong", html_names)
        self.assertNotIn("#123", html_names)

        self.write(
            "attr.css",
            """
            /*
             * Section Title
             * details
             */
            button[data-camera="reset"] { color: #fff; }
            a[href="#quoted-only"] { color: #000; }
            """,
        )
        css_items = CodeMapEngine(self.root).outline("attr.css")["items"]
        css_pairs = [(it["kind"], it["name"]) for it in css_items]
        self.assertIn(("section", "Section Title"), css_pairs)
        self.assertIn(("selector", 'button[data-camera="reset"]'), css_pairs)
        self.assertIn(("selector", 'a[href="#quoted-only"]'), css_pairs)
