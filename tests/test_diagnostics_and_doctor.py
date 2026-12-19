"""Tests for per-file/adapter fault isolation, atomic parse cache, and --doctor."""
from __future__ import annotations

import contextlib
import io
import json
import os
import time
from pathlib import Path

from code_map import cli
from code_map.core.cache import FileCache, atomic_write_text, sweep_stale_tmp_files
from code_map.core.engine import CodeMapEngine
from code_map.core.models import ProjectConfig
from tests.helpers import FakeRepoTestCase


class _CrashingAdapter:
    name = "broken_sample_adapter"

    def detect(self, files, cache) -> bool:
        return True

    def extract_facts(self, files, root, cache, config):
        raise RuntimeError("boom in sample adapter")


class DiagnosticsAndDoctorTests(FakeRepoTestCase):
    def test_syntax_error_and_crashing_adapter_are_isolated_into_diagnostics(self) -> None:
        self.write("broken.py", "from fastapi import FastAPI\n@app.get('/x')\ndef broken_fn(:\n    pass\n")
        self.write("app.py", "def healthy():\n    return 1\n")

        engine = CodeMapEngine(self.root)
        check_res = engine.check()
        codes = {d["code"]: d for d in check_res["diagnostics"]}
        self.assertIn("PY001", codes)
        self.assertEqual(codes["PY001"]["file"], "broken.py")

        from code_map.frameworks.fastapi import FastAPIAdapter

        engine.framework_adapters = (_CrashingAdapter(), FastAPIAdapter())
        isolated_res = engine.check()
        diag_codes = {d["code"] for d in isolated_res["diagnostics"]}
        self.assertIn("ADAPTER_ERROR", diag_codes)
        self.assertIn("PY001", diag_codes)

    def test_atomic_write_and_stale_tmp_sweep(self) -> None:
        cache_dir = self.root / ".cache"
        target = cache_dir / "js-sample.json"
        atomic_write_text(target, '{"ok":true}')
        self.assertEqual(target.read_text(encoding="utf-8"), '{"ok":true}')

        dead_pid = 99999999
        stale = cache_dir / f"js-old.json.tmp.{dead_pid}"
        stale.write_text("leftover", encoding="utf-8")
        old_time = time.time() - 60.0
        os.utime(stale, (old_time, old_time))

        recent_dead = cache_dir / f"js-fresh.json.tmp.{dead_pid}"
        recent_dead.write_text("fresh", encoding="utf-8")

        live = cache_dir / f"js-live.json.tmp.{os.getpid()}"
        live.write_text("active", encoding="utf-8")
        os.utime(live, (old_time, old_time))

        removed = sweep_stale_tmp_files(cache_dir, min_age_seconds=5.0)
        self.assertEqual(removed, 1)
        self.assertFalse(stale.exists())
        self.assertTrue(recent_dead.exists())
        self.assertTrue(live.exists())

    def test_doctor_reports_files_frameworks_oversized_and_cache(self) -> None:
        self.write(".codemap.toml", "[project]\nmax_file_bytes = 100\n")
        self.write(
            "api.py",
            "from fastapi import FastAPI\napp = FastAPI()\n@app.get('/api/ping')\ndef ping(): return {'ok': True}\n",
        )
        self.write("ui.js", "import axios from 'axios';\nexport function load() { return axios.get('/api/ping'); }\n")
        self.write("huge.py", "x = '" + ("a" * 300) + "'\n")

        cache_dir = self.root / ".cache" / "parse"
        engine = CodeMapEngine(self.root, parse_cache=cache_dir)
        engine.check()
        doc = engine.doctor()

        self.assertEqual(doc["files"]["python"], 1)
        self.assertEqual(doc["files"]["js"], 1)
        self.assertEqual(doc["skipped_oversized"], ["huge.py"])
        self.assertIn("fastapi", doc["detected_frameworks"])
        self.assertTrue(doc["parse_cache"]["enabled"])
        self.assertGreaterEqual(doc["parse_cache"]["entries"], 1)

        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            rc = cli.main(["--root", str(self.root), "--doctor", "--json"])
        self.assertEqual(rc, 0)
        payload = json.loads(out.getvalue())
        self.assertEqual(payload["detected_frameworks"], ["fastapi"])
        self.assertEqual(payload["skipped_oversized"], ["huge.py"])

        txt_out = io.StringIO()
        with contextlib.redirect_stdout(txt_out):
            rc_txt = cli.main(["--root", str(self.root), "--doctor"])
        self.assertEqual(rc_txt, 0)
        self.assertIn("frameworks: fastapi", txt_out.getvalue())
