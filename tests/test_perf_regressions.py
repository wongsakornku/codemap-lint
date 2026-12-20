"""Regression tests covering pure-Python performance optimization edge cases."""
from __future__ import annotations

import json
import os
import tempfile
import time
import unittest
from pathlib import Path

from code_map.core.cache import FileCache, atomic_write_text
from code_map.core.engine import CodeMapEngine
from code_map.core.models import ProjectConfig
from code_map.frameworks.common import RouteMatcher, normalize_api_path
from code_map.parsers.go_lang import GoSource
from code_map.parsers.javascript import _infer_fetch_method, iter_dom_defs
from code_map.parsers.js_source import JSSource
from code_map.parsers.sql import iter_sql


class TestPerfRegressions(unittest.TestCase):
    def test_infer_fetch_method_edge_cases(self) -> None:
        cases = [
            (['fetch("/api/items")'], 0, 0, "GET"),
            (['fetch("/api/a)b")'], 0, 0, "GET"),
            ([r'fetch("/api/a\"b", { method: "POST" })'], 0, 0, "POST"),
            (['fetch("/api/items", {', '  method: "DELETE",', '})'], 0, 0, "DELETE"),
            (['api.post', '  ("/api/items")'], 0, 0, "POST"),
        ]
        for lines, idx, col, expected in cases:
            with self.subTest(lines=lines):
                self.assertEqual(_infer_fetch_method(lines, idx, col), expected)

    def test_iter_dom_defs_preserves_order_and_skips_types(self) -> None:
        self.assertEqual(list(iter_dom_defs("interface Props { id: string }")), [])
        self.assertEqual(list(iter_dom_defs('<div id="hero"></div>')), ["hero"])
        # Both DOM_DEF_PATS[0] (\bid=) and DOM_DEF_PATS[1] (\.id=) match `.id = "..."`, preserving original output.
        self.assertEqual(list(iter_dom_defs('el.id = "panel"')), ["panel", "panel"])
        self.assertEqual(list(iter_dom_defs('const o = { id: "card" };')), ["card"])
        self.assertEqual(
            list(iter_dom_defs('<div id="first"></div> el.id = "second"; const o = { id: "third" };')),
            ["first", "second", "second", "third"],
        )

    def test_js_and_go_source_line_columns_across_multiline_tokens(self) -> None:
        js_src = (
            "/* line1\n"
            "line2 */\n"
            "const tpl = `a\n"
            "b`;\n"
            "const x = 1; const y = 2;\n"
        )
        js = JSSource(js_src)
        by_text = [(t.text, t.line, t.column) for t in js.tokens]
        self.assertIn(("const", 3, 0), by_text)
        self.assertIn(("x", 5, 6), by_text)
        self.assertIn(("y", 5, 19), by_text)

        go_src = (
            "package main\n"
            "/* c1\n"
            "c2 */\n"
            "var s = `r1\n"
            "r2`\n"
            "var x = 1\n"
        )
        go = GoSource(go_src)
        go_by_text = [(t.text, t.line) for t in go.tokens]
        self.assertIn(("var", 4), go_by_text)
        self.assertIn(("var", 6), go_by_text)
        self.assertIn(("x", 6), go_by_text)

    def test_route_matcher_cache_and_wildcard_semantics(self) -> None:
        normalize_api_path.cache_clear()
        self.assertEqual(normalize_api_path("/api/items/123?foo=1#bar"), "/api/items/123")
        self.assertEqual(normalize_api_path("/api/items/{id}"), "/api/items/{}")

        matcher = RouteMatcher({
            "/api/{}/a": {"GET"},
            "/api/exact": {"GET"},
            "/api/{}": {"POST"},
        })
        # Repeated exact+param union
        self.assertEqual(matcher.match("/api/exact"), {"GET", "POST"})
        self.assertEqual(matcher.match("/api/exact"), {"GET", "POST"})
        # Mixed wildcard non-match: /api/{}/a must NOT match /api/b/{}
        self.assertIsNone(matcher.match("/api/b/{}"))
        self.assertIsNone(matcher.match("/api/b/{}"))
        # Positive param match
        self.assertEqual(matcher.match("/api/orders/a"), {"GET"})

    def test_sql_prefilter_handles_escaped_newlines_and_skips_plain_files(self) -> None:
        with tempfile.TemporaryDirectory(prefix="codemap_sql_perf_") as tmp:
            root = Path(tmp)
            (root / "app.py").write_text('q = "\\nSELECT id FROM users"\n', encoding="utf-8")
            (root / "plain.py").write_text('def add(a, b):\n    return a + b\n', encoding="utf-8")
            (root / "schema.sql").write_text("CREATE TABLE items (id INT);\n", encoding="utf-8")
            (root / "plain.js").write_text('export const msg = "hello world";\n', encoding="utf-8")
            (root / "plain.go").write_text("package main\nfunc ok() int { return 1 }\n", encoding="utf-8")

            engine = CodeMapEngine(root)
            discovered = engine._discover()
            snippets = list(iter_sql(discovered, root, engine.cache))
            files = {s.file for s in snippets}
            self.assertIn("app.py", files)
            self.assertIn("schema.sql", files)
            self.assertNotIn("plain.py", files)
            self.assertNotIn("plain.js", files)
            self.assertNotIn("plain.go", files)

    def test_parse_cache_cold_warm_edited_corrupt_js_and_go(self) -> None:
        with tempfile.TemporaryDirectory(prefix="codemap_pc_perf_") as tmp:
            root = Path(tmp)
            cache_dir = root / "cache"
            js_file = root / "mod.js"
            go_file = root / "mod.go"
            js_file.write_text("export function a() { return 1; }\n", encoding="utf-8")
            go_file.write_text("package main\nfunc A() int { return 1 }\n", encoding="utf-8")

            # Cold write
            c1 = FileCache(cache_dir)
            js1 = c1.read_js(str(js_file))
            go1 = c1.read_go(str(go_file))
            entries = list(cache_dir.glob("*.json"))
            self.assertEqual(len(entries), 2)

            # Warm read
            c2 = FileCache(cache_dir)
            js2 = c2.read_js(str(js_file))
            go2 = c2.read_go(str(go_file))
            self.assertEqual(js1.tokens, js2.tokens)
            self.assertEqual(js1.closes, js2.closes)
            self.assertEqual(go1.tokens, go2.tokens)
            self.assertEqual(go1.closes, go2.closes)

            # Edited invalidation
            js_file.write_text("export function b() { return 2; }\n", encoding="utf-8")
            go_file.write_text("package main\nfunc B() int { return 2 }\n", encoding="utf-8")
            c3 = FileCache(cache_dir)
            self.assertIn("b", [t.text for t in c3.read_js(str(js_file)).tokens])
            self.assertIn("B", [t.text for t in c3.read_go(str(go_file)).tokens])

            # Corrupt entries (malformed JSON and invalid pair types)
            for entry in cache_dir.glob("*.json"):
                entry.write_text("{corrupt", encoding="utf-8")
            c4 = FileCache(cache_dir)
            self.assertIn("b", [t.text for t in c4.read_js(str(js_file)).tokens])
            self.assertIn("B", [t.text for t in c4.read_go(str(go_file)).tokens])

            for entry in cache_dir.glob("js-*.json"):
                payload = json.loads(entry.read_bytes())
                payload[2] = [[0, 999999]]
                atomic_write_text(entry, json.dumps(payload), fsync=False)
            c5 = FileCache(cache_dir)
            self.assertIn("b", [t.text for t in c5.read_js(str(js_file)).tokens])

            # Default atomic_write_text(fsync=True) still works
            probe = cache_dir / "probe.txt"
            atomic_write_text(probe, "ok")
            self.assertEqual(probe.read_text(encoding="utf-8"), "ok")

    def test_parse_cache_mtime_fast_path_for_aged_files(self) -> None:
        with tempfile.TemporaryDirectory(prefix="codemap_mtime_perf_") as tmp:
            root = Path(tmp)
            cache_dir = root / "cache"
            js_file = root / "mod.js"
            go_file = root / "mod.go"
            js_file.write_text("export function alpha() { return 1; }\n", encoding="utf-8")
            go_file.write_text("package main\nfunc Alpha() int { return 1 }\n", encoding="utf-8")
            old = time.time() - 10.0
            os.utime(js_file, (old, old))
            os.utime(go_file, (old, old))

            c1 = FileCache(cache_dir)
            js1 = c1.read_js(str(js_file))
            go1 = c1.read_go(str(go_file))
            entries = sorted(cache_dir.glob("*.json"))
            self.assertEqual(len(entries), 2)
            mtimes_before = {p: p.stat().st_mtime_ns for p in entries}

            # Warm read via (mtime_ns, size) fast-path should NOT call read_text
            c2 = FileCache(cache_dir)
            original_read_text = c2.read_text

            def _fail_read_text(fp: str) -> str:
                raise AssertionError(f"unexpected read_text on aged cache hit: {fp}")

            c2.read_text = _fail_read_text  # type: ignore[method-assign]
            js2 = c2.read_js(str(js_file))
            go2 = c2.read_go(str(go_file))
            c2.read_text = original_read_text  # type: ignore[method-assign]
            self.assertEqual(js1.tokens, js2.tokens)
            self.assertEqual(go1.tokens, go2.tokens)
            self.assertEqual({p: p.stat().st_mtime_ns for p in entries}, mtimes_before)

            # Edit invalidates fast-path even if file size is identical
            js_file.write_text("export function betaa() { return 1; }\n", encoding="utf-8")
            c3 = FileCache(cache_dir)
            self.assertIn("betaa", [t.text for t in c3.read_js(str(js_file)).tokens])

            # Corrupt cache entry falls back cleanly
            for entry in entries:
                entry.write_text("{bad", encoding="utf-8")
            c4 = FileCache(cache_dir)
            self.assertIn("betaa", [t.text for t in c4.read_js(str(js_file)).tokens])
            self.assertIn("Alpha", [t.text for t in c4.read_go(str(go_file)).tokens])

    def test_layer_facts_disk_cache_lifecycle(self) -> None:
        with tempfile.TemporaryDirectory(prefix="codemap_facts_perf_") as tmp:
            root = Path(tmp)
            cache_dir = root / "cache"
            server = root / "server.py"
            client = root / "client.js"
            server.write_text(
                "from fastapi import FastAPI\napp = FastAPI()\n@app.get('/api/ping')\ndef ping(): return {'ok': True}\n",
                encoding="utf-8",
            )
            client.write_text("fetch('/api/ping');\n", encoding="utf-8")

            # Cold write (within racy window — SHA recorded)
            e1 = CodeMapEngine(root, parse_cache=cache_dir)
            r1 = e1.check()
            facts_entries = list(cache_dir.glob("facts-*.json"))
            self.assertEqual(len(facts_entries), 1)
            facts_mtime = facts_entries[0].stat().st_mtime_ns

            # Warm hit inside racy window
            e2 = CodeMapEngine(root, parse_cache=cache_dir)
            self.assertEqual(e2.check(), r1)
            self.assertEqual(facts_entries[0].stat().st_mtime_ns, facts_mtime)

            # Same-size edit invalidates cache even inside racy window
            client.write_text("fetch('/api/pong');\n", encoding="utf-8")
            e3 = CodeMapEngine(root, parse_cache=cache_dir)
            r3 = e3.check()
            self.assertEqual(len(r3["unmapped_fetches"]), 1)

            # Aged files hit fast-path outside racy window
            old = time.time() - 10.0
            os.utime(server, (old, old))
            os.utime(client, (old, old))
            e4 = CodeMapEngine(root, parse_cache=cache_dir)
            r4 = e4.check()
            self.assertEqual(r4, r3)
            e5 = CodeMapEngine(root, parse_cache=cache_dir)
            self.assertEqual(e5.check(), r3)

            # Added file invalidates cache
            extra = root / "extra.js"
            extra.write_text("fetch('/api/extra');\n", encoding="utf-8")
            e6 = CodeMapEngine(root, parse_cache=cache_dir)
            r6 = e6.check()
            self.assertEqual(len(r6["unmapped_fetches"]), 2)

            # Removed file invalidates cache
            extra.unlink()
            e7 = CodeMapEngine(root, parse_cache=cache_dir)
            self.assertEqual(len(e7.check()["unmapped_fetches"]), 1)

            # Config change uses different cache key
            cfg = ProjectConfig(api_prefixes=("/custom",))
            e8 = CodeMapEngine(root, config=cfg, parse_cache=cache_dir)
            e8.check()
            self.assertEqual(len(list(cache_dir.glob("facts-*.json"))), 2)

            # Corrupt entry recovers cleanly
            for entry in cache_dir.glob("facts-*.json"):
                entry.write_text("{corrupt", encoding="utf-8")
            e9 = CodeMapEngine(root, parse_cache=cache_dir)
            self.assertEqual(len(e9.check()["unmapped_fetches"]), 1)

            # doctor() reports facts-* entries in parse_cache count
            doc = e9.doctor()
            self.assertTrue(doc["parse_cache"]["enabled"])
            self.assertGreaterEqual(doc["parse_cache"]["entries"], 1)


if __name__ == "__main__":
    unittest.main()
