# AI Agent Instruction Templates

Replace your code navigation rules in `AGENTS.md`, `CLAUDE.md`, or `.cursorrules` with this snippet.

```markdown
## Code Navigation & Wiring Checks

Use Codemap first for these tasks.

- Unfamiliar file or over 150 lines → `codemap-lint --outline <path>` before a full read.
- Symbol definitions or callers → `codemap-lint --find <symbol> --exact`.
- API route → `codemap-lint --find <full-endpoint-path>`.
- Multi-hop call chain → `codemap-lint --trace <target> --direction both --depth 2`.

Confirm results in source. For routes, verify the HTTP method and mounted prefix. Add `--path <dir>` to scope `--find` queries (e.g., excluding docs). In frontend-only repos without a backend, drop the API route bullet. Use scoped `rg -n -F` for literal text or when Codemap is unavailable, fails, or misses a result.

- After wiring edits, run `codemap-lint --check`. If coverage shows zero routes or requests, or the origin is unresolved, verify in source or tests.
- After renaming or removing files, symbols, or routes, run `codemap-lint --check-docs`.
```

See the [CLI reference](cli-reference.md) for more commands and options.
