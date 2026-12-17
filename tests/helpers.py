"""Shared fake-repo fixture builder for codemap tests."""
from __future__ import annotations

import tempfile
import textwrap
import unittest
from pathlib import Path


class FakeRepoTestCase(unittest.TestCase):
    """Base TestCase providing an isolated temporary repository."""

    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def write(self, rel_path: str, content: str) -> Path:
        fp = self.root / rel_path
        fp.parent.mkdir(parents=True, exist_ok=True)
        fp.write_text(textwrap.dedent(content).lstrip("\n"), encoding="utf-8")
        return fp
