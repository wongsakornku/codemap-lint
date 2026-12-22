# codemap-lint

[![PyPI version](https://img.shields.io/pypi/v/codemap-lint)](https://pypi.org/project/codemap-lint/)
[![Python 3.11+](https://img.shields.io/badge/python-3.11%2B-blue)](https://www.python.org/downloads/)
[![Zero Dependencies](https://img.shields.io/badge/dependencies-zero-brightgreen)](#why-codemap-lint)
[![License: MIT](https://img.shields.io/badge/license-MIT-green)](LICENSE)
[![CI Status](https://img.shields.io/github/actions/workflow/status/wongsakornku/codemap-lint/ci.yml?label=CI)](#github-actions-ci)

**Zero-dependency code navigation and cross-layer wiring checks for humans and AI coding agents.**

Runs in **~70–160 ms** using only the **Python 3.11+ standard library**—no database, cache daemon, or build step. Compilers catch broken imports; **`codemap-lint` catches broken string bridges** across API routes, HTML `#id` / `hx-target` hooks, inline event handlers, env/config keys, and agent docs.

```text
$ codemap-lint --check
unmapped_fetches:
  /api/orders/export -> static/js/orders.js:31
method_mismatches:
  DELETE /api/orders (allowed: GET,POST) -> static/js/orders.js:42
missing_dom_ids:
  #order-total: static/js/orders.js:58
missing_onclick_handlers:
  exportCsv: templates/orders.html:19
```

---

## Quick Start

```bash
# Run directly without installing
uvx codemap-lint --check

# Or install into your environment
python -m pip install codemap-lint
codemap-lint --check

# Refresh a pipx-installed copy
codemap-lint update

# Or run the latest main branch from GitHub
uvx --from git+https://github.com/wongsakornku/codemap-lint codemap-lint --check
```

Python 3.11 is the minimum supported version. On Python 3.15, run `python3.15 -m pip install codemap-lint` to select that interpreter explicitly.

If you have the gitignored installer scripts in your checkout, use `./install-pypi.sh --python python3.15` to install from PyPI or `./install-local.sh --python python3.15` to install from the checkout.

For restricted agent sandboxes and standalone `zipapp` builds (Node.js, Go, Java), see [Installation Notes](docs/cli-reference.md#installation-notes).

---

## Key Commands

- **`--outline <path>`** — Symbols and exact line ranges for files, directories, and `.sql` migrations.
  ```bash
  codemap-lint --outline src --detail docs --limit 20
  ```
- **`--find <query>` / `--trace <start>`** — Cross-layer search and endpoint call graphs across backend, frontend, config, tests, and docs.
  ```bash
  codemap-lint --find /api/orders
  codemap-lint --trace /api/orders --direction both --depth 2
  ```
- **`--check`** — CI-ready wiring linter for unmapped requests, HTTP method mismatches, missing DOM IDs/handlers, env/config contracts, and scan coverage.
  ```bash
  codemap-lint --check -q
  ```
- **`--check-docs`** — Flags stale backticked names, paths, routes, and DOM IDs in `AGENTS.md`, `CLAUDE.md`, `.cursorrules`, and `docs/*.md`.
  ```bash
  codemap-lint --check-docs
  ```
- **`--sql [filter]`** — Offline SQL inventory across `.sql` files and source strings (Go, JS/TS, Python, Java, Kotlin).
  ```bash
  codemap-lint --sql orders --limit 10
  ```
- **`--diff [REF]`** — Maps git changes to routes, callers, 2-hop upstream dependents, SQL snippets, and scoped wiring errors (`--strict` exits `1` on errors).
  ```bash
  codemap-lint --diff HEAD~1 --strict
  ```

See the [CLI Reference](docs/cli-reference.md) for all flags, JSON schemas, `--parse-cache`, `scan_coverage`, and benchmarks.

---

## Supported Stacks

- **Python:** FastAPI, Flask, HTML/Jinja2, Vanilla JS
- **Node.js & Next.js:** Express, Fastify, Hono, Vite middleware/proxy, TanStack Start, Next.js App & Pages APIs
- **Vue:** Inline `<script>` outline, search, API calls, and DOM IDs
- **Go:** Gin, Echo, Chi, Fiber, Go 1.22 `net/http`
- **Java / Kotlin:** Spring Boot, Spring WebFlux, Thymeleaf, JSP, `@Value` / `@ConfigurationProperties`
- **HTMX / HTML:** Root-relative request checks in HTML, Go templates, and `templ`
- **SQL & Config:** `.sql` DDL/statements, `.env.example`, `application.properties`, `application.yml`, `*.sh`

See [Supported Stacks](docs/supported-stacks.md) for framework-specific behavior and examples.

---

## AI Agents & CI

### AI Agents

Drop the snippet from [AI Agent Templates](docs/agent-templates.md) into `CLAUDE.md`, `AGENTS.md`, or `.cursorrules` so your coding agent verifies cross-layer wiring immediately after every edit—no build or index rebuild required.

### GitHub Actions (CI)

```yaml
- uses: astral-sh/setup-uv@v5
- name: Check cross-layer wiring & docs
  run: |
    uvx codemap-lint --check
    uvx codemap-lint --check-docs
```

---

## Configuration

`codemap-lint` works with zero config by auto-discovering your repo layout while respecting `.gitignore` (plus standard caches, `vendor/`, build outputs, worktrees, and minified bundles). For multi-service boundaries, `[external_api]`, HTTP wrappers, or CI baselines, add `.codemap.toml` or `[tool.codemap]` in `pyproject.toml`—see [Configuration Reference](docs/configuration.md).

---

## Why `codemap-lint`?

- **Zero dependencies, zero setup:** Pure Python 3.11+ standard library—no database, native extensions, or background indexing daemon. Run immediately with `uvx codemap-lint --check`.
- **Fast live scans (~70–160 ms):** Always reads your current files directly, so results are never stale after rapid edits or branch switches.
- **Catches broken string bridges:** Verifies cross-layer contracts that compilers and import linters miss—API routes vs. `fetch`/Axios/HTMX/Thymeleaf/JSP calls, HTTP methods, HTML `#id` / `hx-target` hooks, inline event handlers, and env/Spring config keys.
- **Built for AI coding agents & CI:** Save context tokens with `--outline`, trace blast radius with `--diff` and `--trace`, catch stale docs with `--check-docs`, and gate merges with `--check` exit codes.
- **Honest scan coverage:** Reports `scan_coverage` (`complete`, `partial`, or `unavailable`) with actionable next steps whenever dynamic routes, unresolved origins, or oversized files limit static analysis.

---

## Documentation

- [CLI Reference](docs/cli-reference.md) — Flags, JSON output, `--parse-cache`, installation notes, and benchmarks
- [Supported Stacks](docs/supported-stacks.md) — Framework-specific extraction and wiring rules
- [Configuration Reference](docs/configuration.md) — `.codemap.toml`, `[external_api]`, wrappers, and baselines
- [AI Agent Templates](docs/agent-templates.md) — Snippets for `AGENTS.md` / `CLAUDE.md` / `.cursorrules`
- [Extending Language & Framework Adapters](docs/extending-languages.md)

## License

MIT License — see [LICENSE](LICENSE) for details.
