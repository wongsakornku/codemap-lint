# Configuration Reference

`codemap` works with zero configuration by auto-discovering Python, HTML/Jinja2, Vanilla JS, `.env.example`, `*.sh`, and Markdown files while respecting `.gitignore`.

To enable project-specific checks or baselines, create `.codemap.toml` in your repository root or add a `[tool.codemap]` section to `pyproject.toml`.

## Full `.codemap.toml` Example

```toml
[project]
# Additional glob patterns to exclude alongside .gitignore
exclude = ["legacy/**", "migrations/**"]
# URL prefixes treated as API endpoints (default: ["/api/"])
api_prefixes = ["/api/", "/v1/"]
# Skip files larger than this byte limit (default: 524288 = 512 KB, 0 = unlimited).
# Minified/bundle JS & HTML files (>=16 KB with >2000-char lines) and generated dirs
# like graphify-out/ or coverage/ are also auto-skipped.
max_file_bytes = 524288

[settings]
# Static AST extraction (never imports target code).
# Supports dict literals (NAME = {...}) and class annotations (class Schema: field: T).
sources = [
  "app/config.py:DEFAULT_SETTINGS",
  "app/schemas.py:SettingsSchema",
]
# Custom getter functions whose first/second string arg is strictly checked against sources
strict_getters = ["settings_manager.get", "_cfg_f"]

# Optional multi-server boundary checks (flags relative fetches targeting another server)
[[services]]
name = "main"
route_files = ["server.py", "routers/public.py"]
web_files = ["templates/index.html", "static/js/main.js"]

[[services]]
name = "admin"
route_files = ["admin_server.py"]
web_files = ["templates/admin.html"]

[duplicate_helpers]
# Flag re-definitions of shared helpers outside their canonical module
python = { save_json_atomic = "app/infra/json_store.py" }
js = { formatMoney = ["static/js/utils.js"] }

[docs]
files = ["AGENTS.md", "CLAUDE.md", ".cursorrules", "docs/**/*.md"]
ignore_tokens = ["/health"]
history_patterns = ["legacy_note"]

[baseline]
# Known accepted wiring issues ignored by --check so CI stays green
unmapped_fetches = ["/api/legacy_endpoint"]
missing_dom_ids = ["legacy-banner"]

[external_api]
# Exact request signatures and the name of the repo or service that owns them.
"GET /api/catalog" = "catalog-service"
"PATCH /api/items/{}" = "inventory-service"
"/api/authorize" = "staff-app"
```

## APIs owned by another repository

Use `[external_api]` for endpoints that you have verified in another service. Use uppercase `METHOD /path` for a request with a known method or just `/path` for a URL reference whose method Codemap could not infer. Copy the normalized `norm` field from `--check --json`, including `{}` for a dynamic segment. Entries match exactly, with no prefix matching.

Codemap checks local routes first. When a relative request has no local route and matches an entry, `--check` reports it under `external_api_requests` as info. It still counts as an unmatched local path in API coverage. Unlisted methods and paths follow the ordinary wiring rules. Codemap uses the table as a declaration of ownership and performs no network requests.

## Using `pyproject.toml`

Wrap the same keys under `[tool.codemap]`:

```toml
[tool.codemap.project]
api_prefixes = ["/api/"]

[tool.codemap.baseline]
missing_dom_ids = ["legacy-banner"]
```
