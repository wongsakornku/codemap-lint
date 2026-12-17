"""JSON formatter for machine-readable output."""
from __future__ import annotations

import json
from typing import Any


def _prune_empty(obj: Any) -> Any:
    """Recursively omit empty list/dict entries while keeping scalars like 0, False, and ''."""
    if isinstance(obj, dict):
        pruned: dict[Any, Any] = {}
        for k, v in obj.items():
            pv = _prune_empty(v)
            if pv == [] or pv == {}:
                continue
            pruned[k] = pv
        return pruned
    if isinstance(obj, list):
        return [_prune_empty(item) for item in obj]
    return obj


def format_json(data: Any, *, compact: bool = True) -> str:
    payload = _prune_empty(data) if compact else data
    if compact:
        return json.dumps(payload, separators=(",", ":"), ensure_ascii=False)
    return json.dumps(payload, indent=2, ensure_ascii=False)
