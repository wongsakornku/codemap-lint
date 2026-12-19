"""Tests for HTML event handlers, DOM IDs (including compound selectors & h()), and window globals."""
from __future__ import annotations

from code_map.core.engine import CodeMapEngine
from tests.helpers import FakeRepoTestCase


class WebDomCheckTests(FakeRepoTestCase):
    def test_form_requests_use_their_own_method_and_default_to_get(self) -> None:
        self.write("page.html", """
            <form action="/api/search"></form><form action="/api/save" method="post"></form>
            <form method = "post"
                  action = "/api/save"></form>
            <form action="/api/dialog" method="dialog"></form>
            <!-- <form action="/api/hidden" method="post"></form> -->
            """)
        self.write("server.py", """
            from flask import Flask
            app = Flask(__name__)
            @app.get("/api/search")
            def search(): pass
            @app.post("/api/save")
            def save(): pass
            """)
        engine = CodeMapEngine(self.root)
        result = engine.check()
        self.assertEqual(result["unmapped_fetches"], [])
        self.assertEqual(result["method_mismatches"], [])
        self.assertEqual([f["line"] for f in engine.find("/api/save", exact=True)["fetches"]], [1, 2])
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
            <p>Example: `fetch('/api/example')` calls a route under `/api/v1`.</p>
            <!-- <button onclick="fetch('/api/comment')">Example</button> -->
            <script type="text/plain">Calls a route under `/api/v1`.</script>
            <script type="application/json">{"example":"/api/sample"}</script>
            <!-- <script>fetch('/api/commented_script');</script> -->
            <button onclick="fetch('/api/missing_inline')">Run</button>
            <button onclick="
                fetch(&quot;/api/missing_multiline&quot;)
            ">Run</button>
            <script type="module">
              fetch('/api/missing_script');
            </script>
            """,
        )
        res = CodeMapEngine(self.root).check()
        norms = [f["norm"] for f in res["unmapped_fetches"]]
        self.assertEqual(norms, ["/api/missing_inline", "/api/missing_multiline", "/api/missing_script"])

    def test_vue_script_and_robot_report_discovery(self) -> None:
        self.write(
            "Dashboard.vue",
            """
            <template><main id="main-panel"></main></template>
            <script setup lang="ts">
            const loadCredits = (): void => {
                // loadCredits();
                fetch('/api/missing');
                document.getElementById('main-panel');
            };
            </script>
            """,
        )
        self.write(
            "generated/report.html",
            """
            <meta name="Generator" content="Robot Framework 7">
            <script>document.getElementById('absent-report-control');</script>
            """,
        )
        self.write("report.html", "<script>document.getElementById('ordinary-control');</script>")
        engine = CodeMapEngine(self.root)
        check = engine.check()
        self.assertEqual(list(check["missing_dom_ids"]), ["ordinary-control"])
        self.assertEqual([c["norm"] for c in check["unmapped_fetches"]], ["/api/missing"])
        result = engine.find("loadCredits", exact=True)
        self.assertEqual(result["js"]["definitions"][0]["line"], 3)
        self.assertEqual(result["js"]["calls"], [])
        self.assertEqual(engine.outline("Dashboard.vue")["items"][0]["name"], "loadCredits")

    def test_jquery_selector_and_tsx_dom_ids(self) -> None:
        self.write("index.html", '<button id="panelToggle">Toggle</button>\n')
        self.write("app.js", '$("#panelToggle").on("click", () => {});\n')
        self.write(
            "App.tsx",
            """
            export function App() {
              const el = document.getElementById("appRoot");
              return <main id="appRoot">{el ? "ok" : ""}</main>;
            }
            """,
        )
        engine = CodeMapEngine(self.root)
        check = engine.check()
        self.assertEqual(check["missing_dom_ids"], {})

        toggle_hits = engine.find("panelToggle", exact=True)
        self.assertEqual(len(toggle_hits["dom_ids"]["panelToggle"]), 2)
        self.assertEqual(toggle_hits["unclassified"], [])

        root_hits = engine.find("appRoot", exact=True)
        self.assertEqual(len(root_hits["dom_ids"]["appRoot"]), 2)
        self.assertEqual(root_hits["unclassified"], [])

    def test_dom_fallback_chain_only_flags_when_all_ids_missing(self) -> None:
        self.write(
            "index.html",
            """
            <div id="new-id"></div>
            <script>
            const h = document.getElementById('new-id') || document.getElementById('inline-legacy-ok');
            </script>
            """,
        )
        self.write(
            "app.js",
            """
            const a = document.getElementById('new-id') || document.getElementById('legacy-ok');
            const b = document.getElementById('missing-a') ?? document.getElementById('missing-b');
            const c = document.getElementById('legacy-standalone');
            const d = document.getElementById('new-id') || document.getElementById('legacy-standalone');
            """,
        )
        res = CodeMapEngine(self.root).check()
        self.assertNotIn("legacy-ok", res["missing_dom_ids"])
        self.assertNotIn("inline-legacy-ok", res["missing_dom_ids"])
        self.assertEqual(set(res["missing_dom_ids"].keys()), {"missing-a", "missing-b", "legacy-standalone"})
        self.assertEqual([loc["line"] for loc in res["missing_dom_ids"]["legacy-standalone"]], [3])
