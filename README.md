# codemap-lint

![Terminal demo showing codemap-lint finding a FastAPI route, flagging an HTMX method mismatch, and passing after the fix](docs/codemap-lint-demo.gif)

[![PyPI version](https://img.shields.io/pypi/v/codemap-lint)](https://pypi.org/project/codemap-lint/)
[![Python 3.11+](https://img.shields.io/badge/python-3.11%2B-blue)](https://www.python.org/downloads/)
[![Zero Dependencies](https://img.shields.io/badge/dependencies-zero-brightgreen)](#quick-start)
[![License: MIT](https://img.shields.io/badge/license-MIT-green)](LICENSE)
[![CI Status](https://img.shields.io/github/actions/workflow/status/wongsakornku/codemap-lint/ci.yml?label=CI)](#github-actions-ci)

**Map backend routes and catch broken wiring before it ships.**

`codemap-lint` finds route definitions, inventories SQL, and checks how backend code reads configuration. If your repo also has a frontend, it checks whether requests match backend routes and whether UI hooks point to existing elements and handlers.

## Quick Start

Run this from your repo root with [uv](https://docs.astral.sh/uv/) installed.

```bash
uvx codemap-lint --check
```

You can also install with `python -m pip install codemap-lint` (or `pipx install codemap-lint`) and run `codemap-lint --check` or `python -m code_map --check`. `codemap-lint` ships as prebuilt native Rust wheels on PyPI with zero Python runtime dependencies and works without a project build or index. It also includes a built-in stdio MCP server (`codemap-lint mcp`). See [Installation Notes](docs/cli-reference.md#installation-notes) for local builds from source.

## Where is this route defined?

From a FastAPI repo, look up an endpoint by path. This works in backend-only repos too.

```bash
uvx codemap-lint --find /api/orders --kind route
```

```text
[routes]
  POST /api/orders -> app.py:6 (create_order) [match: literal]
```

### What does the endpoint call?

This backend-only Go example follows `GET /api/orders` from the route registration through the handler, service, and store. Here are the relevant lines from each file.

```go
// main.go, inside main()
mux.HandleFunc("GET /api/orders", listOrders)

// handlers.go
var orders = OrderService{store: OrderStore{}}

func listOrders(w http.ResponseWriter, r *http.Request) {
    w.Write(orders.List())
}

// service.go
func (s OrderService) List() []byte {
    return s.store.FindAll()
}

// store.go
func (s OrderStore) FindAll() []byte {
    return []byte("[]")
}
```

```bash
uvx codemap-lint --trace /api/orders --depth 3
```

![Terminal demo running codemap-lint trace and showing the route, handler, service, and store with file and line numbers](docs/codemap-lint-backend-demo.gif)

```text
  GET /api/orders -> main.go:7
    listOrders via handles -> handlers.go:7
      OrderService.List via calls -> service.go:7
        OrderStore.FindAll via calls -> store.go:5
```

## Did my change break any wiring?

### FastAPI + HTMX

FastAPI registers `POST /api/orders`. The button in *templates/orders.html* sends `GET`.

```html
<button hx-get="/api/orders">Create order</button>
```

`uvx codemap-lint --check -q` reports the call site below and exits with status 1.

```text
FAIL (1 issue, 22ms)
[HTML->API] templates/orders.html:1 GET /api/orders (allowed: POST)
```

Change the button to `hx-post` and rerun the check. The example now exits with status 0.

```text
OK (2 files, 0 issues, 21ms)
```

<details>
<summary>Reproduce the example</summary>

In an empty directory, save the HTML above as *templates/orders.html* and the Python below as *app.py*. Run the check from that directory. The linter reads both files directly, so you can try this without installing FastAPI or starting a server.

```python
from fastapi import FastAPI

app = FastAPI()


@app.post("/api/orders")
def create_order():
    return {"ok": True}
```

</details>

## Which routes and callers does this change affect?

Start with the working FastAPI + HTMX example above. In the next commit, change the route from `POST` to `GET` while the button still sends `POST`.

```bash
uvx codemap-lint --diff HEAD~1 --strict
```

The diff report shows the changed route and the affected template, even though only the Python file changed.

```text
[changed_files]
  M app.py
[routes_in_changed]
  GET /api/orders -> app.py:6 (create_order)
[wiring_errors]
  method_mismatch: POST /api/orders (allowed: GET) -> templates/orders.html:1
Coverage: complete
```

`--strict` exits with status 1 for this wiring error. In CI, pass the PR base ref to check the PR's changes.

## When to use it

`codemap-lint` is built for repos where you want fast, zero-build code navigation (`--outline`, `--find`, `--trace`, `--diff`) and static checks over string-based wiring—whether that is a polyglot web app, REST/HTMX templates, a backend-only service (Python, Go, Rust, Java/Kotlin), or Robot Framework test suites.

If your project is a pure TypeScript monorepo with end-to-end tRPC, GraphQL, or OpenAPI codegen, your type system already covers most API request/route checks. `codemap-lint` is not a replacement for compile-time schemas, though it can still help with edges outside that contract (raw `fetch` calls, webhooks, env/config reads, SQL inventory, doc checks, and zero-build impact traces).

## Supported Stacks

- **Python:** FastAPI, Flask, HTML/Jinja2, Vanilla JS
- **Node.js & Next.js:** Express, Fastify, Hono, Vite middleware/proxy, TanStack Start, Next.js App & Pages APIs
- **Vue:** Inline `<script>` outline, search, API calls, and DOM IDs
- **Go:** Gin, Echo, Chi, Fiber, Go 1.22 `net/http`
- **Rust:** Axum, Actix-web, and Rocket routes, outlines, symbol search, call-graph traces, env var reads, and inline SQL
- **Java / Kotlin:** Spring Boot, Spring WebFlux, Thymeleaf, JSP, `@Value` / `@ConfigurationProperties`
- **HTMX / HTML:** Root-relative request checks in HTML, Go templates, and `templ`; CSS and inline `<style>` `#id` indexing/outlines; inline `<script>` call-graph traces
- **Robot Framework:** Test and keyword outlines, definition/caller search, local resource & Python keyword library traces, and RequestsLibrary route links
- **SQL & Config:** `.sql` DDL/statements, non-minified `.json`, `.env.example`, `application.properties`, `application.yml`, `*.sh`

See [Supported Stacks](docs/supported-stacks.md) for framework-specific behavior and examples.

---

## AI Agents & CI

### AI Agents

Copy this snippet into `AGENTS.md` or `CLAUDE.md`.

```markdown
After editing API routes, configuration, frontend requests, or UI hooks, run `uvx codemap-lint --check`.
If scan coverage is partial or no routes were detected, verify the affected wiring in source or tests.
```

See [AI Agent Templates](docs/agent-templates.md) for navigation and documentation checks.

### GitHub Actions (CI)

```yaml
- uses: astral-sh/setup-uv@v5
- name: Check cross-layer wiring & docs
  run: |
    uvx codemap-lint --check
    uvx codemap-lint --check-docs
```

---

## Key Commands

| Command | Use it to |
| --- | --- |
| `--check` | Find broken requests, HTTP method mismatches, missing DOM IDs or handlers, and env/config issues. |
| `--find /api/orders` | Find route definitions and references across layers (optional repeatable `--path <dir>` scoping). |
| `--trace /api/orders --direction both` | Follow static connections around an endpoint. |
| `--diff HEAD~1 --strict` | Map git changes to affected routes and callers, and fail on scoped wiring errors. |
| `--outline <path>` | See structural signatures and cross-layer hooks before opening a file or directory. |
| `--check-docs` | Find stale references in agent instructions and project docs. |
| `--sql orders` | Inventory matching SQL in migrations and source strings. |
| `mcp` | Run the built-in stdio MCP server exposing analysis tools over JSON-RPC. |

Add `--full` to `--outline` for line ranges or to `--check` for coverage and informational findings. See the [CLI Reference](docs/cli-reference.md) for flags, JSON output, coverage, and benchmarks.

## Configuration

`codemap-lint` works with zero config by auto-discovering your repo layout while respecting `.gitignore` (plus standard caches, `vendor/`, build outputs, worktrees, and minified bundles). For multi-service boundaries, `[external_api]`, HTTP wrappers, or CI baselines, add `.codemap.toml` or `[tool.codemap]` in `pyproject.toml`—see [Configuration Reference](docs/configuration.md).

---

## Documentation

- [CLI Reference](docs/cli-reference.md) — Flags, JSON output, `--parse-cache`, installation notes, and benchmarks
- [Supported Stacks](docs/supported-stacks.md) — Framework-specific extraction and wiring rules
- [Configuration Reference](docs/configuration.md) — `.codemap.toml`, `[external_api]`, wrappers, and baselines
- [AI Agent Templates](docs/agent-templates.md) — Snippets for `AGENTS.md` / `CLAUDE.md` / `.cursorrules`
- [Extending Language & Framework Adapters](docs/extending-languages.md)

## License

MIT License — see [LICENSE](LICENSE) for details.
