use clap::{Parser, ValueEnum};
use rmcp::schemars::{self, JsonSchema};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::config::{load_baseline_file, load_config};
use crate::constants::{ERROR_KEYS, INFO_KEYS, MAX_TRACE_DEPTH, VERSION};
use crate::diff_scope::DiffScope;
use crate::discovery::{ScanBlock, find_project_root, scan_block_reason};
use crate::engine::CodeMapEngine;
use crate::formatters::{
    format_budget_outline, format_check, format_check_docs, format_compact_check,
    format_compact_outline, format_diff, format_doctor, format_find_with_filters, format_json,
    format_outline, format_pr_summary, format_sql, format_trace_with_depth, outline_fits,
};
use crate::hotspots::{GitDiffOutcome, git_diff_files};
use crate::models::ProjectConfig;
use crate::sarif::{build_baseline_toml, format_sarif_check, format_sarif_check_docs};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub(crate) enum OutputFormat {
    #[default]
    Text,
    Json,
    Sarif,
}

#[derive(Clone, Copy, Debug, Default, ValueEnum, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Confidence {
    #[default]
    Low,
    Medium,
    High,
}

#[derive(Clone, Copy, Debug, Default, ValueEnum, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Direction {
    #[default]
    Downstream,
    Upstream,
    Both,
}

#[derive(Clone, Debug, ValueEnum, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Definition,
    Caller,
    Route,
    Text,
}

#[derive(Clone, Copy, Debug, Default, ValueEnum, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum OutlineDetail {
    #[default]
    Structure,
    Signatures,
    Docs,
}

#[derive(Clone, Debug, clap::Subcommand)]
enum Command {
    /// Print package-manager upgrade instructions
    Update,
    /// Start the local stdio MCP server
    Mcp,
}

