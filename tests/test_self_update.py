"""Plans for `codemap update` without invoking pipx."""
from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from code_map.self_update import in_pipx_venv, local_install_path, plan_update

_SRC_DIR = str(Path(__file__).resolve().parent.parent / "src")


class PlanUpdateTests(unittest.TestCase):
    def test_local_file_url_becomes_a_force_reinstall(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            url = json.dumps({"dir_info": {}, "url": Path(tmp).as_uri()})
            plan = plan_update(
                Path("/home/example/Library/Application Support/pipx/venvs/sample-package"),
                url,
                "/opt/homebrew/bin/pipx",
            )
        self.assertEqual(plan.code, 0)
        self.assertEqual(plan.argv, ("/opt/homebrew/bin/pipx", "install", "--force", tmp))

    def test_missing_checkout_is_an_error(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            missing = Path(tmp) / "absent"
            url = json.dumps({"dir_info": {}, "url": missing.as_uri()})
            plan = plan_update(Path("/opt/pipx/venvs/sample-package"), url, "pipx")
        self.assertEqual(plan.code, 2)
        self.assertEqual(plan.argv, ())
        self.assertIn("missing", plan.message)

    def test_pypi_url_upgrades_the_pipx_package(self) -> None:
        url = json.dumps({"url": "https://files.pythonhosted.org/packages/ab/sample_package-0.1.0.whl"})
        plan = plan_update(Path("/opt/pipx/venvs/sample-package"), url, "pipx")
        self.assertEqual(plan.argv, ("pipx", "upgrade", "sample-package"))

    def test_index_install_without_direct_url_in_custom_pipx_home(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            prefix = Path(tmp) / "sample-package"
            prefix.mkdir()
            (prefix / "pipx_metadata.json").write_text("{}", encoding="utf-8")
            plan = plan_update(prefix, None, "pipx")
        self.assertEqual(plan.argv, ("pipx", "upgrade", "sample-package"))

    def test_editable_install_does_not_reinstall(self) -> None:
        url = json.dumps({"dir_info": {"editable": True}, "url": "file:///home/example/Projects/sample-package"})
        plan = plan_update(Path("/opt/pipx/venvs/sample-package"), url, "pipx")
        self.assertEqual(plan.code, 0)
        self.assertEqual(plan.argv, ())
        self.assertIn("editable", plan.message)

    def test_non_pipx_prefix_is_left_alone(self) -> None:
        plan = plan_update(Path("/usr/local"), None, "pipx")
        self.assertEqual(plan.code, 2)
        self.assertIn("pipx install", plan.message)
        self.assertFalse(in_pipx_venv(Path("/usr/local")))

    def test_file_url_decodes_the_path(self) -> None:
        raw = json.dumps({"url": "file:///home/example/My%20Projects/sample-package"})
        self.assertEqual(local_install_path(raw), Path("/home/example/My Projects/sample-package"))


class UpdateCliTests(unittest.TestCase):
    def _run(self, *args: str) -> subprocess.CompletedProcess[str]:
        env = {**os.environ, "PYTHONPATH": _SRC_DIR}
        return subprocess.run(
            [sys.executable, "-m", "code_map", *args],
            capture_output=True,
            text=True,
            env=env,
        )

    def test_help_lists_update(self) -> None:
        result = self._run("--help")
        self.assertEqual(result.returncode, 0)
        self.assertIn("update", result.stdout)

    def test_update_rejects_other_options(self) -> None:
        result = self._run("update", "--check")
        self.assertEqual(result.returncode, 2)
        self.assertIn("update takes no other options", result.stderr)

    def test_update_outside_pipx_does_not_reinstall(self) -> None:
        if in_pipx_venv(Path(sys.prefix)):
            self.skipTest("test interpreter is a pipx venv")
        result = self._run("update")
        self.assertEqual(result.returncode, 2)
        self.assertIn("pipx install", result.stderr)
        self.assertEqual(result.stdout, "")
