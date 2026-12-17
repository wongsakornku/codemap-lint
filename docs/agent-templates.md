# AI Agent Instruction Templates

Copy the snippet below into your project's `AGENTS.md`, `CLAUDE.md`, or `.cursorrules` so AI coding agents use `codemap` automatically before grepping or reading whole files.

```markdown
## Code Navigation & Wiring Checks (`codemap`)

Prefer `codemap` over raw `grep` or reading whole files (live, zero-cache, ~100 ms):

- **Before reading large files (>150 lines):**
  `codemap --outline <path>` — get symbols and exact line ranges, then read only the needed lines.
- **When tracing a symbol, API route, DOM ID, config key, or env var across layers:**
  `codemap --find <query>` (supports comma-separated `--find a,b` and `--all` / `--limit 0` if truncated).
  Use `grep`/`rg` only for regex patterns, logs, CSS, or `.env` files.
- **After editing routes, `fetch()`, `on*` handlers, DOM `#id`s, or `.env.example`:**
  `codemap --check` — fix any reported wiring errors before finishing.
- **After renaming or removing files, symbols, or routes:**
  `codemap --check-docs` — keep `AGENTS.md`, `CLAUDE.md`, and `docs/*.md` free of stale references.
```
