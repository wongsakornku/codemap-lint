# codemap-lint

![Terminal demo showing codemap-lint finding a FastAPI route, flagging an HTMX method mismatch, and passing after the fix](https://raw.githubusercontent.com/wongsakornku/codemap-lint/main/docs/codemap-lint-demo.gif)

[![PyPI version](https://img.shields.io/pypi/v/codemap-lint)](https://pypi.org/project/codemap-lint/)
[![License: MIT](https://img.shields.io/badge/license-MIT-green)](LICENSE)
[![CI Status](https://img.shields.io/github/actions/workflow/status/wongsakornku/codemap-lint/ci.yml?label=CI)](#github-actions-ci)
[![Zero Dependencies](https://img.shields.io/badge/dependencies-zero-brightgreen)](#quick-start)

**Catch broken frontend↔backend wiring before it ships.**

A zero-build, millisecond Rust verifier for polyglot REST, HTMX, templates, env vars, and `AGENTS.md` — built for CI gates and AI coding agent hooks.

- **Millisecond speed:** Single native Rust binary, zero project build, no precomputed index required.
- **Catches what LSPs miss:** String-based links across languages (`HTML/HTMX ↔ Python/Go/Java/Node/Rust`), env keys, and stale docs.
- **Agent-first output:** Compact by default (`OK` / single-line `[TAG]`) to keep context windows lean, with `--full` when you need detail.

---

## Quick Start

Run from your repo root with zero config:

```bash
# Homebrew (macOS / Linux — also installs short alias: cmlint)
brew install wongsakornku/tap/codemap-lint

# Python / uv (zero runtime dependencies)
uvx codemap-lint --check

# pip / pipx
pip install codemap-lint
# or: pipx install codemap-lint
```

Includes a built-in stdio MCP server (`codemap-lint mcp`). For source builds and upcoming `npx` / `cargo binstall` / GitHub Action channels, see [Installation Notes](docs/cli-reference.md#installation-notes).

## What It Catches

### 1. 404s & HTTP method mismatches (`--check`)

FastAPI registers `POST /api/orders`, while `templates/orders.html` sends `GET`:

```html
<button hx-get="/api/orders">Create order</button>
```

```bash
codemap-lint --check -q
```

```text
FAIL (1 issue, 22ms)
[HTML->API] templates/orders.html:1 GET /api/orders (allowed: POST)
```

Switch `hx-get` to `hx-post` and rerun — exits with status 0:

```text
OK (2 files, 0 issues, 21ms)
```

<details>
<summary>Reproduce the example</summary>

Save the HTML above as `templates/orders.html` and the Python below as `app.py` in an empty directory, then run `codemap-lint --check -q`. No FastAPI installation or running server needed.

```python
from fastapi import FastAPI

app = FastAPI()


@app.post("/api/orders")
def create_order():
    return {"ok": True}
```

</details>

### 2. Cross-layer PR drift (`--diff --strict`)

Change the route in `app.py` from `POST` to `GET` without updating the template:

```bash
codemap-lint --diff HEAD~1 --strict
```

Even though only the Python file changed, `codemap-lint` flags the broken caller in HTML and exits `1`:

```text
[changed_files]
  M app.py
[routes_in_changed]
  GET /api/orders -> app.py:6 (create_order)
[wiring_errors]
  method_mismatch: POST /api/orders (allowed: GET) -> templates/orders.html:1
Coverage: complete
```

### 3. Stale `AGENTS.md` / `CLAUDE.md` references (`--check-docs`)

Verify that file paths, symbols, routes, and DOM IDs cited in your agent instructions still exist:

```bash
codemap-lint --check-docs
```

## AI Agent Hooks & CI

### AI Agent Post-Edit Hook

Prefer a deterministic CLI hook (zero MCP schema overhead) over heavy tool lists. Add this to `AGENTS.md` or `CLAUDE.md`:

```markdown
After editing API routes, configuration, frontend requests, or UI hooks, run `codemap-lint --diff HEAD --check -q`.
If scan coverage is partial or no routes were detected, verify the affected wiring in source or tests.
```

More snippets in [AI Agent Templates](docs/agent-templates.md).

### GitHub Actions (CI)

```yaml
- uses: astral-sh/setup-uv@v5
- name: Check cross-layer wiring & docs
  run: |
    uvx codemap-lint --check
    uvx codemap-lint --check-docs
```

## Fast Navigation (`--find`, `--trace`, `--outline`)

Locate a route or trace a backend-only call chain without booting the app:

```bash
codemap-lint --find /api/orders --kind route
```

```text
[routes]
  POST /api/orders -> app.py:6 (create_order) [match: literal]
```

```bash
codemap-lint --trace /api/orders --depth 3
```

![Terminal demo running codemap-lint trace and showing the route, handler, service, and store with file and line numbers](https://raw.githubusercontent.com/wongsakornku/codemap-lint/main/docs/codemap-lint-backend-demo.gif)

```text
  GET /api/orders -> main.go:7
    listOrders via handles -> handlers.go:7
      OrderService.List via calls -> service.go:7
        OrderStore.FindAll via calls -> store.go:5
```

## When to Use It

`codemap-lint` shines in **server-rendered, hypermedia, and polyglot REST** repos where string-based wiring slips past compilers and LSPs — FastAPI/Django/Flask + HTMX/Jinja2/JS, Go + templ/HTMX, Spring Boot + Thymeleaf, and Node/Next.js/Rust services without end-to-end codegen.

If you're in a pure TypeScript monorepo with end-to-end tRPC, GraphQL, or OpenAPI codegen, your type system already covers most API checks. Even there, `codemap-lint` still catches drift outside the schema (raw `fetch` calls, webhooks, env/config reads, and stale agent instructions).

## Supported Ecosystems

| Layer | Frameworks & Formats |
| --- | --- |
| **Python** | FastAPI, Flask, Django, Django Ninja, Jinja2, Vanilla JS, Python 3.12+ AST (`type`, `match`, `except*`) |
| **Go** | Gin, Echo, Chi, Fiber, Gorilla Mux, Huma, Go 1.22+ `net/http`, `templ`/HTML templates |
| **Java / Kotlin** | Spring Boot, WebFlux, `@HttpExchange`/`@GetExchange`, Thymeleaf, JSP, `@Value`/`@ConfigurationProperties`, records/text blocks |
| **Node / Frontend** | Express, Fastify, Hono, Koa, Elysia, Vite proxy, TanStack Start, SvelteKit, tRPC, Next.js App/Pages, Vue inline `<script>`, `oxc_parser` JS/TS outlines |
| **Rust** | Axum, Actix-web, Rocket routes, outlines, call-graph traces, env reads, inline SQL |
| **HTML / HTMX / CSS** | Root-relative requests in HTML/Go templates/`templ`, `#id` & class selector outlines, inline `<script>` traces |
| **Config & Env** | `.env.example`, `application.properties`, `application.yml`, non-minified `.json`, `*.sh` |

Also included: SQL inventory (`--sql`), Robot Framework outlines & RequestsLibrary links, MCP tool/resource extraction, custom `route_rules` in `.codemap.toml`, `--doctor` compatibility checks, and stdio MCP server (`codemap-lint mcp`). See [Supported Stacks](docs/supported-stacks.md) for details.

## Key Commands

| Command | Purpose |
| --- | --- |
| `--check` | Verify frontend↔backend routes, HTTP methods, DOM IDs, handlers, and env/config reads. |
| `--diff HEAD~1 --strict` | Map git changes to affected routes/callers and fail on scoped wiring errors. |
| `--check-docs` | Find stale references in `AGENTS.md`, `CLAUDE.md`, and project docs. |
| `--find /api/orders` | Locate routes, symbols, callers, and `[css_selectors]` across layers (supports repeatable `--path <dir>`, reports hidden hits when `--kind` filters). |
| `--trace /api/orders --direction both` | Follow static call chains around an endpoint (excludes unrelated `obj.method()` receivers in JS/TS and Python). |
| `--outline <path>` | Inspect signatures with `:line` ranges, CSS selectors, and cross-layer hooks (auto-summarizes large directories). |
| `--sql orders` | Inventory matching SQL in migrations and source strings. |
| `mcp` | Run the built-in stdio MCP server over JSON-RPC. |

Pass `--full` to `--outline` (full directory details) or `--check` (coverage & info findings). See [CLI Reference](docs/cli-reference.md) for all flags, JSON output, and benchmarks.

## Configuration

Works with zero config while respecting `.gitignore` (plus standard caches, `vendor/`, build outputs, worktrees, and minified bundles). Scan commands refuse unsafe roots (`/`, home, users root) and multi-repo parent directories unless a project marker (`.git`, `.codemap.toml`, `pyproject.toml`) is present, with an unmarked-root safety cap (`CODEMAP_MAX_DISCOVER_FILES`, default `80000`). For multi-service boundaries, `[external_api]`, HTTP wrappers, custom `route_rules`, or CI baselines, add `.codemap.toml` or `[tool.codemap]` in `pyproject.toml`.

## Documentation

- [CLI Reference](docs/cli-reference.md) — Flags, JSON output, `--parse-cache`, installation notes, benchmarks
- [Supported Stacks](docs/supported-stacks.md) — Framework-specific extraction and wiring rules
- [Configuration Reference](docs/configuration.md) — `.codemap.toml`, `[external_api]`, wrappers, baselines
- [AI Agent Templates](docs/agent-templates.md) — Snippets for `AGENTS.md` / `CLAUDE.md` / `.cursorrules`
- [MCP Server Guide](docs/mcp.md) — Lean 5-tool & full 9-tool stdio MCP setup (Claude Code, Cursor, Codex, Antigravity)
- [CI & Stack Integrations](docs/integrations.md) — GitHub Actions (SARIF & PR summary) and starter templates
- [Benchmarks & OSS Audit](docs/benchmarks.md) — Latency, RSS, MCP schema footprint, catch-rate fixtures
- [Extending Language & Framework Adapters](docs/extending-languages.md)

## License

MIT License — see [LICENSE](LICENSE) for details.