#[derive(Parser, Debug)]
#[command(name = "codemap-lint", version = VERSION, about = "Zero-build cross-layer wiring verifier for CI and AI coding agents")]
pub struct Args {
    #[arg(long, global = true, default_value = "", overrides_with = "root")]
    root: String,
    #[arg(long, global = true, default_value = "", overrides_with = "config")]
    config: String,
    #[arg(long, global = true)]
    parse_cache: Option<PathBuf>,
    #[arg(long)]
    explain_config: bool,
    #[arg(long)]
    doctor: bool,
    /// Show structural signatures and hooks (PATH defaults to project root)
    #[arg(long, default_value = "", num_args = 0..=1, default_missing_value = ".", value_name = "PATH")]
    outline: String,
    /// Detail level for --outline --full or --json (structure, signatures, or docs)
    #[arg(long, value_enum)]
    detail: Option<OutlineDetail>,
    #[arg(long, num_args = 0..=1, default_missing_value = "")]
    sql: Option<String>,
    #[arg(long, default_value = "")]
    find: String,
    #[arg(long, default_value = "")]
    trace: String,
    #[arg(long, default_value = "")]
    to: String,
    #[arg(long, default_value_t = 4)]
    depth: i64,
    /// Direction for --trace without --to (default: downstream)
    #[arg(long, value_enum)]
    direction: Option<Direction>,
    #[arg(long)]
    check: bool,
    /// Show detailed text for --outline and --check
    #[arg(long, short = 'v', visible_alias = "verbose")]
    full: bool,
    /// Compatibility flag for the default compact text output
    #[arg(long)]
    compact: bool,
    /// Limit --outline text to approximately TOKENS tokens
    #[arg(long, value_name = "TOKENS", allow_hyphen_values = true)]
    budget: Option<i64>,
    /// Show Git impact, or scope --outline/--check to changes vs HEAD or REF
    #[arg(long, num_args = 0..=1, default_missing_value = "", value_name = "REF")]
    diff: Option<String>,
    #[arg(long, value_enum, default_value_t = Confidence::Low)]
    min_confidence: Confidence,
    /// Include 90-day git change hotspots in --check --full or --json
    #[arg(long)]
    hotspots: bool,
    #[arg(long, num_args = 0..)]
    check_docs: Option<Vec<String>>,
    #[arg(long, allow_hyphen_values = true)]
    limit: Option<i64>,
    #[arg(long)]
    all: bool,
    #[arg(long, value_enum)]
    kind: Vec<Kind>,
    /// Scope --find to specific relative or absolute path(s); repeat for multiple
    #[arg(long)]
    path: Vec<String>,
    #[arg(long)]
    exact: bool,
    #[arg(short = 's', long)]
    case_sensitive: bool,
    #[arg(long)]
    strict: bool,
    #[arg(short = 'q', long)]
    errors_only: bool,
    /// Emit a Markdown PR summary of changed routes, wiring errors, and unprotected mutating routes
    #[arg(long)]
    pr_summary: bool,
    #[arg(long = "json", overrides_with = "as_json")]
    as_json: bool,
    /// Output format (text, json, or sarif for --check / --check-docs)
    #[arg(long, value_enum)]
    format: Option<OutputFormat>,
    /// Load baseline suppressions from a TOML or JSON file
    #[arg(long, value_name = "PATH")]
    baseline: Option<PathBuf>,
    /// Generate a [baseline] TOML file from current findings (stdout if PATH omitted)
    #[arg(long, num_args = 0..=1, default_missing_value = "", value_name = "PATH")]
    generate_baseline: Option<String>,
    /// Expose only the 5 core tools (check, diff, check_docs, find, trace) in mcp mode
    #[arg(long, global = true)]
    lean: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

fn select_kinds(result: &Value, kinds: &[String]) -> Value {
    let mut keys = vec!["query", "error", "note", "scan_coverage"];
    if kinds.iter().any(|k| k == "route") {
        keys.push("routes");
    }
    if kinds.iter().any(|k| k == "caller") {
        keys.extend(["fetches", "webclient"]);
    }
    if kinds.iter().any(|k| k == "text") {
        keys.extend([
            "css_selectors",
            "text",
            "other",
            "unclassified",
            "unclassified_total",
        ]);
    }
    let mut selected = serde_json::Map::new();
    if let Some(obj) = result.as_object() {
        for k in &keys {
            if let Some(v) = obj.get(*k) {
                selected.insert((*k).to_string(), v.clone());
            }
        }
        for lang in ["js", "python", "java", "go", "rust", "robot"] {
            if let Some(symbols) = obj.get(lang).and_then(|v| v.as_object()) {
                let mut picked = serde_json::Map::new();
                if kinds.iter().any(|k| k == "definition")
                    && let Some(v) = symbols.get("definitions")
                    && v.as_array().is_some_and(|a| !a.is_empty())
                {
                    picked.insert("definitions".into(), v.clone());
                }
                if kinds.iter().any(|k| k == "caller")
                    && let Some(v) = symbols.get("calls")
                    && v.as_array().is_some_and(|a| !a.is_empty())
                {
                    picked.insert("calls".into(), v.clone());
                }
                if !picked.is_empty() {
                    selected.insert(lang.into(), Value::Object(picked));
                }
            }
        }
        if let Some(trunc) = obj.get("truncated").and_then(|v| v.as_object()) {
            let mut suffixes: Vec<&str> = Vec::new();
            if kinds.iter().any(|k| k == "definition") {
                suffixes.extend(["_defs", "_definitions"]);
            }
            if kinds.iter().any(|k| k == "caller") {
                suffixes.push("_calls");
            }
            let kept: serde_json::Map<_, _> = trunc
                .iter()
                .filter(|(k, _)| {
                    keys.contains(&k.as_str()) || suffixes.iter().any(|s| k.ends_with(s))
                })
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            selected.insert("truncated".into(), Value::Object(kept));
        }
        let mut filtered_out = serde_json::Map::new();
        let trunc = obj.get("truncated").and_then(|v| v.as_object());
        for (key, label) in [
            ("routes", "routes"),
            ("fetches", "fetches"),
            ("webclient", "webclient"),
            ("css_selectors", "css_selectors"),
            ("text", "text"),
            ("other", "other"),
            ("unclassified", "unclassified"),
            ("dom_ids", "dom_ids"),
            ("onclicks", "onclicks"),
            ("env", "env"),
            ("includes", "includes"),
        ] {
            if keys.contains(&key) {
                continue;
            }
            let base = if key == "unclassified" {
                obj.get("unclassified_total")
                    .and_then(|v| v.as_u64())
                    .or_else(|| obj.get(key).and_then(|v| v.as_array()).map(|a| a.len() as u64))
                    .unwrap_or(0)
            } else {
                obj.get(key)
                    .and_then(|v| v.as_array())
                    .map(|a| a.len() as u64)
                    .unwrap_or(0)
            };
            let extra = trunc
                .and_then(|t| t.get(key))
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let total = base + extra;
            if total > 0 {
                filtered_out.insert(label.into(), json!(total));
            }
        }
        for (lang, prefix) in [
            ("js", "js"),
            ("python", "py"),
            ("java", "java"),
            ("go", "go"),
            ("rust", "rust"),
            ("robot", "robot"),
        ] {
            if let Some(symbols) = obj.get(lang).and_then(|v| v.as_object()) {
                let kept_lang = selected.get(lang).and_then(|v| v.as_object());
                for (sub, val) in symbols {
                    if kept_lang.is_some_and(|m| m.contains_key(sub)) {
                        continue;
                    }
                    let base = val.as_array().map(|a| a.len() as u64).unwrap_or(0);
                    let trunc_key = format!("{prefix}_{sub}");
                    let extra = trunc
                        .and_then(|t| t.get(&trunc_key))
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    let total = base + extra;
                    if total > 0 {
                        let label = if sub == "definitions" {
                            format!("{prefix}_defs")
                        } else {
                            trunc_key
                        };
                        filtered_out.insert(label, json!(total));
                    }
                }
            }
        }
        if !filtered_out.is_empty() {
            selected.insert("filtered_out".into(), Value::Object(filtered_out));
        }
    }
    Value::Object(selected)
}

fn input_error(message: &str, as_json: bool) -> i32 {
    if as_json {
        println!("{}", format_json(&json!({"error": message})));
    } else {
        eprintln!("codemap-lint: {message}");
    }
    2
}

fn load_diff_scope(root: &Path, git_ref: &str, as_json: bool) -> Option<DiffScope> {
    match git_diff_files(root, git_ref) {
        GitDiffOutcome::Ok { git_ref, files } => Some(DiffScope::new(git_ref, files)),
        GitDiffOutcome::Err { git_ref, error, .. } => {
            eprintln!("codemap-lint: warning: {error}; diff scope unavailable");
            if as_json {
                println!("{}", format_json(&json!({"ref": git_ref, "error": error})));
            }
            None
        }
    }
}

pub(crate) fn find_results(
    engine: &mut CodeMapEngine,
    query: &str,
    limit: usize,
    exact: bool,
    case_sensitive: bool,
    kinds: &[Kind],
    paths: &[String],
) -> Vec<Value> {
    let mut queries: Vec<String> = query
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    if queries.is_empty() {
        queries.push(query.to_owned());
    }
    let kinds: Vec<String> = kinds
        .iter()
        .map(|kind| kind.to_possible_value().unwrap().get_name().to_owned())
        .collect();
    let kinds_opt = (!kinds.is_empty()).then_some(kinds.as_slice());
    let results =
        engine.find_many_with_paths(&queries, limit, exact, case_sensitive, kinds_opt, paths);
    if kinds.is_empty() {
        results
    } else {
        results
            .iter()
            .map(|result| select_kinds(result, &kinds))
            .collect()
    }
}

pub(crate) fn config_details(root: &Path, config: &ProjectConfig, limit: usize) -> Value {
    let source = config
        .source
        .as_ref()
        .map(|p| p.to_string_lossy())
        .unwrap_or("defaults".into());
    json!({"root": root.to_string_lossy(), "config": source, "limit": limit, "http_wrappers": config.http_wrappers})
}

pub(crate) fn retain_errors(result: &mut Value) {
    let keep_nested = result.get("skipped").is_some();
    if let Some(obj) = result.as_object_mut() {
        for key in INFO_KEYS {
            if keep_nested && *key == "nested_git_repos" {
                continue;
            }
            obj.remove(*key);
        }
        for key in ["coverage", "scan_coverage", "diagnostics", "hotspots"] {
            obj.remove(key);
        }
    }
}

pub fn main() -> i32 {
    crate::profile::reset();
    let code = run_main();
    crate::profile::dump_to_stderr();
    code
}

fn cap_rayon_threads() {
    if std::env::var("RAYON_NUM_THREADS")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .is_some_and(|n| n > 0)
    {
        return;
    }
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2);
    let threads = cpus.saturating_sub(2).clamp(1, 8);
    let _ = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build_global();
}

