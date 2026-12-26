---
name: codemap-lint
description: Zero-build cross-layer wiring verifier and code map CLI for checking routes, HTMX/DOM targets, env/config reads, and AGENTS.md staleness.
---

# codemap-lint

Prefer CLI commands over reading whole files or invoking large MCP schemas.

## Verification (run after edits)

- Check wiring scoped to current edits: `codemap-lint --diff HEAD --check -q`
- Full repo wiring check: `codemap-lint --check`
- Strict PR gate (exits 1 on errors or info findings): `codemap-lint --diff HEAD --strict`
- Verify `AGENTS.md`, `CLAUDE.md`, and docs: `codemap-lint --check-docs`

## Targeted Lookups

- Find route definitions or callers across layers: `codemap-lint --find /api/orders --kind route`
- Trace upstream/downstream connections: `codemap-lint --trace /api/orders --direction both --depth 2`
- Outline an unfamiliar or large file before reading it: `codemap-lint --outline <path>`
- Use `--json` for structured output or `--limit N` to keep output small.

## Coverage Note

If scan coverage is `partial` or no routes are detected, confirm the affected wiring directly in source or tests.
