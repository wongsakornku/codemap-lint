"""Environment template (.env.example) and shell script (*.sh) parser."""
from __future__ import annotations

import re
from pathlib import Path

from code_map.core.cache import FileCache
from code_map.core.models import LayerFacts, Location
from code_map.discovery import rel_path

_ENV_DECL_PAT = re.compile(r"""^\s*#?\s*([A-Z][A-Z0-9_]*)\s*=""")
_SH_ENV_PAT = re.compile(r"""\$\{?([A-Z][A-Z0-9_]*)""")


def extract_env_shell_facts(
    env_files: list[str],
    shell_files: list[str],
    root: Path,
    cache: FileCache,
) -> LayerFacts:
    """Extract env variable declarations from .env.example and uses from *.sh."""
    facts = LayerFacts()
    for fp in env_files:
        rel = rel_path(fp, root)
        for lineno, line in enumerate(cache.read_lines(fp), 1):
            m = _ENV_DECL_PAT.match(line)
            if m:
                facts.env_decls.setdefault(m.group(1), []).append(Location(rel, lineno))
    for fp in shell_files:
        rel = rel_path(fp, root)
        for lineno, line in enumerate(cache.read_lines(fp), 1):
            for k in set(_SH_ENV_PAT.findall(line)):
                facts.env_sh.setdefault(k, []).append(Location(rel, lineno))
    return facts