fn run_main() -> i32 {
    cap_rayon_threads();
    let args = Args::parse();
    if matches!(args.command, Some(Command::Update)) {
        eprintln!(
            "codemap-lint: update via your package manager (e.g. uv tool upgrade codemap-lint, pipx upgrade codemap-lint, or pip install -U codemap-lint)"
        );
        return 2;
    }
    let mcp = matches!(args.command, Some(Command::Mcp));
    if mcp
        && (args.explain_config
            || args.doctor
            || !args.outline.is_empty()
            || args.sql.is_some()
            || !args.find.is_empty()
            || !args.trace.is_empty()
            || args.check
            || args.diff.is_some()
            || args.pr_summary
            || args.check_docs.is_some()
            || args.as_json
            || args.format.is_some()
            || args.baseline.is_some()
            || args.generate_baseline.is_some()
            || args.full
            || args.compact
            || args.budget.is_some()
            || args.hotspots
            || args.strict
            || args.errors_only
            || args.exact
            || args.case_sensitive
            || !args.path.is_empty()
            || args.direction.is_some()
            || args.depth != 4
            || !matches!(args.min_confidence, Confidence::Low))
    {
        return input_error(
            "mcp takes startup options only; pass analysis options in the tool call",
            false,
        );
    }
    if args.as_json && matches!(args.format, Some(fmt) if fmt != OutputFormat::Json) {
        return input_error("--json cannot be combined with a non-json --format", false);
    }
    let output_format = if args.as_json {
        OutputFormat::Json
    } else {
        args.format.unwrap_or(OutputFormat::Text)
    };
    let as_json = output_format == OutputFormat::Json;
    let is_sarif = output_format == OutputFormat::Sarif;
    let unsupported_sarif_mode = args.explain_config
        || args.doctor
        || !args.outline.is_empty()
        || args.sql.is_some()
        || !args.find.is_empty()
        || !args.trace.is_empty()
        || args.pr_summary
        || (args.diff.is_some() && !args.check);
    if is_sarif && unsupported_sarif_mode {
        return input_error(
            "--format sarif is supported with --check and --check-docs",
            false,
        );
    }
    if args.lean && !mcp {
        return input_error("--lean requires mcp", as_json);
    }
    if !args.kind.is_empty() && args.find.is_empty() {
        return input_error("--kind requires --find", as_json);
    }
    if !args.path.is_empty() && args.find.is_empty() {
        return input_error("--path requires --find", as_json);
    }
    if args.detail.is_some() && args.outline.is_empty() {
        return input_error("--detail requires --outline", as_json);
    }
    if args.budget.is_some()
        && (args.outline.is_empty() || as_json || is_sarif || args.check_docs.is_some())
    {
        return input_error("--budget requires text output from --outline", as_json);
    }
    let budget = match args.budget.map(usize::try_from).transpose() {
        Ok(budget) => budget,
        Err(_) => return input_error("--budget must be a non-negative integer", as_json),
    };
    if args.limit.is_some_and(|n| n < 0) {
        return input_error("--limit must be a non-negative integer", as_json);
    }
    if args.depth < 0 {
        return input_error("--depth must be a non-negative integer", as_json);
    }
    if args.depth as usize > MAX_TRACE_DEPTH {
        return input_error(
            &format!("--depth must be at most {MAX_TRACE_DEPTH}"),
            as_json,
        );
    }
    if !args.to.is_empty() && args.trace.is_empty() {
        return input_error("--to requires --trace", as_json);
    }
    if args.direction.is_some() && (args.trace.is_empty() || !args.to.is_empty()) {
        return input_error("--direction requires --trace without --to", as_json);
    }
    if args.explain_config
        && (args.check
            || args.diff.is_some()
            || args.pr_summary
            || !args.find.is_empty()
            || !args.outline.is_empty()
            || args.sql.is_some()
            || args.check_docs.is_some()
            || args.doctor
            || !args.trace.is_empty())
    {
        return input_error(
            "--explain-config cannot be combined with a search or check",
            as_json,
        );
    }
    let root = if args.root.is_empty() {
        find_project_root(&std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
    } else {
        PathBuf::from(&args.root)
            .canonicalize()
            .unwrap_or_else(|_| PathBuf::from(&args.root))
    };
    if !root.is_dir() {
        return input_error(
            &format!("project root is not a directory: {}", root.display()),
            as_json,
        );
    }
    if !args.explain_config
        && let Some(block) = scan_block_reason(&root)
    {
        if matches!(block, ScanBlock::NestedGit(_)) && args.check {
            // --check keeps the existing nested-repo skip payload and exit code.
        } else {
            return input_error(&block.message(&root), as_json);
        }
    }
    let mut cfg_cand = None;
    if !args.config.is_empty() {
        let mut cand = PathBuf::from(&args.config);
        if !cand.is_absolute() {
            let cwd = std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(&cand);
            cand = if cwd.is_file() {
                cwd
            } else {
                root.join(&args.config)
            };
        }
        if !cand.is_file() {
            return input_error(&format!("config file not found: {}", args.config), as_json);
        }
        cfg_cand = Some(cand);
    }
    let mut config = match load_config(&root, cfg_cand.as_deref(), None) {
        Ok(c) => c,
        Err(exc) => {
            return input_error(
                &format!(
                    "invalid configuration in {}: {exc}",
                    cfg_cand
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| root.display().to_string())
                ),
                as_json,
            );
        }
    };
    if let Some(base_path) = &args.baseline {
        let mut resolved = base_path.clone();
        if !resolved.is_absolute() {
            let cwd = std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(&resolved);
            resolved = if cwd.is_file() {
                cwd
            } else {
                root.join(base_path)
            };
        }
        let loaded = match load_baseline_file(&resolved) {
            Ok(map) => map,
            Err(exc) => return input_error(&exc, as_json),
        };
        for (k, vals) in loaded {
            config.baseline.entry(k).or_default().extend(vals);
        }
    }
    if args.generate_baseline.is_some() {
        config.baseline.clear();
    }
    let mut limit = args
        .limit
        .map(|n| n as usize)
        .unwrap_or(config.output_limit);
    if args.all {
        limit = 0;
    }
    if mcp {
        return match crate::mcp::run(root, config, args.parse_cache, limit, args.lean) {
            Ok(()) => 0,
            Err(error) => input_error(&format!("MCP server: {error:#}"), false),
        };
    }
    if args.explain_config {
        let source = config
            .source
            .as_ref()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| "defaults".into());
        if as_json {
            println!("{}", format_json(&config_details(&root, &config, limit)));
        } else {
            println!("root: {}\nconfig: {source}\nlimit: {limit}", root.display());
            for rule in &config.http_wrappers {
                println!(
                    "wrapper: {}:{} (method_arg={}, path_arg={})",
                    rule.module, rule.symbol, rule.method_arg, rule.path_arg
                );
            }
        }
        return 0;
    }
    let mut engine = CodeMapEngine::new(root, Some(config), args.parse_cache);
    let compact = !args.full && !as_json && !is_sarif;
    if let Some(docs) = args.check_docs {
        let res = engine.check_docs(if docs.is_empty() {
            None
        } else {
            Some(docs.as_slice())
        });
        if is_sarif {
            println!("{}", format_sarif_check_docs(&res));
        } else if as_json {
            println!("{}", format_json(&res));
        } else {
            println!("{}", format_check_docs(&res));
        }
        if res.get("skipped").is_some() {
            return 2;
        }
        if res
            .get("missing_docs")
            .and_then(|v| v.as_array())
            .is_some_and(|a| !a.is_empty())
        {
            return 2;
        }
        let has_missing = res
            .get("missing")
            .and_then(|v| v.as_array())
            .is_some_and(|a| !a.is_empty());
        let has_agent_issues = res
            .get("agent_doc_issues")
            .and_then(|v| v.as_array())
            .is_some_and(|a| !a.is_empty());
        return if has_missing || (args.strict && has_agent_issues) {
            1
        } else {
            0
        };
    }
    if !args.outline.is_empty() {
        let detail = match args.detail {
            Some(OutlineDetail::Signatures) => "signatures",
            Some(OutlineDetail::Docs) => "docs",
            _ => "structure",
        };
        let scope = if let Some(git_ref) = &args.diff {
            let Some(scope) = load_diff_scope(&engine.root, git_ref, as_json) else {
                return 1;
            };
            Some(scope)
        } else {
            None
        };
        let views = [
            (if compact { "signatures" } else { detail }, compact),
            ("signatures", true),
        ];
        let view_count = if args.full && budget.is_some() { 2 } else { 1 };
        let results =
            engine.outline_views(&args.outline, &views[..view_count], limit, scope.as_ref());
        let res = &results[0];
        if as_json {
            println!("{}", format_json(res));
        } else {
            let mut output = if compact {
                format_compact_outline(res)
            } else {
                format_outline(res)
            };
            if let Some(budget) = budget
                && res.get("error").is_none()
                && res.get("skipped").is_none()
                && !outline_fits(&output, budget)
            {
                let fallback = results.get(1).unwrap_or(res);
                if !compact {
                    output = format_compact_outline(fallback);
                }
                output = format_budget_outline(fallback, output, budget, !compact);
            }
            if !output.is_empty() {
                println!("{output}");
            }
        }
        return if res.get("skipped").and_then(|v| v.as_str()) == Some("scan_blocked") {
            2
        } else if res.get("error").is_some() {
            1
        } else {
            0
        };
    }
    if args.doctor {
        let res = engine.doctor();
        if as_json {
            println!("{}", format_json(&res));
        } else {
            println!("{}", format_doctor(&res));
        }
        return if res.get("skipped").is_some() { 2 } else { 0 };
    }
    if args.pr_summary {
        let git_ref = args.diff.as_deref().unwrap_or("");
        let min_conf = match args.min_confidence {
            Confidence::Low => "low",
            Confidence::Medium => "medium",
            Confidence::High => "high",
        };
        let res = engine.pr_summary(git_ref, min_conf, limit);
        if as_json {
            println!("{}", format_json(&res));
        } else {
            println!("{}", format_pr_summary(&res));
        }
        if let Some(error) = res["error"].as_str() {
            if res["scan_coverage"]["reason"] == "git_unavailable" {
                eprintln!("codemap-lint: warning: {error}");
            }
            return 1;
        }
        if args.strict
            && res
                .get("wiring_error_count")
                .and_then(|v| v.as_u64())
                .unwrap_or(0)
                > 0
        {
            return 1;
        }
        return 0;
    }
    let scope = if let Some(git_ref) = &args.diff {
        if args.check {
            let Some(scope) = load_diff_scope(&engine.root, git_ref, as_json) else {
                return 1;
            };
            Some(scope)
        } else {
            let min_conf = match args.min_confidence {
                Confidence::Low => "low",
                Confidence::Medium => "medium",
                Confidence::High => "high",
            };
            let res = engine.diff(git_ref, min_conf, limit);
            if as_json {
                println!("{}", format_json(&res));
            } else {
                println!("{}", format_diff(&res));
            }
            if res.get("skipped").is_some() {
                return 2;
            }
            if let Some(error) = res["error"].as_str() {
                if res["scan_coverage"]["reason"] == "git_unavailable" {
                    eprintln!("codemap-lint: warning: {error}");
                }
                return 1;
            }
            if args.strict
                && res
                    .get("wiring_error_count")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0)
                    > 0
            {
                return 1;
            }
            return 0;
        }
    } else {
        None
    };
    if let Some(filter) = args.sql
        && scope.is_none()
    {
        let filter_opt = if filter.is_empty() {
            None
        } else {
            Some(filter.as_str())
        };
        let res = engine.extract_sql(filter_opt, limit, args.case_sensitive);
        if as_json {
            println!("{}", format_json(&res));
        } else {
            println!("{}", format_sql(&res, limit));
        }
        return if res.get("skipped").is_some() { 2 } else { 0 };
    }
    if !args.trace.is_empty() && scope.is_none() {
        let direction = match args.direction {
            Some(Direction::Upstream) => "upstream",
            Some(Direction::Both) => "both",
            _ => "downstream",
        };
        let res =
            engine.trace_with_direction(&args.trace, &args.to, args.depth as usize, direction);
        if as_json {
            println!("{}", format_json(&res));
        } else {
            println!("{}", format_trace_with_depth(&res, args.depth as usize));
        }
        if res.get("skipped").is_some() {
            return 2;
        }
        if res.get("error").is_some() {
            return 1;
        }
        if !args.to.is_empty() && !res.get("found").and_then(|v| v.as_bool()).unwrap_or(false) {
            return 1;
        }
        return 0;
    }
    if !args.find.is_empty() && scope.is_none() {
        let results = find_results(
            &mut engine,
            &args.find,
            limit,
            args.exact,
            args.case_sensitive,
            &args.kind,
            &args.path,
        );
        if as_json {
            if results.len() > 1 {
                println!("{}", format_json(&json!(results)));
            } else {
                println!("{}", format_json(&results[0]));
            }
        } else {
            let collapse_noise = limit > 0 && !args.kind.iter().any(|k| matches!(k, Kind::Text));
            let has_path_filter = !args.path.is_empty();
            let has_kind_filter = !args.kind.is_empty();
            println!(
                "{}",
                results
                    .iter()
                    .map(|r| {
                        format_find_with_filters(
                            r,
                            limit,
                            collapse_noise,
                            has_path_filter,
                            has_kind_filter,
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            );
        }
        return if results.iter().any(|r| r.get("skipped").is_some()) {
            2
        } else if results.iter().any(|r| r.get("error").is_some()) {
            1
        } else {
            0
        };
    }
    let min_conf = match args.min_confidence {
        Confidence::Low => "low",
        Confidence::Medium => "medium",
        Confidence::High => "high",
    };
    let started = compact.then(Instant::now);
    let (res, files_scanned) =
        engine.check_impl(min_conf, args.hotspots && !compact, scope.as_ref());
    let elapsed_ms = started.map_or(0, |start| {
        let elapsed = start.elapsed();
        (elapsed.as_micros() + 500) / 1000
    });
    let has_errors = ERROR_KEYS.iter().any(|k| {
        res.get(*k).is_some_and(|v| match v {
            serde_json::Value::Array(a) => !a.is_empty(),
            serde_json::Value::Object(o) => !o.is_empty(),
            serde_json::Value::String(s) => !s.is_empty(),
            _ => false,
        })
    });
    let has_info = INFO_KEYS.iter().any(|k| {
        res.get(*k).is_some_and(|v| match v {
            serde_json::Value::Array(a) => !a.is_empty(),
            serde_json::Value::Object(o) => !o.is_empty(),
            _ => false,
        })
    });
    if let Some(out_target) = &args.generate_baseline {
        if res.get("skipped").is_some() {
            return 2;
        }
        let toml_out = build_baseline_toml(&res);
        if out_target.is_empty() {
            print!("{toml_out}");
        } else {
            let dest = PathBuf::from(out_target);
            if let Some(parent) = dest.parent()
                && !parent.as_os_str().is_empty()
                && let Err(e) = std::fs::create_dir_all(parent)
            {
                return input_error(
                    &format!("failed to create directory for {}: {e}", dest.display()),
                    as_json,
                );
            }
            if let Err(e) = std::fs::write(&dest, &toml_out) {
                return input_error(
                    &format!("failed to write baseline {}: {e}", dest.display()),
                    as_json,
                );
            }
            eprintln!("codemap-lint: wrote baseline to {}", dest.display());
        }
        return 0;
    }
    let skipped = res.get("skipped").is_some();
    if is_sarif {
        let mut out_res = res;
        if args.errors_only {
            retain_errors(&mut out_res);
        }
        println!("{}", format_sarif_check(&out_res));
    } else if compact {
        println!(
            "{}",
            format_compact_check(
                &res,
                files_scanned,
                elapsed_ms,
                args.strict,
                args.errors_only
            )
        );
    } else {
        let mut out_res = res;
        if args.errors_only {
            retain_errors(&mut out_res);
        }
        if as_json {
            println!("{}", format_json(&out_res));
        } else {
            println!("{}", format_check(&out_res, limit));
        }
    }
    if skipped {
        return 2;
    }
    if has_errors || (args.strict && has_info) {
        return 1;
    }
    0
}

#[allow(dead_code)]
fn _p(p: &Path) {
    let _ = p;
}
