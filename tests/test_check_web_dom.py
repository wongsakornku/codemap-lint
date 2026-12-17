"""Tests for HTML event handlers, DOM IDs (including compound selectors & h()), and window globals."""
from __future__ import annotations

from code_map.core.engine import CodeMapEngine
from tests.helpers import FakeRepoTestCase


class WebDomCheckTests(FakeRepoTestCase):
    def test_events_dom_ids_and_unused_window_handlers(self) -> None:
        self.write(
            "templates/index.html",
            """
            <div id="main-box">
              <button onclick="saveItem()">Save</button>
              <input onchange="updateFilter()" oninput="liveSearch()">
              <form onsubmit="missingSubmit()"></form>
            </div>
            """,
        )
        self.write(
            "static/app.js",
            """
            window.saveItem = function() {};
            function updateFilter() {}
            window.liveSearch = () => {};
            window.deadGlobal = function() {};
            window.usedBare = function() {};
            usedBare();

            const el1 = document.getElementById('main-box');
            const el2 = document.querySelector('#dyn-card.active');
            const el3 = document.querySelector('#ghost-node');
            const built = h('div', { id: 'dyn-card' });
            """,
        )
        res = CodeMapEngine(self.root).check()
        self.assertEqual(set(res["missing_onclick_handlers"].keys()), {"missingSubmit"})
        self.assertEqual(set(res["missing_dom_ids"].keys()), {"ghost-node"})
        self.assertIn("deadGlobal", res["unused_window_handlers"])
        self.assertNotIn("usedBare", res["unused_window_handlers"])
        self.assertNotIn("saveItem", res["unused_window_handlers"])

    def test_html_ignores_api_text_in_non_script_attributes(self) -> None:
        self.write(
            "templates/arena.html",
            """
            <div title="status via /api/grid/status)">Feed</div>
            <button onclick="fetch('/api/missing_inline')">Run</button>
            <script>
              fetch('/api/missing_script');
            </script>
            """,
        )
        res = CodeMapEngine(self.root).check()
        norms = [f["norm"] for f in res["unmapped_fetches"]]
        self.assertEqual(norms, ["/api/missing_inline", "/api/missing_script"])
