"""Tests for --outline across Python, JS, and HTML/Jinja2."""
from __future__ import annotations

from code_map.core.engine import CodeMapEngine
from tests.helpers import FakeRepoTestCase


class OutlineTests(FakeRepoTestCase):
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
