# MCP Server Guide

`codemap-lint` includes a built-in local `stdio` JSON-RPC MCP server (`codemap-lint mcp`) with every exposed tool marked `readOnlyHint: true`.

## CLI Hook vs. Lean MCP vs. Full MCP

Choose the lowest-overhead mode that fits your agent workflow (measured in [docs/benchmarks.md](benchmarks.md)):

| Mode | Command | Tools | Serialized Bytes | Est. Schema Tokens | Best For |
| --- | --- | ---: | ---: | ---: | --- |
| CLI Hook | `codemap-lint --diff HEAD --check -q` | 0 | 0 | 0 | Post-edit verification via `hooks/hooks.json` |
| Lean MCP | `codemap-lint mcp --lean` | 5 | 3,431 | ~858 | Day-to-day agent tool use with minimal context overhead |
| Full MCP | `codemap-lint mcp` | 9 | 5,147 | ~1,287 | Full access including `outline`, `sql`, `doctor`, and `explain_config` |

For post-edit guardrails and instruction snippets, see [docs/agent-templates.md](agent-templates.md) and `.claude-plugin/plugin.json`.

## Startup Command & Options

```bash
# Recommended: lean mode (5 core tools)
codemap-lint mcp --lean

# Full mode (all 9 tools)
codemap-lint mcp
```

Allowed startup options:

- `--root <DIR>` — Select the project root directory to analyze.
- `--config <PATH>` — Load a specific configuration file (e.g., `.codemap.toml`).
- `--parse-cache <DIR>` — Enable the file parse cache for faster repeated scans on large repositories.
- `--limit <N>` — Set the default per-category result limit.
- `--lean` — Expose only the 5 core tools (`check`, `diff`, `check_docs`, `find`, `trace`).

> **Note:** `mcp` accepts startup options only. Do not pass analysis flags (`--check`, `--find`, `--diff`, `--outline`, `--sql`, `--check-docs`, `--doctor`, `--explain-config`) on the command line when starting `mcp`; pass those options inside each MCP tool call instead.

## Client Configuration

### Claude Code / Cursor / Antigravity (JSON)

Add the following to your client's MCP configuration file (such as .mcp.json, mcp.json, or claude_desktop_config.json):

```json
{
  "mcpServers": {
    "codemap-lint": {
      "command": "codemap-lint",
      "args": ["mcp", "--lean", "--root", "/path/to/your/repo"]
    }
  }
}
```

If `codemap-lint` is not installed on your `PATH`, you can launch it via `uvx`:

```json
{
  "mcpServers": {
    "codemap-lint": {
      "command": "uvx",
      "args": ["codemap-lint", "mcp", "--lean", "--root", "/path/to/your/repo"]
    }
  }
}
```

To expose all 9 tools instead of the lean set, omit `--lean` from `args`.

### Codex CLI

Register the server with the CLI:

```bash
codex mcp add codemap-lint -- codemap-lint mcp --lean --root /path/to/your/repo
```

Or add it directly in your Codex TOML config (`~/.codex/config.toml`):

```toml
[mcp_servers.codemap-lint]
command = "codemap-lint"
args = ["mcp", "--lean", "--root", "/path/to/your/repo"]
```

### Claude Code Plugin Pack

This repository ships a plugin manifest (`.claude-plugin/plugin.json`) with a zero-token `PostToolUse` CLI hook (`hooks/hooks.json`) and skill instructions (`skills/codemap-lint/SKILL.md`). Use the hook for automatic post-edit verification, and add `codemap-lint mcp --lean` only when you want the agent to call tools over MCP directly.

## Exposed Tools & Parameters

All tools return structured JSON and set `readOnlyHint: true`. Unknown parameters are rejected (`deny_unknown_fields`). Paths passed to tools are relative to the project root selected at startup.

### Lean Mode (`--lean`, 5 tools)

| Tool | Description | Parameters |
| --- | --- | --- |
| `check` | Check cross-layer wiring for routes, callers, DOM IDs, configuration, and environment variables. | `min_confidence` (optional), `hotspots` (bool, default `false`), `errors_only` (bool, default `false`) |
| `diff` | Map Git changes to impacted routes, callers, SQL, and wiring errors. | `git_ref` (optional; omit to compare working tree vs `HEAD`), `min_confidence` (optional), `limit` (optional) |
| `check_docs` | Check that references in project documentation match the current code. | `files` (optional array of relative paths or globs; omit to use configured docs) |
| `find` | Find routes, symbol definitions, callers, or text in the project. | `query` (required; comma-separated for multiple), `limit` (optional), `exact` (bool), `case_sensitive` (bool), `kinds` (optional array), `paths` (optional array of path prefixes) |
| `trace` | Trace a route or symbol's upstream callers, downstream calls, or shortest path to another node. | `start` (required), `to` (optional; mutually exclusive with `direction`), `depth` (optional, default `4`), `direction` (optional, default `downstream`) |

### Additional Tools in Full Mode (`mcp`, 9 tools total)

| Tool | Description | Parameters |
| --- | --- | --- |
| `outline` | Outline a project file or directory, optionally including signatures or documentation. | `path` (required; use `.` for project root), `detail` (optional), `limit` (optional) |
| `sql` | Inventory SQL statements in project SQL files and supported source files. | `filter` (optional), `limit` (optional), `case_sensitive` (bool) |
| `doctor` | Report detected frameworks, file counts, scan coverage, and parse-cache status. | *(none)* |
| `explain_config` | Show the project root, configuration source, default output limit, and HTTP wrapper rules. | *(none)* |

## Further Reading

- [CLI Reference](cli-reference.md) — Full CLI flags, exit codes, JSON output, and installation notes
- [AI Agent Templates](agent-templates.md) — Ready-to-paste `AGENTS.md` / `CLAUDE.md` / `.cursorrules` instructions
- [Benchmarks & OSS Audit](benchmarks.md) — Reproducible latency, RSS, and MCP schema footprint numbers
