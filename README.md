# codemap

[![Python 3.11+](https://img.shields.io/badge/python-3.11%2B-blue)](https://www.python.org/downloads/)
[![Zero Dependencies](https://img.shields.io/badge/dependencies-zero-brightgreen)](#why-codemap)
[![License: MIT](https://img.shields.io/badge/license-MIT-green)](LICENSE)
[![CI Status](https://img.shields.io/github/actions/workflow/status/wongsakornku/codemap-lint/ci.yml?label=CI)](#github-actions-ci)

**Zero-Dependency Cross-Layer Code Map & Wiring Linter for AI Coding Agents**

Pure Python 3.11+ standard library (uses built-in `tomllib` — no `tomli` or third-party packages). Zero database, zero cache — runs live in ~70–160 ms directly on your repository.

---

## Why `codemap`?

Traditional Repo Maps and Knowledge Graphs (Aider Repo Map, Tree-sitter call graphs, LSP, embedding indexes) excel at AST symbol graphs within one language, **but miss the string-literal bridges that hold web apps together**:

| Capability | Repo Map / Tree-sitter / Graph | `codemap` |
|---|---|---|
| **Cross-layer string bridges** (`fetch('/api/orders/' + id)` ↔ `@router.post("/{id}")`) | Misses string-literal URLs & template concatenations | First-class route ↔ fetch & HTTP method verification |
| **HTML ↔ JS wiring** (`onclick="save()"` ↔ `window.save`, `getElementById('x')` ↔ `id="x"`) | Separate parsers, unlinked | Flags broken handlers & missing DOM IDs |
| **Cache / DB / Index warm-up** | Requires cache or graph rebuilds that go stale mid-edit | **Zero cache** — always reflects live files on disk |
| **Dependencies** | Tree-sitter grammars, embeddings, or Node/JVM runtimes | **Pure Python 3.11+ stdlib** (`uvx` / `pip` in <1s) |
| **Wiring & Docs Linter** | Navigation only | `--check` & `--check-docs` fail CI on broken links or stale agent docs |

---

## Installation

```bash
# Run directly without installing (PyPI package: codemap-lint)
uvx codemap-lint --check

# Or install into your environment (provides the `codemap` CLI)
pip install codemap-lint
codemap --check

# Try directly from GitHub before PyPI release
uvx --from git+https://github.com/wongsakornku/codemap-lint codemap --check
```

> **Agent Sandbox tip:** When an AI coding agent runs inside a restricted sandbox where directories outside the active workspace aren't mounted, install non-editably (`pip install /path/to/codemap-lint` or `pip install git+https://github.com/wongsakornku/codemap-lint.git`) instead of `pip install -e ...` so `codemap` works immediately inside any project environment.

---

## Core Modes

### 1. `--outline <file>` — Save tokens before reading large files

Returns symbols and exact line ranges for Python (including FastAPI/Flask route badges and module constants), HTML/Jinja2 (`<style>`, `<script>`, `{% include %}`, landmark `#id`s), and Vanilla JS.

```bash
codemap --outline app/routes.py
```

```text
# app/routes.py (142 lines)
12-18   fn      get_orders      GET /api/orders
20-34   fn      create_order    POST /api/orders
36-88   class   OrderService
40-62   method  OrderService.validate
```

### 2. `--find <query>` — Cross-layer trace in one command

Traces a symbol, API route, DOM ID, config key, env var, or free-text string across Python AST, JS, HTML/Jinja2, `.env.example`, shell scripts, tests, and docs — with `[unclassified]` fallback for 100% recall.

```bash
codemap --find /api/orders
codemap --find on_message --exact
codemap --find create_order,OrderService --all
```

```text
# find: /api/orders
[routes]
  GET /api/orders -> app/routes.py:12
  POST /api/orders -> app/routes.py:20
[fetches]
  /api/orders -> static/js/orders.js:18 (in loadOrders)
  /api/orders -> static/js/orders.js:42 (in deleteOrder)
[tests]
  tests/test_orders.py:14 (3 hits)
```

### 3. `--check` — Cross-layer wiring linter (CI-ready)

Catches broken cross-layer contracts before they ship (exits `1` on errors):

- **Unmapped fetches:** `fetch(...)` / `api(...)` URLs with no matching FastAPI/Flask route
- **HTTP method mismatches:** `fetch('/api/orders', { method: 'DELETE' })` against a `GET`/`POST`-only route
- **Missing event handlers:** `onclick` / `onchange` / `oninput` / `onsubmit` calling undefined JS functions
- **Missing DOM IDs:** `getElementById(...)` / `querySelector('#...')` missing from templates or JS-built HTML
- **Unused globals & env templates:** dead `window.*` bindings and stale `.env.example` keys
- **Opt-in contracts (`.codemap.toml`):** multi-service cross-port checks, static AST settings validation + Levenshtein-1 typo detection, and canonical helper duplicate checks

```bash
codemap --check
codemap --check --json
```

```text
method_mismatches:
  DELETE /api/orders (allowed: GET,POST) -> static/js/orders.js:42
missing_dom_ids:
  #order-total: static/js/orders.js:58
missing_onclick_handlers:
  exportCsv: templates/orders.html:19
```

### 4. `--check-docs` — Keep agent docs honest

Verifies that backticked symbol names, file paths, API routes, and DOM IDs in `AGENTS.md`, `CLAUDE.md`, `.cursorrules`, and `docs/*.md` actually exist in the codebase.

```bash
codemap --check-docs
```

---

## Quick Setup for AI Agents

Paste this short rule block into your `CLAUDE.md`, `AGENTS.md`, or `.cursorrules`:

```markdown
## Code Navigation (`codemap`)
- Large files (>150 lines): run `codemap --outline <file>` first, then read only needed lines.
- Trace symbols, routes, DOM `#id`s, or env vars: `codemap --find <query>`.
- After editing routes, `fetch()`, `on*` handlers, or DOM IDs: `codemap --check`.
- After renaming or removing files or symbols: `codemap --check-docs`.
```

See [docs/agent-templates.md](docs/agent-templates.md) for the full template.

---

## GitHub Actions (CI)

```yaml
- uses: astral-sh/setup-uv@v5
- name: Check cross-layer wiring & docs
  run: |
    uvx codemap-lint --check
    uvx codemap-lint --check-docs
```

---

## Zero Config by Default (Optional `.codemap.toml`)

`codemap` auto-discovers your repository layout from the project root while respecting `.gitignore` (plus `.venv`, `node_modules`, `__pycache__`, `dist`, `build`, `vendor/`).

Need multi-service boundaries, static settings key validation, or CI baselines? Add `.codemap.toml` or `[tool.codemap]` in `pyproject.toml`. See [docs/configuration.md](docs/configuration.md).

---

## Documentation

- [Configuration Reference](docs/configuration.md)
- [AI Agent Templates (`AGENTS.md` / `CLAUDE.md` / `.cursorrules`)](docs/agent-templates.md)
- [Extending Language & Framework Adapters](docs/extending-languages.md)

---

## Roadmap

- **v0.1 (Current):** Python (FastAPI, Flask) + HTML/Jinja2 + Vanilla JS + `.env.example` / `*.sh` + `--check-docs`
- **v0.2:** Next.js (App Router `route.ts` ↔ `fetch()`, `.tsx` outline, `process.env.*`)
- **v0.3:** Java / Spring Boot (`@RequestMapping` / `@GetMapping` ↔ Thymeleaf/JSP/JS, `@Value`)

---

## License

MIT License — see [LICENSE](LICENSE) for details.
