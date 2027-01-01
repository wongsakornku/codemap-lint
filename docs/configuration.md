# Configuration Reference

`codemap-lint` works with zero configuration by auto-discovering Python, HTML/Jinja2, Vanilla JS, `.env.example`, `*.sh`, and Markdown files while respecting `.gitignore`.

To enable project-specific checks or baselines, create `.codemap.toml` in your repository root or add a `[tool.codemap]` section to `pyproject.toml`.

Codemap selects a config each time it runs. An explicit `--config FILE` wins, followed by `.codemap.toml` at the project root and then `[tool.codemap]` in the root `pyproject.toml`. Use `--root` to select another project or package. Run `codemap-lint --explain-config --json` to see the selected root, config file, effective output limit, and wrapper rules.

## Full `.codemap.toml` Example

```toml
[project]
# Additional glob patterns to exclude alongside .gitignore
exclude = ["legacy/**", "migrations/**"]
# URL prefixes treated as API endpoints (default: ["/api/"])
api_prefixes = ["/api/", "/v1/"]
# Skip files larger than this byte limit (default: 524288 = 512 KB). 0 uses the default.
# Minified/bundle JS & HTML files (>=16 KB with >2000-char lines) and generated dirs
# like graphify-out/ or coverage/ are also auto-skipped.
max_file_bytes = 524288

[output]
# Project default for sections capped by --limit (0 = unlimited, default: 40)
limit = 12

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
# Exact tokens or fnmatch glob patterns (e.g. "LLMWIKI/**") to skip in --check-docs
ignore_tokens = ["/health", "LLMWIKI/**"]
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

[[wrappers.http]]
module = "src/lib/http.ts"
symbol = "requestApi"
method_arg = 0
path_arg = 1
```

## Output limit

Set `[output].limit` to a non-negative integer. An explicit `--limit` overrides the project default and `--all` removes the cap. The limit applies to capped `--find` sections and informational sections in text `--check`. Wiring errors, JSON check results, and the check exit status use the full results.

## Project HTTP wrappers

Declare the project-relative JavaScript or TypeScript file, its exported function name, and the zero-based argument positions for the method and path. Use the export name in `symbol` even when the caller imports it under an alias. Use `default` for a default export.

```ts
import { requestApi as send } from "./lib/http";
send("POST", "/api/accounts");
```

Codemap follows direct relative ES module imports and treats a literal root-relative path or HTTP URL as an API request even outside the configured API prefixes. Imported names with detected shadowing in the caller file are skipped. Namespace imports, alias paths from TypeScript configuration, and transitive re-exports are outside this rule's import resolution. Codemap reads call sites statically and reports runtime arguments such as variables or interpolated paths under `unresolved_api_wrappers`. A known path with an unresolved method is still checked for path coverage.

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
