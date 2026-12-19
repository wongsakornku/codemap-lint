"""Tests for shared constants, parser utilities, and consolidated framework helpers."""
from __future__ import annotations

import json
import unittest
from unittest.mock import patch

from code_map.core.cache import FileCache, _js_parser_digest
from code_map.core.constants import (
    DEFAULT_API_PREFIXES,
    DEFAULT_MAX_FILE_BYTES,
    DEFAULT_OUTPUT_LIMIT,
    HTTP_VERBS,
    JS_EXTS,
    JS_TS_EXTS,
    TS_EXTS,
)
from code_map.core.models import DiscoveredFiles, ProjectConfig, ServiceConfig
from code_map.frameworks.fastapi import FastAPIAdapter
from code_map.frameworks.flask import FlaskAdapter
from code_map.parsers.common import cap_results, enclosing_fn, exact_text_pattern, sub_limit
from tests.helpers import FakeRepoTestCase


class CacheTests(FakeRepoTestCase):
    def test_cache_is_invalidated_when_tokenizer_changes(self) -> None:
        source = self.write("client.js", "const item = 1;")
        cache_dir = self.root / "cache"
        try:
            with patch("code_map.core.cache.inspect.getsource", return_value="version one"):
                _js_parser_digest.cache_clear()
                first = FileCache(cache_dir).read_js(str(source))
            entry = next(cache_dir.glob("js-*.json"))
            contents = json.loads(entry.read_text())
            contents[1][0][0] = "stale"
            entry.write_text(json.dumps(contents))
            with patch("code_map.core.cache.inspect.getsource", return_value="version two"):
                _js_parser_digest.cache_clear()
                second = FileCache(cache_dir).read_js(str(source))
            self.assertEqual(second.tokens, first.tokens)
            self.assertEqual(second.tokens[0].text, "const")
        finally:
            _js_parser_digest.cache_clear()


class CommonHelpersTest(unittest.TestCase):
    def test_constants_consistency(self) -> None:
        cfg = ProjectConfig()
        self.assertEqual(cfg.api_prefixes, DEFAULT_API_PREFIXES)
        self.assertEqual(cfg.max_file_bytes, DEFAULT_MAX_FILE_BYTES)
        self.assertEqual(cfg.output_limit, DEFAULT_OUTPUT_LIMIT)
        self.assertEqual(JS_TS_EXTS, JS_EXTS + TS_EXTS)
        self.assertIn("GET", HTTP_VERBS)

    def test_sub_limit(self) -> None:
        self.assertEqual(sub_limit(0, 60), 0)
        self.assertEqual(sub_limit(-1, 60), 0)
        self.assertEqual(sub_limit(DEFAULT_OUTPUT_LIMIT, 60), 60)
        self.assertEqual(sub_limit(12, 60), 12)

    def test_enclosing_fn_prefers_innermost_span(self) -> None:
        spans = [(1, 20, "outer"), (5, 10, "inner")]
        self.assertEqual(enclosing_fn(spans, 7), "inner")
        self.assertEqual(enclosing_fn(spans, 15), "outer")
        self.assertEqual(enclosing_fn(spans, 25), "")

    def test_exact_text_pattern_boundaries(self) -> None:
        pat_ci = exact_text_pattern("item_id", case_sensitive=False)
        self.assertIsNotNone(pat_ci.search("get ITEM_ID now"))
        self.assertIsNone(pat_ci.search("get item_id_v2 now"))

        pat_cs = exact_text_pattern("Item", case_sensitive=True)
        self.assertIsNone(pat_cs.search("item"))
        self.assertIsNotNone(pat_cs.search("Item"))

    def test_cap_results_ranking_short_and_full(self) -> None:
        items = [
            {"name": "prefix_Foo", "file": "b.py", "line": 1},
            {"name": "mod.foo", "file": "c.py", "line": 2},
            {"name": "mod.Foo", "file": "d.py", "line": 3},
            {"name": "Foo", "file": "e.py", "line": 4},
        ]
        trunc_short: dict[str, int] = {}
        short_ranked = cap_results(
            items,
            limit=3,
            label="defs",
            trunc=trunc_short,
            q="foo",
            raw_query="Foo",
            match_short=True,
        )
        self.assertEqual([x["name"] for x in short_ranked], ["mod.Foo", "Foo", "mod.foo"])
        self.assertEqual(trunc_short, {"defs": 1})

        trunc_full: dict[str, int] = {}
        full_ranked = cap_results(
            items,
            limit=2,
            label="js_defs",
            trunc=trunc_full,
            q="foo",
            raw_query="Foo",
            match_short=False,
        )
        self.assertEqual([x["name"] for x in full_ranked], ["Foo", "prefix_Foo"])
        self.assertEqual(trunc_full, {"js_defs": 2})


class FrameworkGlobServiceTest(FakeRepoTestCase):
    def test_fastapi_and_flask_route_service_glob(self) -> None:
        fa_fp = self.write(
            "services/alpha/routes.py",
            """
            from fastapi import FastAPI
            app = FastAPI()

            @app.get("/api/items")
            def list_items():
                return []
            """,
        )
        fl_fp = self.write(
            "services/beta/views.py",
            """
            from flask import Flask
            app = Flask(__name__)

            @app.route("/api/status", methods=["GET", "POST"])
            def status():
                return {}
            """,
        )
        cfg = ProjectConfig(
            services=(
                ServiceConfig(name="alpha-svc", route_files=("services/alpha/*.py",)),
                ServiceConfig(name="beta-svc", route_files=("services/beta/*.py",)),
            )
        )
        cache = FileCache()
        fa_facts = FastAPIAdapter().extract_facts(DiscoveredFiles(py_files=[str(fa_fp)]), self.root, cache, cfg)
        fl_facts = FlaskAdapter().extract_facts(DiscoveredFiles(py_files=[str(fl_fp)]), self.root, cache, cfg)

        self.assertEqual(len(fa_facts.routes), 1)
        self.assertEqual(fa_facts.routes[0].service, "alpha-svc")
        self.assertEqual(len(fl_facts.routes), 1)
        self.assertEqual(fl_facts.routes[0].service, "beta-svc")
        self.assertEqual(fl_facts.routes[0].method, "GET,POST")
