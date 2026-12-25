"""Regression tests covering pure-Python performance optimization edge cases."""
from __future__ import annotations

import gc
import json
import os
import tempfile
import time
import unittest
from pathlib import Path
from unittest.mock import patch

from code_map import cli
from code_map.core.cache import FileCache, atomic_write_text
from code_map.core.engine import CodeMapEngine
from code_map.core.models import ProjectConfig
from code_map.frameworks.common import RouteMatcher, normalize_api_path
from code_map.parsers.go_lang import GoSource
from code_map.parsers.javascript import _infer_fetch_method, iter_dom_defs
from code_map.parsers.js_source import JSSource
from code_map.parsers.sql import iter_sql


class TestPerfRegressions(unittest.TestCase):
    def test_cli_restores_gc_thresholds_after_failed_scan(self) -> None:
        original = gc.get_threshold()
        with tempfile.TemporaryDirectory() as tmp, patch("sys.argv", ["code_map", "--root", tmp, "--check"]):
            with patch.object(CodeMapEngine, "check", side_effect=RuntimeError("interrupted")):
                with self.assertRaisesRegex(RuntimeError, "interrupted"):
                    cli.main()
        self.assertEqual(gc.get_threshold(), original)

    def test_python_find_pruning_preserves_implicit_matches(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = (
                '# config\n'
                '@config()\n'
                'def decorated(): pass\n'
                'class Config:\n'
                '    def run(self): pass\n'
                'a = ("con"\n'
                '     "fig")\n'
                'b = "conf\\x69g"\n'
                'ｃｏｎｆｉｇ()\n'
                'obj.config(key=other(config=True))\n'
                'query = "SELECT config FROM settings"\n'
            )
            fp = root / "app.py"
            fp.write_text(source, encoding="utf-8")
            engine = CodeMapEngine(root)
            expected = engine.find("config", limit=0)["python"]
            self.assertEqual([item["line"] for item in expected["strings"]], [6, 8])
            self.assertEqual([item["line"] for item in expected["calls"]], [2, 9, 10])
            self.assertIn("Config.run", [item["name"] for item in expected["definitions"]])
            self.assertEqual(expected["sql_refs"][0]["line"], 11)
            fp.write_text(source + "unrelated = compute(42)\n" * 100, encoding="utf-8")
            self.assertEqual(engine.find("config", limit=0)["python"], expected)

    def test_python_http_pruning_preserves_nested_calls_and_imports(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "client.py").write_text(
                'if enabled:\n    import requests as client\n'
                '@client.get("/api/decorator")\n'
                'def run(arg=client.get("\\x2fapi/default")):\n'
                '    process(data=client.post(\n'
                '        f"/api/items/{arg}"\n'
                '    ))\n'
                '    return client.delete("/api/" + "old")\n',
                encoding="utf-8",
            )
            engine = CodeMapEngine(root)
            result = engine.find("/api/")
            self.assertEqual(
                [(call["method"], call["norm"]) for call in result["fetches"]],
                [("GET", "/api/default"), ("POST", "/api/items/{}"), ("DELETE", "/api/old")],
            )

    def test_python_wrapper_cache_reuses_signatures_and_validates_source(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            root.mkdir()
            cache_dir = Path(tmp) / "cache"
            helpers = root / "helpers.py"
            source = (
                "import os\nimport requests\n"
                "def read_env(key): return os.getenv(key)\n"
                "def send_req(method, path): return requests.request(method, path)\n"
            )
            helpers.write_text(source, encoding="utf-8")
            (root / "app.py").write_text(
                'from helpers import read_env, send_req\n'
                'send_req("GET", "/api/orders")\n'
                'read_env("ORDER_TOKEN")\n',
                encoding="utf-8",
            )
            old = time.time() - 10.0
            os.utime(helpers, (old, old))
            initial = helpers.stat()

            def find_orders(engine: CodeMapEngine) -> dict:
                return engine.find("orders", limit=0)

            expected = find_orders(CodeMapEngine(root))
            self.assertEqual([call["norm"] for call in expected["fetches"]], ["/api/orders"])
            self.assertEqual(find_orders(CodeMapEngine(root, parse_cache=cache_dir)), expected)
            warm = CodeMapEngine(root, parse_cache=cache_dir)
            self.assertEqual(find_orders(warm), expected)
            self.assertNotIn(str(helpers), warm.cache._ast)
            self.assertEqual(warm.find("ORDER_TOKEN"), CodeMapEngine(root).find("ORDER_TOKEN"))
            self.assertNotIn(str(helpers), warm.cache._ast)
            self.assertEqual(warm.doctor()["parse_cache"]["entries"], 3)

            # A same-size edit that keeps the timestamp must still invalidate the signatures.
            edited = source.replace("send_req(method, path)", "send_req(path, method)")
            helpers.write_text(edited, encoding="utf-8")
            os.utime(helpers, ns=(initial.st_atime_ns, initial.st_mtime_ns))
            self.assertEqual(helpers.stat().st_size, initial.st_size)
            updated = find_orders(CodeMapEngine(root))
            self.assertEqual(updated["fetches"], [])
            self.assertEqual(find_orders(CodeMapEngine(root, parse_cache=cache_dir)), updated)

            http_entry, = cache_dir.glob("py-http-*.json")
            payload = json.loads(http_entry.read_bytes())
            payload[1] = [["send_req", False, 1]]
            http_entry.write_text(json.dumps(payload), encoding="utf-8")
            recovered = CodeMapEngine(root, parse_cache=cache_dir)
            self.assertEqual(find_orders(recovered), updated)
            self.assertIn(str(helpers), recovered.cache._ast)

            helpers.write_text(source + "def broken(\n", encoding="utf-8")
            invalid = find_orders(CodeMapEngine(root))
            self.assertEqual(invalid["scan_coverage"]["status"], "partial")
            self.assertEqual(find_orders(CodeMapEngine(root, parse_cache=cache_dir)), invalid)

    def test_python_cached_call_sites_rebind_after_wrapper_changes(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            root.mkdir()
            cache_dir = Path(tmp) / "cache"
            helpers = root / "helpers.py"
            helper_source = "import requests\ndef send_req(method, path): return requests.request(method, path)\n"
            helpers.write_text(helper_source, encoding="utf-8")
            client = root / "client.py"
            client_source = (
                "import asyncio\nimport requests as http\nfrom helpers import send_req, late_req\n"
                'http.request("PATCH", "/api/direct")\n'
                '@http.get("/api/decorator")\n'
                'def run():\n'
                '    send_req("GET", "/api/wrapper")\n'
                '    asyncio.to_thread(send_req, "POST", "/api/thread")\n'
                '    loop.run_in_executor(None, send_req, "DELETE", "/api/executor")\n'
                '    late_req("PUT", "/api/late")\n'
            )
            client.write_text(client_source, encoding="utf-8")
            aged_ns = time.time_ns() - 10_000_000_000
            os.utime(client, ns=(aged_ns, aged_ns))
            initial = client.stat()

            def find_calls(engine: CodeMapEngine) -> dict:
                return engine.find("api", limit=0)

            expected = find_calls(CodeMapEngine(root))
            self.assertEqual(
                [(item["method"], item["norm"]) for item in expected["fetches"]],
                [("PATCH", "/api/direct"), ("GET", "/api/wrapper"), ("POST", "/api/thread"), ("DELETE", "/api/executor")],
            )
            self.assertEqual(find_calls(CodeMapEngine(root, parse_cache=cache_dir)), expected)
            entry = FileCache(cache_dir).python_wrapper_entry(str(client), "call-sites")
            assert entry is not None
            path, _ = entry
            original_rows = path.read_bytes()

            helpers.write_text(
                helper_source.replace("send_req(method, path)", "send_req(path, method)")
                + "def late_req(method, path): return requests.request(method, path)\n",
                encoding="utf-8",
            )
            expected = find_calls(CodeMapEngine(root))
            self.assertEqual(
                [(item["method"], item["norm"]) for item in expected["fetches"]],
                [("PATCH", "/api/direct"), ("PUT", "/api/late")],
            )
            self.assertEqual(find_calls(CodeMapEngine(root, parse_cache=cache_dir)), expected)
            cached_check = CodeMapEngine(root, parse_cache=cache_dir)
            self.assertEqual(cached_check.check(), CodeMapEngine(root).check())
            self.assertNotIn(str(client), cached_check.cache._ast)
            self.assertEqual(path.read_bytes(), original_rows)

            client.write_text(client_source.replace("/api/direct", "/api/update"), encoding="utf-8")
            os.utime(client, ns=(initial.st_atime_ns, initial.st_mtime_ns))
            self.assertEqual(client.stat().st_size, initial.st_size)
            self.assertEqual(client.stat().st_mtime_ns, initial.st_mtime_ns)
            expected = find_calls(CodeMapEngine(root))
            self.assertIn("/api/update", [item["norm"] for item in expected["fetches"]])
            self.assertEqual(find_calls(CodeMapEngine(root, parse_cache=cache_dir)), expected)

            metadata, rows = json.loads(path.read_bytes())
            rows[0][3] = "invalid"
            path.write_text(json.dumps([metadata, rows]), encoding="utf-8")
            recovered = CodeMapEngine(root, parse_cache=cache_dir)
            self.assertEqual(find_calls(recovered), expected)
            self.assertIs(json.loads(path.read_bytes())[1][0][3], True)

    def test_go_route_scan_preserves_resource_return_types_and_full_search(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "service.go").write_text(
                'package main\ntype Service struct {}\n'
                'func NewService() *Service {\n'
                '    logMessage(`{raw}`, "}", \'{\') // }\n'
                '    return &Service{}\n}\n',
                encoding="utf-8",
            )
            (root / "router.go").write_text(
                'package main\nimport "github.com/gin-gonic/gin"\n'
                'func (s *Service) Router() *gin.Engine { return gin.New() }\n',
                encoding="utf-8",
            )
            (root / "main.go").write_text(
                'package main\nfunc main() {\n'
                '    s := NewService()\n    r := s.Router()\n    r.GET("/api/one", handler)\n}\n',
                encoding="utf-8",
            )
            (root / "other.go").write_text(
                'package main\nimport h "net\\x2fhttp"\n'
                'func setup() { h.HandleFunc("/api/two", handler) }\n',
                encoding="utf-8",
            )
            engine = CodeMapEngine(root)
            result = engine.check()
            self.assertEqual(result["coverage"]["route_paths"], 2)
            self.assertNotIn(str(root / "service.go"), engine.cache._go)
            self.assertEqual(engine.find("logMessage")["go"]["calls"][0]["line"], 4)
            self.assertEqual(engine.find("/api/one", kinds=["route"])["routes"][0]["line"], 5)

    def test_grouped_ignore_rules_preserve_negation_and_nested_scope(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "sub").mkdir()
            (root / ".gitignore").write_text(
                '*.py\n*.go\n!keep.py\n!/sub/drop.py\n/sub/drop.py\nonly_dir/\n', encoding="utf-8",
            )
            (root / "sub/.gitignore").write_text('!other.py\nkeep.py\n', encoding="utf-8")
            for rel in ("keep.py", "other.py", "sub/drop.py", "sub/keep.py", "sub/other.py", "only_dir", "lib.go"):
                (root / rel).write_text("", encoding="utf-8")
            files = CodeMapEngine(root)._discover().all_files
            self.assertEqual(
                [Path(fp).relative_to(root).as_posix() for fp in files if not fp.endswith(".gitignore")],
                ["keep.py", "only_dir", "sub/other.py"],
            )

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

    @unittest.skipUnless(os.name == "posix", "requires POSIX inode change times")
    def test_parse_cache_stat_fast_path_for_aged_files(self) -> None:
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
            # Put the cache timestamps past the racy window for both mtime and ctime.
            settled_ns = max(js_file.stat().st_ctime_ns, go_file.stat().st_ctime_ns) + 1_000_000_000
            for entry in entries:
                os.utime(entry, ns=(settled_ns, settled_ns))
            mtimes_before = {p: p.stat().st_mtime_ns for p in entries}

            # The POSIX stat fast path can reuse tokens without reading the source.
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

            # Restoring the original mtime after a same-size edit invalidates both token caches.
            # Replace the files so the test also exercises inode identity.
            js_replacement = root / "next.js"
            go_replacement = root / "next.go"
            js_replacement.write_text("export function betaa() { return 1; }\n", encoding="utf-8")
            go_replacement.write_text("package main\nfunc Omega() int { return 1 }\n", encoding="utf-8")
            os.utime(js_replacement, (old, old))
            os.utime(go_replacement, (old, old))
            js_replacement.replace(js_file)
            go_replacement.replace(go_file)
            c3 = FileCache(cache_dir)
            self.assertIn("betaa", [t.text for t in c3.read_js(str(js_file)).tokens])
            self.assertIn("Omega", [t.text for t in c3.read_go(str(go_file)).tokens])

            # Corrupt cache entry falls back cleanly
            for entry in entries:
                entry.write_text("{bad", encoding="utf-8")
            c4 = FileCache(cache_dir)
            self.assertIn("betaa", [t.text for t in c4.read_js(str(js_file)).tokens])
            self.assertIn("Omega", [t.text for t in c4.read_go(str(go_file)).tokens])

    def test_tokens_from_preloaded_text_are_validated_by_content(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            cache_dir = root / "cache"
            cache = FileCache(cache_dir)
            js_file = str(root / "mod.js")
            go_file = str(root / "mod.go")
            for source, read_tokens in ((js_file, FileCache.read_js), (go_file, FileCache.read_go)):
                with self.subTest(source=source):
                    Path(source).write_text("alpha", encoding="utf-8")
                    cache.read_text(source)
                    Path(source).write_text("omega", encoding="utf-8")
                    self.assertEqual([t.text for t in read_tokens(cache, source).tokens], ["alpha"])

                    # Exercise an entry aged past the timestamp guard independently of scheduler timing.
                    settled_ns = Path(source).stat().st_ctime_ns + 1_000_000_000
                    for entry in cache_dir.glob("*.json"):
                        os.utime(entry, ns=(settled_ns, settled_ns))
                    self.assertEqual([t.text for t in read_tokens(FileCache(cache_dir), source).tokens], ["omega"])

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

            # A manifest from the previous cache version is rebuilt automatically.
            old_entry = json.loads(facts_entries[0].read_bytes())
            old_entry[0][0] = "facts-1"
            atomic_write_text(facts_entries[0], json.dumps(old_entry), fsync=False)
            self.assertEqual(CodeMapEngine(root, parse_cache=cache_dir).check(), r3)
            self.assertEqual(json.loads(facts_entries[0].read_bytes())[0][0], "facts-2")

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

    def test_check_cache_invalidates_after_restoring_aged_mtime(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            root.mkdir()
            cache_dir = Path(tmp) / "cache"
            (root / "server.py").write_text(
                "from fastapi import FastAPI\napp = FastAPI()\n@app.get('/api/ping')\ndef ping(): pass\n",
                encoding="utf-8",
            )
            client = root / "client.js"
            client.write_text("fetch('/api/ping');\n", encoding="utf-8")
            old_ns = time.time_ns() - 10_000_000_000
            os.utime(client, ns=(old_ns, old_ns))
            original = client.stat()

            warm = CodeMapEngine(root, parse_cache=cache_dir).check()
            self.assertEqual(warm["unmapped_fetches"], [])
            client.write_text("fetch('/api/pong');\n", encoding="utf-8")
            os.utime(client, ns=(original.st_atime_ns, original.st_mtime_ns))
            self.assertEqual(client.stat().st_size, original.st_size)
            self.assertEqual(client.stat().st_mtime_ns, original.st_mtime_ns)

            expected = CodeMapEngine(root).check()
            self.assertEqual(len(expected["unmapped_fetches"]), 1)
            self.assertEqual(CodeMapEngine(root, parse_cache=cache_dir).check(), expected)
            self.assertEqual(CodeMapEngine(root, parse_cache=cache_dir).check(), expected)

    def test_layer_facts_are_not_saved_if_source_changes_during_scan(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            root.mkdir()
            cache_dir = Path(tmp) / "cache"
            client = root / "client.js"
            client.write_text("fetch('/api/ping');\n", encoding="utf-8")
            read_text = FileCache.read_text

            def edit_after_read(cache: FileCache, fp: str) -> str:
                text = read_text(cache, fp)
                if fp == str(client) and text == "fetch('/api/ping');\n":
                    client.write_text("fetch('/api/pong');\n", encoding="utf-8")
                return text

            with patch.object(FileCache, "read_text", edit_after_read):
                CodeMapEngine(root, parse_cache=cache_dir).check()
            self.assertIn("pong", client.read_text(encoding="utf-8"))
            self.assertEqual(list(cache_dir.glob("facts-*.json")), [])
            self.assertEqual(CodeMapEngine(root, parse_cache=cache_dir).check(), CodeMapEngine(root).check())

    def test_window_summary_cache_reuses_per_file_and_validates_cross_file_usage(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            root.mkdir()
            cache_dir = Path(tmp) / "cache"
            defs = root / "defs.js"
            caller = root / "caller.js"
            page = root / "index.html"

            defs_src = (
                "window.usedByHtml = function() {};\n"
                "window.usedByBare = function() {};\n"
                "window.unusedName = function() {};\n"
                "function usedByBare() {}\n"
            )
            caller_src = "function callSite() { return usedByBare(); }\n"
            page_src = "<button onclick=\"usedByHtml()\">Go</button>\n"
            defs.write_text(defs_src, encoding="utf-8")
            caller.write_text(caller_src, encoding="utf-8")
            page.write_text(page_src, encoding="utf-8")

            aged_ns = time.time_ns() - 10_000_000_000
            for path in (defs, caller, page):
                os.utime(path, ns=(aged_ns, aged_ns))
            caller_initial = caller.stat()
            page_initial = page.stat()

            expected = CodeMapEngine(root).check()
            self.assertEqual(list(expected["unused_window_handlers"]), ["unusedName"])
            cached = CodeMapEngine(root, parse_cache=cache_dir)
            self.assertEqual(cached.check(), expected)
            win_js = sorted(cache_dir.glob("win-js-*.json"))
            win_html = sorted(cache_dir.glob("win-html-*.json"))
            self.assertEqual(len(win_js), 2)
            self.assertEqual(len(win_html), 1)
            mtimes = {p: p.stat().st_mtime_ns for p in (*win_js, *win_html)}
            self.assertGreaterEqual(cached.doctor()["parse_cache"]["entries"], 3)

            # Warm run after facts invalidation reuses win-* entries without rewriting them.
            for facts_entry in cache_dir.glob("facts-*.json"):
                facts_entry.unlink()
            warm = CodeMapEngine(root, parse_cache=cache_dir)
            self.assertEqual(warm.check(), expected)
            self.assertEqual({p: p.stat().st_mtime_ns for p in (*win_js, *win_html)}, mtimes)

            # Same-size edit on caller.js with restored aged mtime invalidates only caller.js.
            caller_edited = caller_src.replace("usedByBare", "unusedName")
            self.assertEqual(len(caller_edited), len(caller_src))
            caller.write_text(caller_edited, encoding="utf-8")
            os.utime(caller, ns=(caller_initial.st_atime_ns, caller_initial.st_mtime_ns))
            expected = CodeMapEngine(root).check()
            self.assertEqual(list(expected["unused_window_handlers"]), ["usedByBare"])
            self.assertEqual(CodeMapEngine(root, parse_cache=cache_dir).check(), expected)

            # Same-size edit on index.html with restored aged mtime updates cross-file usage.
            page_edited = page_src.replace("usedByHtml", "usedByBare")
            self.assertEqual(len(page_edited), len(page_src))
            page.write_text(page_edited, encoding="utf-8")
            os.utime(page, ns=(page_initial.st_atime_ns, page_initial.st_mtime_ns))
            expected = CodeMapEngine(root).check()
            self.assertEqual(list(expected["unused_window_handlers"]), ["usedByHtml"])
            self.assertEqual(CodeMapEngine(root, parse_cache=cache_dir).check(), expected)

            # Corrupt entries (invalid bool count in diff and malformed JSON) recover cleanly.
            for facts_entry in cache_dir.glob("facts-*.json"):
                facts_entry.unlink()
            for entry in win_js:
                meta, payload = json.loads(entry.read_bytes())
                payload[2]["bad"] = True
                entry.write_text(json.dumps([meta, payload]), encoding="utf-8")
            win_html[0].write_text("{corrupt", encoding="utf-8")
            self.assertEqual(CodeMapEngine(root, parse_cache=cache_dir).check(), expected)
            for entry in win_js:
                self.assertNotIn("bad", json.loads(entry.read_bytes())[1][2])
            self.assertIn("usedByBare", json.loads(win_html[0].read_bytes())[1])

            # Repos without window assignments do not write win-* cache files.
            empty_root = Path(tmp) / "no-window"
            empty_root.mkdir()
            empty_cache = Path(tmp) / "no-window-cache"
            (empty_root / "plain.js").write_text("function hello() { return 1; }\n", encoding="utf-8")
            (empty_root / "plain.html").write_text("<div>hello</div>\n", encoding="utf-8")
            CodeMapEngine(empty_root, parse_cache=empty_cache).check()
            self.assertEqual(list(empty_cache.glob("win-*.json")), [])

    def test_html_facts_cache_reuses_per_file_and_validates_freshness(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            root.mkdir()
            cache_dir = Path(tmp) / "cache"
            find_cache = Path(tmp) / "find-cache"
            page = root / "index.html"
            other = root / "other.html"
            (root / "server.py").write_text(
                "from fastapi import FastAPI\napp = FastAPI()\n"
                "@app.get('/api/ping')\ndef ping(): return {'ok': True}\n",
                encoding="utf-8",
            )
            page_src = (
                '<div id="main"><button onclick="runMain()" hx-get="/api/ping" hx-target="#main">Go</button></div>\n'
                '<script>\n'
                'function runMain() { fetch("/api/ping"); }\n'
                'const el = document.getElementById("main") || document.getElementById("alt");\n'
                '</script>\n'
            )
            other_src = '<div id="alt"></div>\n'
            page.write_text(page_src, encoding="utf-8")
            other.write_text(other_src, encoding="utf-8")
            aged_ns = time.time_ns() - 10_000_000_000
            for path in (page, other):
                os.utime(path, ns=(aged_ns, aged_ns))
            initial = page.stat()

            # find() should not populate check-mode html-* cache entries.
            CodeMapEngine(root, parse_cache=find_cache).find("ping")
            self.assertEqual(list(find_cache.glob("html-*.json")), [])

            expected = CodeMapEngine(root).check()
            cached = CodeMapEngine(root, parse_cache=cache_dir)
            self.assertEqual(cached.check(), expected)
            html_entries = sorted(cache_dir.glob("html-*.json"))
            self.assertEqual(len(html_entries), 2)
            mtimes = {p: p.stat().st_mtime_ns for p in html_entries}
            self.assertGreaterEqual(cached.doctor()["parse_cache"]["entries"], 2)

            # Warm run after facts invalidation reuses html-* entries without rewriting them.
            for facts_entry in cache_dir.glob("facts-*.json"):
                facts_entry.unlink()
            self.assertEqual(CodeMapEngine(root, parse_cache=cache_dir).check(), expected)
            self.assertEqual({p: p.stat().st_mtime_ns for p in html_entries}, mtimes)

            # Same-size edit with restored aged mtime invalidates that file's cache entry.
            page_edited = page_src.replace("/api/ping", "/api/pong")
            self.assertEqual(len(page_edited), len(page_src))
            page.write_text(page_edited, encoding="utf-8")
            os.utime(page, ns=(initial.st_atime_ns, initial.st_mtime_ns))
            expected_edited = CodeMapEngine(root).check()
            self.assertEqual(len(expected_edited["unmapped_fetches"]), 2)
            self.assertEqual(CodeMapEngine(root, parse_cache=cache_dir).check(), expected_edited)

            # Different api_prefixes config recomputes instead of reusing mismatched cached calls.
            custom_cfg = ProjectConfig(api_prefixes=("/custom/",))
            expected_custom = CodeMapEngine(root, config=custom_cfg).check()
            self.assertEqual(CodeMapEngine(root, config=custom_cfg, parse_cache=cache_dir).check(), expected_custom)

            # Corrupt entries (invalid bool line and malformed JSON) recover cleanly.
            for facts_entry in cache_dir.glob("facts-*.json"):
                facts_entry.unlink()
            meta, payload = json.loads(html_entries[0].read_bytes())
            payload[0] = [["/api/bad", "/api/bad", "GET", True, "call", True, False, "", False, "", [], "high"]]
            html_entries[0].write_text(json.dumps([meta, payload]), encoding="utf-8")
            html_entries[1].write_text("{corrupt", encoding="utf-8")
            self.assertEqual(CodeMapEngine(root, parse_cache=cache_dir).check(), expected_edited)
            repaired_meta, repaired_payload = json.loads(html_entries[0].read_bytes())
            self.assertEqual(repaired_meta[0], "html-facts-1")
            self.assertFalse(any(row[3] is True for row in repaired_payload[0]))

    def test_parse_cache_cold_warm_aged_edited_corrupt_rust(self) -> None:
        with tempfile.TemporaryDirectory(prefix="codemap_rust_pc_") as tmp:
            root = Path(tmp) / "repo"
            root.mkdir()
            cache_dir = Path(tmp) / "cache"
            rs_file = root / "lib.rs"
            rs_file.write_text('pub fn alpha() -> i32 { 1 }\n', encoding="utf-8")
            old = time.time() - 10.0
            if os.name == "posix":
                os.utime(rs_file, (old, old))

            c1 = FileCache(cache_dir)
            r1 = c1.read_rust(str(rs_file))
            entries = list(cache_dir.glob("rust-*.json"))
            self.assertEqual(len(entries), 1)

            # Warm read
            c2 = FileCache(cache_dir)
            r2 = c2.read_rust(str(rs_file))
            self.assertEqual(r1.tokens, r2.tokens)
            self.assertEqual(r1.closes, r2.closes)

            # Aged mtime stat fast path (posix)
            if os.name == "posix":
                settled_ns = rs_file.stat().st_ctime_ns + 1_000_000_000
                for entry in entries:
                    os.utime(entry, ns=(settled_ns, settled_ns))
                c_fast = FileCache(cache_dir)
                orig_read = c_fast.read_text

                def _fail_read(fp: str) -> str:
                    raise AssertionError(f"unexpected read_text on aged rust hit: {fp}")

                c_fast.read_text = _fail_read  # type: ignore[method-assign]
                r_fast = c_fast.read_rust(str(rs_file))
                c_fast.read_text = orig_read  # type: ignore[method-assign]
                self.assertEqual(r_fast.tokens, r1.tokens)

                # Same-size replacement with restored aged mtime invalidates cache
                replacement = root / "next.rs"
                replacement.write_text('pub fn betaa() -> i32 { 2 }\n', encoding="utf-8")
                os.utime(replacement, (old, old))
                replacement.replace(rs_file)
                c_edit = FileCache(cache_dir)
                self.assertIn("betaa", [t.text for t in c_edit.read_rust(str(rs_file)).tokens])
            else:
                rs_file.write_text('pub fn betaa() -> i32 { 2 }\n', encoding="utf-8")
                c_edit = FileCache(cache_dir)
                self.assertIn("betaa", [t.text for t in c_edit.read_rust(str(rs_file)).tokens])

            # Corrupt JSON and invalid pair recovery
            for entry in entries:
                entry.write_text("{corrupt", encoding="utf-8")
            c_bad = FileCache(cache_dir)
            self.assertIn("betaa", [t.text for t in c_bad.read_rust(str(rs_file)).tokens])

            for entry in entries:
                payload = json.loads(entry.read_bytes())
                payload[2] = [[0, 999999]]
                atomic_write_text(entry, json.dumps(payload), fsync=False)
            c_bad_pair = FileCache(cache_dir)
            self.assertIn("betaa", [t.text for t in c_bad_pair.read_rust(str(rs_file)).tokens])

            doc = CodeMapEngine(root, parse_cache=cache_dir).doctor()
            self.assertGreaterEqual(doc["parse_cache"]["entries"], 1)

    def test_rust_tokenizer_edge_cases(self) -> None:
        from code_map.parsers.rust_lang import RustSource

        src = (
            "/* outer /* inner */\nstill comment */\n"
            'let s1 = r#"a "b" c"#;\n'
            'let s2 = br#"bytes"#;\n'
            'let s3 = cr"cstr";\n'
            "fn r#type<'a>(x: &'a str) -> (char, u8, f64) {\n"
            r"    let c1 = '\'';" "\n"
            r"    let c2 = '\\';" "\n"
            r"    let c3 = '\u{7f}';" "\n"
            "    let b = b'x';\n"
            "    for i in 0..10 {}\n"
            "    (c1, b, 1.5)\n"
            "}\n"
        )
        rs = RustSource(src)
        by_text = [(t.text, t.line) for t in rs.tokens]
        self.assertNotIn("still", [t.text for t in rs.tokens])
        self.assertIn(('r#"a "b" c"#', 3), by_text)
        self.assertIn(('br#"bytes"#', 4), by_text)
        self.assertIn(('cr"cstr"', 5), by_text)
        self.assertIn(("r#type", 6), by_text)
        self.assertIn(("'a", 6), by_text)
        self.assertIn((r"'\''", 7), by_text)
        self.assertIn((r"'\\'", 8), by_text)
        self.assertIn((r"'\u{7f}'", 9), by_text)
        self.assertIn(("b'x'", 10), by_text)
        self.assertIn(("0", 11), by_text)
        self.assertIn(("10", 11), by_text)
        self.assertIn(("1.5", 12), by_text)
        self.assertEqual(rs.string(next(i for i, t in enumerate(rs.tokens) if t.text.startswith("r#\""))), 'a "b" c')
        self.assertEqual(rs.string(next(i for i, t in enumerate(rs.tokens) if t.text.startswith("br#\""))), "bytes")
        self.assertEqual(rs.string(next(i for i, t in enumerate(rs.tokens) if t.text.startswith('cr"'))), "cstr")

    def test_js_and_go_next_nl_regex_and_multiline_edge_cases(self) -> None:
        js_src = (
            "/* c1\r\n"
            "c2 */\r\n"
            'const re = /"a\\/b"/gi;\r\n'
            "const tpl = `x\r\ny`;\r\n"
            "const z = 1;\r\n"
        )
        js = JSSource(js_src)
        js_pos = [(t.text, t.line, t.column) for t in js.tokens]
        self.assertIn(('const', 3, 0), js_pos)
        self.assertIn((r'/"a\/b"/gi', 3, 11), js_pos)
        self.assertIn(('tpl', 4, 6), js_pos)
        self.assertIn(('z', 6, 6), js_pos)

        go_src = "package main\r\n/* l1\r\nl2 */\r\nvar s = `a\r\nb`\r\nvar n = 2\r\n"
        go = GoSource(go_src)
        go_pos = [(t.text, t.line) for t in go.tokens]
        self.assertIn(("var", 4), go_pos)
        self.assertIn(("var", 6), go_pos)
        self.assertIn(("n", 6), go_pos)

    def test_diff_scope_previous_reuses_unchanged_cache_without_polluting_changed(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            unchanged = root / "same.py"
            changed = root / "changed.py"
            added = root / "added.py"
            unchanged.write_text("x = 1\n", encoding="utf-8")
            changed.write_text("y = 2\n", encoding="utf-8")
            added.write_text("z = 3\n", encoding="utf-8")

            base = FileCache()
            base.parse_ast(str(unchanged))
            base.parse_ast(str(changed))
            base.parse_ast(str(added))

            forked = base.fork_with_overrides(
                {str(changed): "y = 999\n"},
                exclude_paths={str(added)},
            )
            self.assertIs(forked._ast[str(unchanged)], base._ast[str(unchanged)])
            self.assertNotIn(str(changed), forked._ast)
            self.assertEqual(forked.read_text(str(changed)), "y = 999\n")
            self.assertNotIn(str(added), forked._ast)
            self.assertNotIn(str(added), forked._text)

    def test_python_env_wrapper_prefilter_edge_cases(self) -> None:
        from code_map.parsers import python_ast as pa

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            lit_only = root / "lit.py"
            var_wrap = root / "wrap.py"
            multi_wrap = root / "multi.py"
            unicode_wrap = root / "uni.py"
            lit_only.write_text('import os\ndef f():\n    return os.getenv("FOO") or os.environ["BAR"]\n', encoding="utf-8")
            var_wrap.write_text("import os\ndef read_var(k):\n    return os.getenv(k)\n", encoding="utf-8")
            multi_wrap.write_text("import os\ndef read_multi(k):\n    return os.environ.get(\n        k\n    )\n", encoding="utf-8")
            unicode_wrap.write_text("import os\n# ไทย\ndef read_uni(k):\n    return os.getenv(k)\n", encoding="utf-8")

            cache = FileCache()
            found = pa._find_py_env_wrappers(
                [str(lit_only), str(var_wrap), str(multi_wrap), str(unicode_wrap)], cache,
            )
            self.assertNotIn(str(lit_only), cache._ast)
            self.assertEqual(found, {"read_var", "read_multi", "read_uni"})


if __name__ == "__main__":
    unittest.main()
