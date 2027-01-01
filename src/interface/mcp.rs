use std::path::{Component, PathBuf};
use std::sync::Arc;

use clap::ValueEnum;
use rmcp::{
    ServerHandler, ServiceExt,
    handler::server::wrapper::Parameters,
    model::CallToolResult,
    schemars::{self, JsonSchema},
    tool, tool_handler, tool_router,
    transport::stdio,
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use crate::cache::FileCache;
use crate::cli::{
    Confidence, Direction, Kind, OutlineDetail, config_details, find_results, retain_errors,
};
use crate::constants::MAX_TRACE_DEPTH;
use crate::discovery::{canonical_within_root, scan_block_reason};
use crate::engine::CodeMapEngine;
use crate::formatters::prune_empty_in_place;
use crate::models::ProjectConfig;

#[derive(Clone)]
struct Cmr(Arc<Project>);

#[derive(Clone)]
struct LeanCmr(Arc<Project>);

struct Project {
    root: PathBuf,
    config: ProjectConfig,
    parse_cache: Option<PathBuf>,
    limit: usize,
    scan: Arc<Semaphore>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct FindArgs {
    /// Symbol, route or text to search for. Separate multiple queries with commas.
    query: String,
    /// Maximum matches per category. Omit for the project default or use 0 for all.
    limit: Option<usize>,
    #[serde(default)]
    exact: bool,
    #[serde(default)]
    case_sensitive: bool,
    #[serde(default)]
    kinds: Vec<Kind>,
    /// Optional path prefix(es) to scope the search to.
    #[serde(default)]
    paths: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct OutlineArgs {
    /// Project file or directory. Use "." for the project root.
    path: String,
    detail: Option<OutlineDetail>,
    /// Maximum directory results. Omit for the project default or use 0 for all.
    limit: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TraceArgs {
    /// Route, symbol or graph node to start from.
    start: String,
    /// Find a shortest path to this target. Mutually exclusive with direction.
    to: Option<String>,
    /// Defaults to 4.
    depth: Option<usize>,
    /// Defaults to downstream.
    direction: Option<Direction>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DiffArgs {
    /// Git ref to compare against. Omit to include the working tree and untracked files relative to HEAD.
    git_ref: Option<String>,
    min_confidence: Option<Confidence>,
    /// Maximum results per category. Omit for the project default or use 0 for all.
    limit: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CheckArgs {
    min_confidence: Option<Confidence>,
    #[serde(default)]
    hotspots: bool,
    #[serde(default)]
    errors_only: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SqlArgs {
    /// Match SQL text, file paths, statement kinds or languages.
    filter: Option<String>,
    /// Maximum statements. Omit for the project default or use 0 for all.
    limit: Option<usize>,
    #[serde(default)]
    case_sensitive: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CheckDocsArgs {
    /// Project paths or relative glob patterns. Omit to use configured documentation.
    files: Option<Vec<String>>,
}

fn tool_result(mut value: Value) -> CallToolResult {
    prune_empty_in_place(&mut value);
    if value.get("error").is_some() {
        CallToolResult::structured_error(value)
    } else {
        CallToolResult::structured(value)
    }
}

impl Cmr {
    async fn analyze(
        &self,
        run: impl FnOnce(&mut CodeMapEngine) -> Value + Send + 'static,
    ) -> CallToolResult {
        let project = Arc::clone(&self.0);
        let permit = Arc::clone(&project.scan)
            .acquire_owned()
            .await
            .expect("scan semaphore is never closed");
        // Keep the permit until the scan finishes even if the client cancels the request.
        match tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let mut cache = FileCache::new(project.parse_cache.clone());
            cache.restrict_source_root(project.root.clone());
            let mut engine = CodeMapEngine {
                root: project.root.clone(),
                config: project.config.clone(),
                cache,
            };
            tool_result(run(&mut engine))
        })
        .await
        {
            Ok(result) => result,
            Err(error) => tool_result(json!({"error": format!("project scan failed: {error}")})),
        }
    }
}

#[tool_router]
impl Cmr {
    #[tool(
        description = "Find routes, symbol definitions, callers or text in the project.",
        annotations(read_only_hint = true)
    )]
    async fn find(&self, Parameters(args): Parameters<FindArgs>) -> CallToolResult {
        let limit = args.limit.unwrap_or(self.0.limit);
        self.analyze(move |engine| {
            let mut results = find_results(
                engine,
                &args.query,
                limit,
                args.exact,
                args.case_sensitive,
                &args.kinds,
                &args.paths,
            );
            if results.len() == 1 {
                return results.remove(0);
            }
            if results.iter().any(|result| result.get("error").is_some()) {
                return json!({"results": results, "error": "one or more searches failed"});
            }
            json!({"results": results})
        })
        .await
    }

    #[tool(
        description = "Outline a project file or directory, optionally including signatures or documentation.",
        annotations(read_only_hint = true)
    )]
    async fn outline(&self, Parameters(args): Parameters<OutlineArgs>) -> CallToolResult {
        let limit = args.limit.unwrap_or(self.0.limit);
        self.analyze(move |engine| {
            if args.path.is_empty() || canonical_within_root(&engine.root.join(&args.path), &engine.root).is_none() {
                return json!({"error": "outline path must exist inside the project root", "path": args.path});
            }
            let detail = args.detail.unwrap_or_default().to_possible_value().unwrap();
            engine.outline_with_detail(&args.path, detail.get_name(), limit)
        }).await
    }

    #[tool(
        description = "Trace a route or symbol's upstream callers, downstream calls, or shortest path to another node.",
        annotations(read_only_hint = true)
    )]
    async fn trace(&self, Parameters(args): Parameters<TraceArgs>) -> CallToolResult {
        self.analyze(move |engine| {
            if args.start.trim().is_empty() || (args.to.is_some() && args.direction.is_some()) {
                return json!({"error": "trace requires a start and accepts either to or direction"});
            }
            let direction = args.direction.unwrap_or_default().to_possible_value().unwrap();
            let depth = args.depth.unwrap_or(4);
            if depth > MAX_TRACE_DEPTH {
                return json!({"error": format!("depth must be at most {MAX_TRACE_DEPTH}")});
            }
            engine.trace_with_direction(&args.start, args.to.as_deref().unwrap_or(""), depth, direction.get_name())
        }).await
    }

    #[tool(
        description = "Map Git changes to impacted routes, callers, SQL and wiring errors.",
        annotations(read_only_hint = true)
    )]
    async fn diff(&self, Parameters(args): Parameters<DiffArgs>) -> CallToolResult {
        let limit = args.limit.unwrap_or(self.0.limit);
        self.analyze(move |engine| {
            let confidence = args
                .min_confidence
                .unwrap_or_default()
                .to_possible_value()
                .unwrap();
            engine.diff(
                args.git_ref.as_deref().unwrap_or(""),
                confidence.get_name(),
                limit,
            )
        })
        .await
    }

    #[tool(
        description = "Check cross-layer wiring for routes, callers, DOM IDs, configuration and environment variables.",
        annotations(read_only_hint = true)
    )]
    async fn check(&self, Parameters(args): Parameters<CheckArgs>) -> CallToolResult {
        self.analyze(move |engine| {
            let confidence = args
                .min_confidence
                .unwrap_or_default()
                .to_possible_value()
                .unwrap();
            let mut result = engine.check(confidence.get_name(), args.hotspots);
            if args.errors_only {
                retain_errors(&mut result);
            }
            result
        })
        .await
    }

    #[tool(
        description = "Inventory SQL statements in project SQL files and supported source files.",
        annotations(read_only_hint = true)
    )]
    async fn sql(&self, Parameters(args): Parameters<SqlArgs>) -> CallToolResult {
        let limit = args.limit.unwrap_or(self.0.limit);
        self.analyze(move |engine| {
            engine.extract_sql(args.filter.as_deref(), limit, args.case_sensitive)
        })
        .await
    }

    #[tool(
        description = "Check that references in project documentation match the current code.",
        annotations(read_only_hint = true)
    )]
    async fn check_docs(&self, Parameters(args): Parameters<CheckDocsArgs>) -> CallToolResult {
        self.analyze(move |engine| {
            if let Some(files) = &args.files {
                for file in files {
                    let path = engine.root.join(file);
                    let inside = path.strip_prefix(&engine.root).is_ok_and(|relative| {
                        !relative.components().any(|part| part == Component::ParentDir)
                    });
                    if !inside || path.canonicalize().is_ok_and(|resolved| !resolved.starts_with(&engine.root)) {
                        return json!({"error": "documentation paths must stay inside the project root", "path": file});
                    }
                }
            }
            engine.check_docs(args.files.as_deref().filter(|files| !files.is_empty()))
        }).await
    }

    #[tool(
        description = "Report detected frameworks, file counts, scan coverage and parse-cache status.",
        annotations(read_only_hint = true)
    )]
    async fn doctor(&self) -> CallToolResult {
        self.analyze(CodeMapEngine::doctor).await
    }

    #[tool(
        description = "Show the project root, configuration source, default output limit and HTTP wrapper rules.",
        annotations(read_only_hint = true)
    )]
    fn explain_config(&self) -> CallToolResult {
        tool_result(config_details(&self.0.root, &self.0.config, self.0.limit))
    }
}

