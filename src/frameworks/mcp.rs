//! MCP (Model Context Protocol) tool & resource adapter for Python and TS/JS.

use rustpython_parser::ast::{Expr, Stmt};
use std::path::Path;

use crate::cache::FileCache;
use crate::discovery::rel_path;
use crate::frameworks::common::{normalize_api_path, route_service_for};
use crate::models::{DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef};
use crate::parsers::js_source::JsSource;
use crate::parsers::py_ast::{call_name, const_str, ident, iter_func_defs, kw_str};

fn has_py_mcp_marker(txt: &str) -> bool {
    txt.contains("FastMCP") || txt.contains("from mcp") || txt.contains("import mcp")
}

fn has_js_mcp_marker(txt: &str) -> bool {
    txt.contains("@modelcontextprotocol/sdk") || txt.contains("McpServer")
}

fn extract_js_mcp_routes(js: &JsSource, rel: &str, svc: &str, out: &mut Vec<RouteDef>) {
    for (i, token) in js.tokens.iter().enumerate() {
        if js.text(i + 1) != "(" {
            continue;
        }
        let (method, prefix) = match token.text.as_str() {
            "tool" | "registerTool" if i > 0 && js.text(i - 1) == "." => ("TOOL", "/mcp/tools"),
            "resource" | "registerResource" if i > 0 && js.text(i - 1) == "." => ("RESOURCE", "/mcp/resources"),
            _ => continue,
        };
        let args = js.parts(i + 1);
        let Some(first_lit) = args.first().and_then(|span| js.literal(*span, false)) else {
            continue;
        };
        let Some(name) = first_lit.literal(false) else { continue };
        if name.is_empty() {
            continue;
        }
        let path = format!("{prefix}/{name}");
        let mut route = RouteDef::new(method, path.clone(), normalize_api_path(&path), rel, token.line);
        route.service = svc.to_string();
        route.handler = name;
        route.handler_line = token.line;
        out.push(route);
    }
}

pub struct McpAdapter;

impl McpAdapter {
    pub fn name(&self) -> &'static str {
        "mcp"
    }

    pub fn detect(&self, files: &DiscoveredFiles, cache: &mut FileCache) -> bool {
        files.py_files.iter().any(|fp| has_py_mcp_marker(cache.text_ref(fp)))
            || files
                .ts_files
                .iter()
                .chain(files.js_non_vendor_files.iter())
                .any(|fp| has_js_mcp_marker(cache.text_ref(fp)))
    }

    pub fn extract_facts(
        &self,
        files: &DiscoveredFiles,
        root: &Path,
        cache: &mut FileCache,
        config: &ProjectConfig,
    ) -> LayerFacts {
        let mut facts = LayerFacts::default();
        if !self.detect(files, cache) {
            return facts;
        }

        // Python MCP tools & resources (@mcp.tool() / @mcp.resource("..."))
        let py_targets: Vec<String> = files
            .py_files
            .iter()
            .filter(|fp| {
                let txt = cache.text_ref(fp);
                has_py_mcp_marker(txt) && (txt.contains(".tool") || txt.contains(".resource"))
            })
            .cloned()
            .collect();
        if !py_targets.is_empty() {
            cache.prepare_py_ast(&py_targets);
            for fp in &py_targets {
                let rel = rel_path(fp, root);
                let svc = route_service_for(&rel, config);
                let Some(module) = cache.parse_ast(fp) else { continue };
                for stmt in iter_func_defs(&module.suite) {
                    let (fn_name, fn_line, decorators) = match stmt {
                        Stmt::FunctionDef(f) => (ident(&f.name).to_string(), module.line_of(f.range), f.decorator_list.as_slice()),
                        Stmt::AsyncFunctionDef(f) => (ident(&f.name).to_string(), module.line_of(f.range), f.decorator_list.as_slice()),
                        _ => continue,
                    };
                    for dec in decorators {
                        match dec {
                            Expr::Attribute(attr_expr) => {
                                let attr = ident(&attr_expr.attr);
                                match attr {
                                    "tool" => {
                                        let path = format!("/mcp/tools/{fn_name}");
                                        let mut route = RouteDef::new(
                                            "TOOL",
                                            path.clone(),
                                            normalize_api_path(&path),
                                            rel.clone(),
                                            module.line_of(attr_expr.range),
                                        );
                                        route.service = svc.clone();
                                        route.handler = fn_name.clone();
                                        route.handler_line = fn_line;
                                        facts.routes.push(route);
                                    }
                                    "resource" => {
                                        let path = format!("/mcp/resources/{fn_name}");
                                        let mut route = RouteDef::new(
                                            "RESOURCE",
                                            path.clone(),
                                            normalize_api_path(&path),
                                            rel.clone(),
                                            module.line_of(attr_expr.range),
                                        );
                                        route.service = svc.clone();
                                        route.handler = fn_name.clone();
                                        route.handler_line = fn_line;
                                        facts.routes.push(route);
                                    }
                                    _ => {}
                                }
                            }
                            Expr::Call(call) => {
                                if !matches!(call.func.as_ref(), Expr::Attribute(_)) {
                                    continue;
                                }
                                let attr = call_name(&call.func);
                                match attr {
                                    "tool" => {
                                        let tool_name = kw_str(call, "name")
                                            .or_else(|| call.args.first().and_then(const_str))
                                            .unwrap_or(&fn_name);
                                        let path = format!("/mcp/tools/{tool_name}");
                                        let mut route = RouteDef::new(
                                            "TOOL",
                                            path.clone(),
                                            normalize_api_path(&path),
                                            rel.clone(),
                                            module.line_of(call.range),
                                        );
                                        route.service = svc.clone();
                                        route.handler = fn_name.clone();
                                        route.handler_line = fn_line;
                                        facts.routes.push(route);
                                    }
                                    "resource" => {
                                        let res_name = call
                                            .args
                                            .first()
                                            .and_then(const_str)
                                            .or_else(|| kw_str(call, "uri"))
                                            .unwrap_or(&fn_name);
                                        let path = format!("/mcp/resources/{res_name}");
                                        let mut route = RouteDef::new(
                                            "RESOURCE",
                                            path.clone(),
                                            normalize_api_path(&path),
                                            rel.clone(),
                                            module.line_of(call.range),
                                        );
                                        route.service = svc.clone();
                                        route.handler = fn_name.clone();
                                        route.handler_line = fn_line;
                                        facts.routes.push(route);
                                    }
                                    _ => {}
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        }

        // TS/JS MCP tools & resources (server.tool("name", ...) / server.registerTool("name", ...))
        let js_targets: Vec<String> = files
            .ts_files
            .iter()
            .chain(files.js_non_vendor_files.iter())
            .filter(|fp| {
                let txt = cache.text_ref(fp);
                has_js_mcp_marker(txt)
                    && (txt.contains(".tool(")
                        || txt.contains(".registerTool(")
                        || txt.contains(".resource(")
                        || txt.contains(".registerResource("))
            })
            .cloned()
            .collect();
        if !js_targets.is_empty() {
            cache.prepare_js(&js_targets);
            for fp in &js_targets {
                let rel = rel_path(fp, root);
                let svc = route_service_for(&rel, config);
                let js = cache.shared_js(fp);
                extract_js_mcp_routes(&js, &rel, &svc, &mut facts.routes);
            }
        }

        facts
    }
}
