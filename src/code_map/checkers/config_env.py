"""Environment variable, opt-in settings contract, typo, and duplicate helper checkers."""
from __future__ import annotations

from collections import defaultdict
import difflib
import re
from typing import Any

from code_map.core.cache import FileCache
from code_map.core.models import DiscoveredFiles, LayerFacts, ProjectConfig


_BUILTIN_RUNTIME_ENV = frozenset(
    {
        "NODE_ENV",
        "NEXT_RUNTIME",
        "VERCEL",
        "VERCEL_URL",
        "CI",
        "PORT",
        "HOST",
        "PWD",
        "HOME",
        "PATH",
        "USER",
        "TZ",
        "DEBUG",
    }
)


def _one_edit(a: str, b: str) -> bool:
    """Return True if Levenshtein distance is 1 or one adjacent transposition."""
    if a == b or abs(len(a) - len(b)) > 1:
        return False
    if len(a) == len(b):
        diff = [i for i in range(len(a)) if a[i] != b[i]]
        return len(diff) == 1 or (
            len(diff) == 2 and diff[1] == diff[0] + 1 and a[diff[0]] == b[diff[1]] and a[diff[1]] == b[diff[0]]
        )
    short, long_ = (a, b) if len(a) < len(b) else (b, a)
    return any(long_[:i] + long_[i + 1 :] == short for i in range(len(long_)))


def check_config_and_env(
    facts: LayerFacts,
    discovered: DiscoveredFiles,
    cache: FileCache,
    config: ProjectConfig,
) -> dict[str, Any]:
    """Check .env.example usage, opt-in config keys/typos, and opt-in duplicate helpers."""
    unused_env_example = sorted(
        k for k in facts.env_decls if k not in facts.env_reads and k not in facts.env_sh
    )
    base_undeclared_env = config.baseline.get("undeclared_env_reads", set())
    undeclared_env_reads = (
        sorted(
            k
            for k in facts.env_reads
            if k not in facts.env_decls and k not in _BUILTIN_RUNTIME_ENV and k not in base_undeclared_env
        )
        if facts.env_decls
        else []
    )

    base_unknown = config.baseline.get("unknown_setting_reads", set())
    unknown_setting_reads: list[str] = []
    unused_settings: list[str] = []
    suspected_setting_typos: dict[str, list[dict[str, Any]]] = {}

    if facts.config_defs or facts.config_strict_reads:
        unknown_setting_reads = sorted(
            k for k in facts.config_strict_reads if k not in facts.config_defs and k not in base_unknown
        )

        web_words: set[str] = set()
        for fp in discovered.web_files:
            web_words.update(re.findall(r"\b([a-z][a-z0-9_]*)\b", cache.read_text(fp)))

        unused_settings = sorted(
            k for k in facts.config_defs if k not in facts.config_used_keys and k not in web_words
        )

        known_list = sorted(facts.config_defs)
        match_cache: dict[str, bool] = {}
        for key, locs in sorted(facts.config_typo_candidates.items()):
            if key in facts.config_defs:
                continue
            if key not in match_cache:
                close = difflib.get_close_matches(key, known_list, n=1, cutoff=0.88)
                match_cache[key] = bool(close) and _one_edit(key, close[0])
            if match_cache[key]:
                suspected_setting_typos[key] = [loc.to_dict() for loc in locs]

    duplicate_helpers: dict[str, list[dict[str, Any]]] = defaultdict(list)
    if config.duplicate_helpers.python:
        for name, locs in facts.py_top_defs.items():
            canon = config.duplicate_helpers.python.get(name)
            if canon:
                for loc in locs:
                    if loc.file != canon:
                        duplicate_helpers[name].append({**loc.to_dict(), "canonical": canon})
    if config.duplicate_helpers.js:
        for name, locs in facts.js_defs.items():
            allowed = config.duplicate_helpers.js.get(name)
            if allowed:
                for loc in locs:
                    if loc.file not in allowed:
                        duplicate_helpers[name].append({**loc.to_dict(), "canonical": ", ".join(allowed)})

    return {
        "unknown_setting_reads": unknown_setting_reads,
        "unused_settings": unused_settings,
        "unused_env_example": unused_env_example,
        "undeclared_env_reads": undeclared_env_reads,
        "suspected_setting_typos": suspected_setting_typos,
        "duplicate_helpers": dict(sorted(duplicate_helpers.items())),
    }
