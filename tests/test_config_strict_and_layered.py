"""Tests for strict config keys, layered user config, duplicate routes, and confidence filtering."""
from __future__ import annotations

import contextlib
import io
import json
import os
from unittest import mock

from code_map import cli
from code_map.config import load_config
from code_map.core.engine import CodeMapEngine
from code_map.core.models import ApiCall
from tests.helpers import FakeRepoTestCase


class ConfigStrictAndLayeredTests(FakeRepoTestCase):
    def test_unknown_config_keys_are_rejected(self) -> None:
        self.write(".codemap.toml", "[unknown_section]\nflag = true\n")
        with self.assertRaisesRegex(ValueError, "unknown key\\(s\\) in config root: unknown_section"):
            load_config(self.root)

        self.write(".codemap.toml", '[project]\nexclude = ["dist/**"]\ntypo_key = 123\n')
        with self.assertRaisesRegex(ValueError, "unknown key\\(s\\) in \\[project\\]: typo_key"):
            load_config(self.root)

        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            rc = cli.main(["--root", str(self.root), "--check", "--json"])
        self.assertEqual(rc, 2)
        self.assertIn("typo_key", json.loads(out.getvalue())["error"])

    def test_layered_user_config_is_overridden_by_project_config(self) -> None:
        xdg_dir = self.root / "_xdg"
        user_cfg = xdg_dir / "codemap-lint" / "config.toml"
        user_cfg.parent.mkdir(parents=True, exist_ok=True)
        user_cfg.write_text(
            '[project]\nexclude = ["tmp/**"]\napi_prefixes = ["/user/"]\n[output]\nlimit = 15\n',
            encoding="utf-8",
        )
        self.write(
            ".codemap.toml",
            '[project]\napi_prefixes = ["/v2/"]\n',
        )

        with mock.patch.dict(os.environ, {"XDG_CONFIG_HOME": str(xdg_dir)}):
            cfg = load_config(self.root)
        self.assertEqual(cfg.exclude, ("tmp/**",))
        self.assertEqual(cfg.api_prefixes, ("/v2/",))
        self.assertEqual(cfg.output_limit, 15)
        self.assertEqual(cfg.source, (self.root / ".codemap.toml").resolve())

    def test_duplicate_routes_detection_and_baseline(self) -> None:
        self.write(
            "routes_a.py",
            "from fastapi import FastAPI\napp = FastAPI()\n@app.get('/api/items')\ndef list_items_a(): return []\n",
        )
        self.write(
            "routes_b.py",
            "from fastapi import FastAPI\napp = FastAPI()\n@app.get('/api/items')\ndef list_items_b(): return []\n",
        )
        engine = CodeMapEngine(self.root)
        chk = engine.check()
        self.assertEqual(len(chk["duplicate_routes"]), 1)
        dup = chk["duplicate_routes"][0]
        self.assertEqual((dup["method"], dup["path"]), ("GET", "/api/items"))
        self.assertEqual(len(dup["locations"]), 2)

        self.write(
            ".codemap.toml",
            '[baseline]\nduplicate_routes = ["GET /api/items"]\n',
        )
        chk_baselined = CodeMapEngine(self.root).check()
        self.assertEqual(chk_baselined["duplicate_routes"], [])

    def test_confidence_grading_and_min_confidence_filter(self) -> None:
        static_call = ApiCall(raw="/api/missing", norm="/api/missing", method="GET", file="a.js", line=1, via="fetch")
        dyn_call = ApiCall(
            raw="/api/items/${id}",
            norm="/api/items/{}",
            method="GET",
            file="a.js",
            line=2,
            via="fetch",
            dynamic=True,
        )
        origin_call = ApiCall(
            raw="/api/remote",
            norm="/api/remote",
            method="GET",
            file="a.js",
            line=3,
            via="axios",
            origin_dynamic=True,
        )
        self.assertEqual(static_call.effective_confidence, "high")
        self.assertEqual(dyn_call.effective_confidence, "medium")
        self.assertEqual(origin_call.effective_confidence, "low")

        self.write(
            "client.js",
            "fetch('/api/missing-static');\nfetch(`/api/missing/${itemId}`);\n",
        )
        res_all = CodeMapEngine(self.root).check(min_confidence="low")
        self.assertEqual(
            [c["norm"] for c in res_all["unmapped_fetches"]],
            ["/api/missing-static", "/api/missing/{}"],
        )

        res_high = CodeMapEngine(self.root).check(min_confidence="high")
        self.assertEqual([c["norm"] for c in res_high["unmapped_fetches"]], ["/api/missing-static"])
