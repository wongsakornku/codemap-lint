"""Tests for configuration loading, malformed config handling, and text formatters."""
from __future__ import annotations

import contextlib
import io
import json

from code_map import cli
from code_map.config import load_config
from code_map.formatters.text import format_check, format_find
from tests.helpers import FakeRepoTestCase


class ConfigAndFormatterTests(FakeRepoTestCase):
    def test_load_config_from_pyproject_precedence_and_coercions(self) -> None:
        self.write(
            "pyproject.toml",
            """
            [tool.codemap.project]
            exclude = ["tmp/**", "vendor/"]
            api_prefixes = ["/v1/", "/v2/"]
            max_file_bytes = 0

            [tool.codemap.duplicate_helpers.js]
            helperA = "src/a.js"
            helperB = ["src/b.js", "src/c.js"]

            [tool.codemap.baseline]
            unmapped_fetches = ["/v1/legacy"]
            ignored_non_list = "not-a-list"

            [tool.codemap.docs]
            files = ["README.md", "docs/*.md"]
            ignore_tokens = ["skip_me"]
            history_patterns = ["CHANGELOG*"]
            """,
        )

        cfg = load_config(self.root)
        self.assertEqual(cfg.exclude, ("tmp/**", "vendor/"))
        self.assertEqual(cfg.api_prefixes, ("/v1/", "/v2/"))
        self.assertEqual(cfg.max_file_bytes, 0)
        self.assertEqual(cfg.duplicate_helpers.js["helperA"], ("src/a.js",))
        self.assertEqual(cfg.duplicate_helpers.js["helperB"], ("src/b.js", "src/c.js"))
        self.assertEqual(cfg.baseline, {"unmapped_fetches": {"/v1/legacy"}})
        self.assertEqual(cfg.docs.files, ("README.md", "docs/*.md"))
        self.assertEqual(cfg.docs.ignore_tokens, ("skip_me",))
        self.assertEqual(cfg.docs.history_patterns, ("CHANGELOG*",))

        explicit_cfg = load_config(self.root, config_path=self.root / "pyproject.toml")
        self.assertEqual(explicit_cfg.api_prefixes, ("/v1/", "/v2/"))

        self.write(
            ".codemap.toml",
            """
            [project]
            max_file_bytes = true
            """,
        )
        override_bool = load_config(self.root)
        self.assertEqual(override_bool.api_prefixes, ("/api/",))
        self.assertEqual(override_bool.max_file_bytes, 512 * 1024)

        self.write(
            ".codemap.toml",
            """
            [project]
            max_file_bytes = -10
            """,
        )
        override_neg = load_config(self.root)
        self.assertEqual(override_neg.max_file_bytes, 512 * 1024)

    def test_cli_reports_malformed_toml_and_invalid_section_types(self) -> None:
        self.write(".codemap.toml", "[project\nexclude = [\n")

        out_txt, err_txt = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out_txt), contextlib.redirect_stderr(err_txt):
            rc_txt = cli.main(["--root", str(self.root), "--check"])
        self.assertEqual(rc_txt, 2)
        self.assertIn("invalid configuration", err_txt.getvalue())

        out_json, err_json = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out_json), contextlib.redirect_stderr(err_json):
            rc_json = cli.main(["--root", str(self.root), "--check", "--json"])
        self.assertEqual(rc_json, 2)
        self.assertIn("error", json.loads(out_json.getvalue()))

        self.write(".codemap.toml", 'project = "not-a-table"\n')
        out_bad, err_bad = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out_bad), contextlib.redirect_stderr(err_bad):
            rc_bad = cli.main(["--root", str(self.root), "--check"])
        self.assertEqual(rc_bad, 2)
        self.assertIn("invalid configuration", err_bad.getvalue())

    def test_format_check_renders_all_error_and_info_sections(self) -> None:
        text = format_check(
            {
                "unknown_setting_reads": ["BAD_KEY"],
                "unmapped_fetches": [
                    {"raw": "/api/static", "file": "a.js", "line": 3},
                    {"raw": "${base}/api/dyn", "file": "b.js", "line": 7},
                ],
                "method_mismatches": [
                    {"method": "DELETE", "raw": "/api/items", "allowed": ["GET", "POST"], "file": "c.js", "line": 9}
                ],
                "cross_port_fetches": [
                    {"raw": "http://localhost:8001/api/job", "target_server": "worker", "file": "d.js", "line": 11}
                ],
                "missing_onclick_handlers": {"saveItem": [{"file": "index.html", "line": 14}]},
                "missing_dom_ids": {"total-box": [{"file": "app.js", "line": 20}]},
                "unresolved_api_origins": [{"norm": "/api/remote", "file": "e.js", "line": 5}],
                "proxied_fetches": [{"raw": "/api/proxied", "file": "f.js", "line": 8}],
                "unused_settings": ["OLD_SETTING"],
                "unused_window_handlers": ["unusedFn"],
                "unused_env_example": ["UNUSED_ENV"],
                "undeclared_env_reads": ["MISSING_ENV"],
                "suspected_setting_typos": {"TIMOUT": [{"file": "cfg.py", "line": 4}]},
                "duplicate_helpers": {
                    "fmt": [{"canonical": "utils.py", "file": "dup.py", "line": 12}]
                },
                "nested_git_repos": ["r1", "r2", "r3", "r4", "r5", "r6", "r7"],
            }
        )
        self.assertNotIn("OK (0 wiring issues)", text)
        for expected in (
            "unknown_setting_reads: BAD_KEY",
            "/api/static -> a.js:3",
            "[hint: use explicit literal '/api/...' strings instead of dynamic prefix]",
            "DELETE /api/items (allowed: GET,POST) -> c.js:9",
            "http://localhost:8001/api/job (served only on worker) -> d.js:11",
            "saveItem: index.html:14",
            "#total-box: app.js:20",
            "info unresolved_api_origins:",
            "info proxied_fetches:",
            "info unused_settings: OLD_SETTING",
            "info unused_window_handlers: unusedFn",
            "info unused_env_example: UNUSED_ENV",
            "info undeclared_env_reads: MISSING_ENV",
            "info suspected_setting_typos:",
            "info duplicate_helpers (reuse canonical shared helper):",
            "fmt (use utils.py): dup.py:12",
            "contains 7 git repos (r1, r2, r3, r4, r5, ... (+2 more)); rerun with --root <repo>",
        ):
            self.assertIn(expected, text)

        info_only = format_check(
            {
                "proxied_fetches": [{"raw": "/api/ping", "file": "a.js", "line": 2}],
                "nested_git_repos": ["alpha", "beta"],
            }
        )
        self.assertIn("OK (0 wiring issues)", info_only)
        self.assertIn("info proxied_fetches:", info_only)
        self.assertIn("contains 2 git repos (alpha, beta); rerun with --root <repo>", info_only)
        self.assertNotIn("more)", info_only)

    def test_format_find_truncation_grouping_and_empty(self) -> None:
        self.assertIn("(no matches in scanned files)", format_find({"query": "ghost"}))

        rendered = format_find(
            {
                "query": "helper",
                "truncated": {"py_calls": 5},
                "tests": [
                    {"file": "tests/test_a.py", "line": 4, "hits": 3},
                    {"file": "tests/test_b.py", "line": 9, "hits": 1},
                ],
                "tests_total": 4,
                "unclassified": [{"file": "mod.py", "line": 12, "text": "# helper comment"}],
                "unclassified_total": 3,
                "other": [
                    {"file": "README.md", "line": 1, "text": "helper 1"},
                    {"file": "README.md", "line": 2, "text": "helper 2"},
                    {"file": "README.md", "line": 3, "text": "helper 3"},
                    {"file": "README.md", "line": 4, "text": "helper 4"},
                ],
            }
        )
        self.assertIn("# truncated: py_calls +5 (rerun with --all)", rendered)
        self.assertIn("[tests] (top 2 of 4 files, --all for all)", rendered)
        self.assertIn("showing 1 of 3", rendered)
        self.assertIn("README.md: (+2 more hits)", rendered)
        self.assertIn(
            "Next: codemap-lint --find helper --kind definition --kind caller (--all includes docs/comments)",
            rendered,
        )

        with_routes = format_find(
            {
                "query": "/api/items",
                "truncated": {"routes": 3},
                "routes": [{"method": "GET", "path": "/api/items", "file": "app.py", "line": 10}],
            }
        )
        self.assertIn(
            "Next: codemap-lint --trace /api/items --direction both --depth 2"
            " · codemap-lint --find /api/items --kind route --kind caller",
            with_routes,
        )

    def test_format_find_omits_method_bodies_when_many_contexts_match(self) -> None:
        def context(index: int) -> dict:
            return {
                "name": f"Handler.m{index}",
                "file": "Handler.java",
                "line": index,
                "end": index + 2,
                "operators": [{
                    "name": "timeout", "line": index, "end": index + 1,
                    "text": ".timeout(Duration.ofSeconds(1))",
                }],
                "calls": [
                    {"receiver": "repo", "type": "Repo", "method": "save", "line": index + 1},
                    {"receiver": "log", "type": "Logger", "method": "info", "line": index + 2},
                ],
            }

        many = format_find({"query": "m", "java": {"contexts": [context(i) for i in range(1, 5)]}})
        self.assertIn("1-2 .timeout(Duration.ofSeconds(1))", many)
        self.assertIn("repo.save (Repo)", many)
        self.assertNotIn("log.info", many)
        self.assertIn("4 typed calls omitted", many)
        self.assertEqual(many.count("Handler.java"), 1)
        one = format_find({"query": "m", "java": {"contexts": [context(1)]}})
        self.assertIn("repo.save (Repo)", one)
        plain = [dict(context(i), operators=[]) for i in range(1, 5)]
        defs_only = format_find({
            "query": "m",
            "java": {"contexts": plain, "definitions": [
                {"kind": "method", "name": "Handler.m1", "file": "Handler.java", "line": 1},
            ]},
        })
        self.assertNotIn("Handler.m1:1-3", defs_only)
        self.assertIn("method Handler.m1:1", defs_only)

    def test_format_find_groups_java_calls_without_losing_owners_or_types(self) -> None:
        calls = [
            {"name": "save", "file": "Handler.java", "line": 5, "owner": "Handler.first", "receiver_type": "Repo"},
            {"name": "save", "file": "Handler.java", "line": 9, "owner": "Handler.second"},
        ]
        rendered = format_find({"query": "save", "java": {"calls": calls}})
        self.assertEqual(rendered.count("Handler.java"), 1)
        self.assertIn("5: Handler.first -> Repo.save()", rendered)
        self.assertIn("9: Handler.second -> save()", rendered)
