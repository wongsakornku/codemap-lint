"""Next.js App Router framework adapter (app/**/route.{ts,tsx,js,mjs})."""
from __future__ import annotations

import re
from pathlib import Path

from code_map.core.cache import FileCache
from code_map.core.models import DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef
from code_map.discovery import rel_path
from code_map.frameworks.common import normalize_api_path

NEXT_ROUTE_FILE_RE = re.compile(r"(?:^|/)app/(?:(.+)/)?route\.(?:ts|tsx|js|mjs)$")
_HTTP_VERBS = ("GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS")
_VERB_ALT = "|".join(_HTTP_VERBS)
_EXPORT_FN_PAT = re.compile(rf"^\s*export\s+(?:async\s+)?function\s+({_VERB_ALT})\b")
_EXPORT_CONST_PAT = re.compile(rf"^\s*export\s+(?:const|let|var)\s+({_VERB_ALT})\s*(?::[^=]+)?=")
_EXPORT_LIST_PAT = re.compile(r"^\s*export\s*\{([^}]+)\}")
_ROUTE_GROUP_RE = re.compile(r"^\([^)]+\)$")


def nextjs_route_path(rel: str, api_prefixes: tuple[str, ...] = ("/api/",)) -> str | None:
    """Convert a Next.js App Router file path into an API URL path, or None if not an API route."""
    norm_rel = rel.replace("\\", "/")
    m = NEXT_ROUTE_FILE_RE.search(norm_rel)
    if not m:
        return None
    raw_sub = m.group(1) or ""
    segs = [s for s in raw_sub.split("/") if s and not _ROUTE_GROUP_RE.match(s)]
    url_path = "/" + "/".join(segs) if segs else "/"
    for pref in api_prefixes or ("/api/",):
        trimmed = pref.rstrip("/")
        if url_path == trimmed or url_path.startswith(trimmed + "/"):
            return url_path
    return None


class NextJSAdapter:
    """Extracts App Router API handlers from app/**/route.{ts,tsx,js,mjs}."""

    name = "nextjs"

    def detect(self, files: DiscoveredFiles, cache: FileCache) -> bool:
        for fp in files.ts_files + files.js_non_vendor_files:
            if NEXT_ROUTE_FILE_RE.search(fp.replace("\\", "/")):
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
        if not self.detect(files, cache):
            return facts
        for fp in files.ts_files + files.js_non_vendor_files:
            rel = rel_path(fp, root)
            url_path = nextjs_route_path(rel, config.api_prefixes)
            if not url_path:
                continue
            norm = normalize_api_path(url_path)
            for lineno, line in enumerate(cache.read_lines(fp), 1):
                verbs: list[str] = []
                m = _EXPORT_FN_PAT.match(line) or _EXPORT_CONST_PAT.match(line)
                if m:
                    verbs.append(m.group(1))
                else:
                    lm = _EXPORT_LIST_PAT.match(line)
                    if lm:
                        for item in lm.group(1).split(","):
                            tok = item.strip().split()[-1]
                            if tok in _HTTP_VERBS:
                                verbs.append(tok)
                for verb in verbs:
                    facts.routes.append(
                        RouteDef(
                            method=verb,
                            path=url_path,
                            norm=norm,
                            file=rel,
                            line=lineno,
                        )
                    )
        return facts
