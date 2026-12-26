# Starter Integrations (ICP Stacks & CI)

Ready-to-copy templates for the three primary server-rendered / polyglot REST stacks where string-based wiring slips past compilers and LSPs.

## 1. Python (FastAPI / Django / Flask) + HTMX / Jinja2

Create a project config at `.codemap.toml` when you want custom API prefixes or doc checks:

```toml
[project]
api_prefixes = ["/api/"]

[docs]
files = ["AGENTS.md", "CLAUDE.md", "docs/*.md"]
```

Post-edit hook snippet (see `hooks/hooks.json` for Claude Code):

```bash
codemap-lint --diff HEAD --check -q
codemap-lint --check-docs --strict
```

Adoption on an existing codebase:

```bash
codemap-lint --check --generate-baseline .codemap-baseline.toml
codemap-lint --check --baseline .codemap-baseline.toml
```

## 2. Go (Chi / Gin / Echo / Fiber / net/http) + templ + HTMX

Go routes and `.templ` HTMX attributes are verified directly without running `go build`:

```bash
codemap-lint --check
codemap-lint --diff HEAD~1 --strict
codemap-lint --trace /api/orders --direction both --depth 2
```

For multi-service setups, declare each service in `.codemap.toml` using `route_files` and `web_files` so cross-service relative requests are flagged.

## 3. Spring Boot + Thymeleaf / Polyglot REST

Check `@Value` / `@ConfigurationProperties` keys, Thymeleaf/JSP actions, and REST routes in one pass:

```bash
codemap-lint --check
codemap-lint --check --format sarif > codemap-lint.sarif
codemap-lint --diff origin/main --pr-summary --strict
```

## Ready-to-Copy CI Workflows

- SARIF Code Scanning upload: [examples/ci/codemap-sarif.yml](../examples/ci/codemap-sarif.yml)
- PR summary comment + strict gate: [examples/ci/codemap-pr-summary.yml](../examples/ci/codemap-pr-summary.yml)
