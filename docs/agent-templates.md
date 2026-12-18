# AI Agent Instruction Templates

Copy this snippet into your project's `AGENTS.md`, `CLAUDE.md`, or `.cursorrules`.

```markdown
## Code Navigation & Wiring Checks (`codemap-lint`)

- **Before reading large files (>150 lines):**
  `codemap-lint --outline <path>` — get symbols and exact line ranges, then read only the needed lines.
- **Trace a symbol or API path:** Start with `codemap-lint --find <query> --exact`. Search the JS/TS service method by full name to see requests inside it. Search the request path to find local routes. For backend call chains, follow each callee by name.
- **Confirm links in source:** Open the reported lines to verify the connection. Use a scoped `rg -n -F` search when Codemap returns no match or misses a link.
- **After editing routes, fetch or Axios calls, HTMX request attributes, event handlers, DOM IDs, or `.env.example`**
  Run `codemap-lint --check` and read its coverage summary. Verify relevant source or tests separately when route or request counts are zero, or when the origin is unresolved.
- **When changing Go or Node.js routes**
  Search the full endpoint path with `codemap-lint --find <path>` and verify the mounted prefix and HTTP method. For Go symbol changes, use `codemap-lint --outline <file.go>` and `codemap-lint --find <symbol> --exact` to find declarations, callers, and Go tests.
- **After renaming or removing files, symbols, or routes:**
  `codemap-lint --check-docs` — keep `AGENTS.md`, `CLAUDE.md`, and `docs/*.md` free of stale references.
```