#[tool_handler(
    name = "cmr",
    instructions = "Analyze the project selected when starting codemap-lint mcp. Paths are relative to that project. Use doctor for scan coverage and explain_config for the active root and configuration."
)]
impl ServerHandler for Cmr {}

#[tool_router]
impl LeanCmr {
    #[tool(
        description = "Check cross-layer wiring for routes, callers, DOM IDs, configuration and environment variables.",
        annotations(read_only_hint = true)
    )]
    async fn check(&self, params: Parameters<CheckArgs>) -> CallToolResult {
        Cmr(Arc::clone(&self.0)).check(params).await
    }

    #[tool(
        description = "Map Git changes to impacted routes, callers, SQL and wiring errors.",
        annotations(read_only_hint = true)
    )]
    async fn diff(&self, params: Parameters<DiffArgs>) -> CallToolResult {
        Cmr(Arc::clone(&self.0)).diff(params).await
    }

    #[tool(
        description = "Check that references in project documentation match the current code.",
        annotations(read_only_hint = true)
    )]
    async fn check_docs(&self, params: Parameters<CheckDocsArgs>) -> CallToolResult {
        Cmr(Arc::clone(&self.0)).check_docs(params).await
    }

    #[tool(
        description = "Find routes, symbol definitions, callers or text in the project.",
        annotations(read_only_hint = true)
    )]
    async fn find(&self, params: Parameters<FindArgs>) -> CallToolResult {
        Cmr(Arc::clone(&self.0)).find(params).await
    }

    #[tool(
        description = "Trace a route or symbol's upstream callers, downstream calls, or shortest path to another node.",
        annotations(read_only_hint = true)
    )]
    async fn trace(&self, params: Parameters<TraceArgs>) -> CallToolResult {
        Cmr(Arc::clone(&self.0)).trace(params).await
    }
}

#[tool_handler(
    name = "cmr",
    instructions = "Analyze the project selected when starting codemap-lint mcp --lean. Paths are relative to that project."
)]
impl ServerHandler for LeanCmr {}

pub(crate) fn run(
    root: PathBuf,
    config: ProjectConfig,
    parse_cache: Option<PathBuf>,
    limit: usize,
    lean: bool,
) -> anyhow::Result<()> {
    let root = root.canonicalize()?;
    if let Some(block) = scan_block_reason(&root) {
        anyhow::bail!("{}", block.message(&root));
    }
    let project = Arc::new(Project {
        root,
        config,
        parse_cache,
        limit,
        scan: Arc::new(Semaphore::new(1)),
    });
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            if lean {
                LeanCmr(project).serve(stdio()).await?.waiting().await?;
            } else {
                Cmr(project).serve(stdio()).await?.waiting().await?;
            }
            Ok(())
        })
}
