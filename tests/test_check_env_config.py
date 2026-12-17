"""Tests for .env.example, static AST [settings] extraction, typos, duplicate helpers, and [baseline]."""
from __future__ import annotations

from code_map.core.engine import CodeMapEngine
from tests.helpers import FakeRepoTestCase


class EnvConfigCheckTests(FakeRepoTestCase):
    def test_env_settings_typos_duplicate_helpers_and_baseline(self) -> None:
        self.write(
            ".codemap.toml",
            """
            [settings]
            sources = ["app/config.py:DEFAULT_SETTINGS", "app/schemas.py:SettingsSchema"]
            strict_getters = ["settings_manager.get"]

            [duplicate_helpers.python]
            save_json = "app/store.py"

            [duplicate_helpers.js]
            fmtUsd = ["static/utils.js"]

            [baseline]
            missing_dom_ids = ["legacy-ignored-id"]
            """,
        )
        self.write(
            "app/config.py",
            """
            import os
            TOKEN = os.environ.get("API_TOKEN")
            DEFAULT_SETTINGS = {
                "max_retry_count": 3,
                "unused_setting_x": False,
            }
            """,
        )
        self.write(
            "app/schemas.py",
            """
            class SettingsSchema:
                enable_audit_log: bool = True
            """,
        )
        self.write(
            "app/store.py",
            """
            def save_json():
                pass
            """,
        )
        self.write(
            "app/worker.py",
            """
            def run_job(cfg, settings_manager):
                a = settings_manager.get("max_retry_count")
                b = settings_manager.get("unknown_strict_key")
                c = cfg.get("max_retri_count")  # 1-edit typo
                d = cfg.get("enable_audit_log")
                return a, b, c, d

            def save_json():
                pass
            """,
        )
        self.write(
            "static/utils.js",
            """
            function fmtUsd(v) { return v; }
            document.getElementById('legacy-ignored-id');
            """,
        )
        self.write("static/other.js", "function fmtUsd(v) { return v; }\n")
        self.write(".env.example", "API_TOKEN=\nSH_ONLY_VAR=1\nSTALE_ENV_VAR=1\n")
        self.write("start.sh", "echo $SH_ONLY_VAR\n")

        res = CodeMapEngine(self.root).check()
        self.assertEqual(res["unknown_setting_reads"], ["unknown_strict_key"])
        self.assertEqual(res["unused_settings"], ["unused_setting_x"])
        self.assertEqual(res["unused_env_example"], ["STALE_ENV_VAR"])
        self.assertIn("max_retri_count", res["suspected_setting_typos"])
        self.assertEqual(res["missing_dom_ids"], {})
        self.assertEqual(
            set(res["duplicate_helpers"].keys()),
            {"save_json", "fmtUsd"},
        )
