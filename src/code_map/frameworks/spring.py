"""Spring Boot framework adapter (@RestController / @Controller / @RequestMapping / @*Mapping)."""
from __future__ import annotations

from pathlib import Path
import re

from code_map.core.cache import FileCache
from code_map.core.models import DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef
from code_map.discovery import rel_path
from code_map.frameworks.common import normalize_api_path
from code_map.parsers.java_spring import (
    extract_spring_mapping_specs,
    iter_java_members,
    join_spring_paths,
)

_SPRING_HINT_TOKENS = (
    "@RestController",
    "@Controller",
    "@RequestMapping",
    "@GetMapping",
    "@PostMapping",
    "@PutMapping",
    "@DeleteMapping",
    "@PatchMapping",
)
_MAPPING_RE = re.compile(r"@(?:Get|Post|Put|Delete|Patch|Request)Mapping\b")


class SpringBootAdapter:
    """Extracts Spring MVC / Spring Boot HTTP routes from annotated controllers."""

    name = "spring"

    def detect(self, files: DiscoveredFiles, cache: FileCache) -> bool:
        for fp in files.java_files:
            txt = cache.read_text(fp)
            if any(tok in txt for tok in _SPRING_HINT_TOKENS):
                return True
        return False

    def extract_facts(
        self,
        files: DiscoveredFiles,
        root: Path,
        cache: FileCache,
        config: ProjectConfig,
    ) -> LayerFacts:
        facts = LayerFacts()
        for fp in files.java_files:
            txt = cache.read_text(fp)
            if not _MAPPING_RE.search(txt):
                continue
            rel = rel_path(fp, root)
            lines = cache.read_lines(fp)
            for _lineno, kind, _name, cls_prefix, _end, ann_entries in iter_java_members(lines):
                if kind != "method" or not ann_entries:
                    continue
                for ann_lineno, ann_text in ann_entries:
                    for verb, subpath in extract_spring_mapping_specs(ann_text):
                        full_path = join_spring_paths(cls_prefix, subpath)
                        facts.routes.append(
                            RouteDef(
                                method=verb,
                                path=full_path,
                                norm=normalize_api_path(full_path),
                                file=rel,
                                line=ann_lineno,
                            )
                        )
        return facts
