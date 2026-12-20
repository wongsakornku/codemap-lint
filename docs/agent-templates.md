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

## Quick Workflow by Project Type

Choose a starting point based on what the project contains.

| Project | How to follow the code |
| --- | --- |
| Backend only | Find the route, then search each handler or callee by name. In Java and Kotlin, keep the default output to see typed receiver calls under `[java_contexts]` where available. |
| UI only | Find the full name of a JS/TS handler or service method to see its definition, callers, and requests extracted from its body. Inspect the client configuration if the origin is unresolved. |
| Full stack | For a known endpoint, use `--trace <path> --direction both --depth 2` to locate client callers and server handlers. Use `--find <path>` when you need HTTP method and route match candidates. |
| SQL inventory | Use `--sql [filter] --limit 10` to locate statements, then read the source around dynamic fragments to see how they are assembled. |

```sh
codemap-lint --find loadOrders --exact --kind definition --kind caller --limit 8
codemap-lint --trace '/api/orders' --direction both --depth 2
codemap-lint --sql orders --limit 10
```

Open the relevant spans with `--outline` and read the source to confirm each connection. If a result is empty or a connection is missing, search the specific source directory with `rg -n -F`. Broaden a truncated result with `--all` only when you need the remaining locations.

Run `--check` after wiring edits and read the coverage summary before drawing conclusions. With zero route paths or zero checked requests, verify the relevant source or tests separately. Use `-q` for brief error output after checking scope, and `--check-docs` after renaming documented symbols, paths, or routes.
