# codemap

**Zero-Dependency Cross-Layer Code Map & Wiring Linter for AI Coding Agents**

Pure Python 3.11+ standard library. Zero external packages, zero database, zero cache — runs live in ~70–160 ms directly on your repository.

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
# Run directly without installing
uvx codemap --check

# Or install globally / into your dev environment
pip install codemap
```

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
codemap --find create_order,OrderService --all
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

### 4. `--check-docs` — Keep agent docs honest

Verifies that backticked symbol names, file paths, API routes, and DOM IDs in `AGENTS.md`, `CLAUDE.md`, `.cursorrules`, and `docs/*.md` actually exist in the codebase.

```bash
codemap --check-docs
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
