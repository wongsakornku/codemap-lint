# AI Agent Instruction Templates

Copy the snippet below into your project's `AGENTS.md`, `CLAUDE.md`, or `.cursorrules` so AI coding agents use `codemap` automatically before grepping or reading whole files.

```markdown
## Code Navigation & Wiring Checks (`codemap`)

Prefer `codemap` over raw `grep` or reading whole files (live, zero-cache, ~100 ms):

- **Before reading large files (>150 lines):**
  `codemap --outline <path>` — get symbols and exact line ranges, then read only the needed lines.
- **When tracing a symbol, API route, DOM ID, config key, or env var across layers:**
  `codemap --find <query>` (supports `--exact` for whole-word matches, `-s` / `--case-sensitive` for short or uppercase identifiers like `PORT`, comma-separated `--find a,b`, `--all` / `--limit 0` if truncated, `--root <subdir>` to scope monorepos, and `--json` for compact output with empty sections omitted).
  Use `grep`/`rg` only for regex patterns, logs, CSS, or `.env` files.
- **After editing routes, fetch or Axios calls, HTMX request attributes, event handlers, DOM IDs, or `.env.example`**
  Run `codemap --check` and fix wiring errors before finishing. Use `codemap --check -q` to hide informational findings.
- **When changing Go or Node.js routes**
  Search the full endpoint path with `codemap --find <path>` and verify the mounted prefix and HTTP method. For Go symbol changes, use `codemap --outline <file.go>` and `codemap --find <symbol> --exact` to find declarations, callers, and Go tests.
- **After renaming or removing files, symbols, or routes:**
  `codemap --check-docs` — keep `AGENTS.md`, `CLAUDE.md`, and `docs/*.md` free of stale references.
```
