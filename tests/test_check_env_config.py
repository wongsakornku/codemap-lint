"""Tests for .env.example, static AST [settings] extraction, typos, duplicate helpers, and [baseline]."""
from __future__ import annotations

from code_map.core.engine import CodeMapEngine
from code_map.core.models import Location
from code_map.parsers.javascript import extract_js_env_reads
from tests.helpers import FakeRepoTestCase


class EnvConfigCheckTests(FakeRepoTestCase):
    def test_js_and_ts_environment_reads(self) -> None:
        self.write(
            "app/server.js",
            """
            const url = process.env.APP_URL;
            const {
                API_TOKEN: token = process.env.DEFAULT_TOKEN,
                // Ignore old keys, FAKE_BINDING: oldValue
                WEBHOOK_SECRET = "skip, IGNORED_BINDING = placeholder",
            } = process.env;
            // process.env.IGNORED_LINE
            /*
             * process.env.IGNORED_BLOCK
             */
            const label = "process.env.IGNORED_STRING";
            const result = `process.env.IGNORED_TEMPLATE ${process.env.DISPLAY_NAME}`;
            """,
        )
        self.write("app/worker.mjs", 'const token = process.env["WORKER_TOKEN"];')
        self.write("app/legacy.cjs", "const token = process.env['LEGACY_TOKEN'];")
        self.write("app/client.ts", "const url = import.meta.env.PUBLIC_URL; const mode = process.env.APP_MODE;")
        self.write(
            ".env.example",
            "APP_URL=\nAPI_TOKEN=\nWEBHOOK_SECRET=\nWORKER_TOKEN=\nLEGACY_TOKEN=\nPUBLIC_URL=\nAPP_MODE=\nSTALE_VAR=\n",
        )

        engine = CodeMapEngine(self.root)
        result = engine.check()
        self.assertEqual(result["undeclared_env_reads"], ["DEFAULT_TOKEN", "DISPLAY_NAME"])
        self.assertEqual(result["unused_env_example"], ["STALE_VAR"])
        found = engine.find("API_TOKEN", exact=True)
        self.assertEqual(found["env"]["API_TOKEN"]["reads"], [{"file": "app/server.js", "line": 3}])

    def test_hono_environment_reads_are_opt_in(self) -> None:
        source = "c.env.WEBHOOK_SECRET; c.env.lowercase; unrelated.env.IGNORED;"
        self.assertEqual(extract_js_env_reads(source, "app.ts"), {})
        self.assertEqual(
            extract_js_env_reads(source, "app.ts", include_hono_c_env=True),
            {"WEBHOOK_SECRET": [Location("app.ts", 1)]},
        )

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

    def test_python_one_hop_env_wrapper_detected_in_find_and_check(self) -> None:
        self.write(
            "common/env.py",
            """
            import os

            def get_env(name: str, default: str = "") -> str:
                return os.getenv(name, default)
            """,
        )
        self.write(
            "app/service.py",
            """
            from common.env import get_env

            MODE = get_env("SERVICE_MODE", "dev")
            """,
        )
        self.write(".env.example", "SERVICE_MODE=dev\n")

        engine = CodeMapEngine(self.root)
        check = engine.check()
        self.assertEqual(check["unused_env_example"], [])
        self.assertEqual(check["undeclared_env_reads"], [])

        found = engine.find("SERVICE_MODE", exact=True)
        self.assertEqual(found["env"]["SERVICE_MODE"]["reads"], [{"file": "app/service.py", "line": 3}])
