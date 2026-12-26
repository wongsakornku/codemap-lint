//! MCP (Model Context Protocol) tool & resource adapter for Python and TS/JS.

use rustpython_parser::ast::{Expr, Stmt};
use std::collections::HashMap;
use std::path::Path;

use crate::cache::FileCache;
use crate::discovery::rel_path;
use crate::frameworks::common::{normalize_api_path, route_service_for};
use crate::models::{DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef};
use crate::parsers::js_source::JsSource;
use crate::parsers::py_ast::{call_name, const_str, ident, visit_nested_func_defs};

fn has_py_mcp_marker(txt: &str) -> bool {
    txt.contains("FastMCP") || txt.contains("from mcp") || txt.contains("import mcp")
}

fn has_js_mcp_marker(txt: &str) -> bool {
    txt.contains("@modelcontextprotocol/sdk")
        || txt.contains("@modelcontextprotocol/server")
        || txt.contains("McpServer")
        || txt.contains("FastMCP")
        || txt.contains("fastmcp")
}

fn is_enum_base(expr: &Expr) -> bool {
    let name = match expr {
        Expr::Name(n) => ident(&n.id),
        Expr::Attribute(a) => ident(&a.attr),
        _ => return false,
    };
    name.ends_with("Enum")
}

fn collect_py_enum_values(suite: &[Stmt]) -> HashMap<(String, String), String> {
    let mut out = HashMap::new();
    for stmt in suite {
        if let Stmt::ClassDef(cls) = stmt
            && cls.bases.iter().any(is_enum_base)
        {
            let cls_name = ident(&cls.name);
            for body_stmt in &cls.body {
                match body_stmt {
                    Stmt::Assign(a) => {
                        if let Some(val) = const_str(&a.value) {
                            for target in &a.targets {
                                if let Expr::Name(n) = target {
                                    out.insert(
                                        (cls_name.to_string(), ident(&n.id).to_string()),
                                        val.to_string(),
                                    );
                                }
                            }
                        }
                    }
                    Stmt::AnnAssign(a) => {
                        if let Expr::Name(n) = a.target.as_ref()
                            && let Some(val_expr) = &a.value
                            && let Some(val) = const_str(val_expr)
                        {
                            out.insert(
                                (cls_name.to_string(), ident(&n.id).to_string()),
                                val.to_string(),
                            );
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    out
}

fn resolve_py_name_expr<'a>(
    expr: &'a Expr,
    enums: &'a HashMap<(String, String), String>,
) -> Option<&'a str> {
    if let Some(s) = const_str(expr) {
        return Some(s);
    }
    let attr = match expr {
        Expr::Attribute(a) => a,
        _ => return None,
    };
    let target = if ident(&attr.attr) == "value" {
        match attr.value.as_ref() {
            Expr::Attribute(inner) => inner,
            _ => return None,
        }
    } else {
        attr
    };
    if let Expr::Name(cls) = target.value.as_ref() {
        return enums
            .get(&(ident(&cls.id).to_string(), ident(&target.attr).to_string()))
            .map(|s| s.as_str());
    }
    None
}

fn py_kw_resolved<'a>(
    call: &'a rustpython_parser::ast::ExprCall,
    name: &str,
    enums: &'a HashMap<(String, String), String>,
) -> Option<&'a str> {
    call.keywords
        .iter()
        .find(|kw| kw.arg.as_ref().is_some_and(|a| ident(a) == name))
        .and_then(|kw| resolve_py_name_expr(&kw.value, enums))
}

fn js_obj_str_prop(js: &JsSource, open_brace: usize, prop: &str) -> Option<(String, usize)> {
    if js.text(open_brace) != "{" {
        return None;
    }
    for (start, end) in js.parts(open_brace) {
        let raw_key = js.text(start);
        let key = raw_key.trim_matches(['"', '\'']);
        if key != prop || js.text(start + 1) != ":" {
            continue;
        }
        let val_start = start + 2;
        if val_start >= end {
            continue;
        }
        let lit = js.literal((val_start, end), false)?;
        let val = lit.literal(false)?;
        if !val.is_empty() {
            let line = js.tokens.get(start).map(|t| t.line).unwrap_or(0);
            return Some((val, line));
        }
    }
    None
}

fn extract_js_mcp_routes(js: &JsSource, rel: &str, svc: &str, out: &mut Vec<RouteDef>) {
    for (i, token) in js.tokens.iter().enumerate() {
        if js.text(i + 1) != "(" || i == 0 || js.text(i - 1) != "." {
            continue;
        }
        let (method, prefix, obj_keys): (&str, &str, &[&str]) = match token.text.as_str() {
            "tool" | "registerTool" => ("TOOL", "/mcp/tools", &[]),
            "resource" | "registerResource" => ("RESOURCE", "/mcp/resources", &[]),
            "addTool" => ("TOOL", "/mcp/tools", &["name"]),
            "addResource" => ("RESOURCE", "/mcp/resources", &["uri", "name"]),
            _ => continue,
        };
        let args = js.parts(i + 1);
        let Some(&(arg_start, arg_end)) = args.first() else {
            continue;
        };
        let (name, line) = if !obj_keys.is_empty() {
            if js.text(arg_start) != "{" {
                continue;
            }
            let Some((val, prop_line)) = obj_keys
                .iter()
                .find_map(|k| js_obj_str_prop(js, arg_start, k))
            else {
                continue;
            };
            (val, if prop_line > 0 { prop_line } else { token.line })
        } else {
            let Some(first_lit) = js.literal((arg_start, arg_end), false) else {
                continue;
            };
            let Some(val) = first_lit.literal(false) else {
                continue;
            };
            (val, token.line)
        };
        if name.is_empty() {
            continue;
        }
        let path = format!("{prefix}/{name}");
        let mut route = RouteDef::new(method, path.clone(), normalize_api_path(&path), rel, line);
        route.service = svc.to_string();
        route.handler = name;
        route.handler_line = line;
        out.push(route);
    }
}

pub struct McpAdapter;

impl McpAdapter {
    pub fn name(&self) -> &'static str {
        "mcp"
    }

    pub fn detect(&self, files: &DiscoveredFiles, cache: &mut FileCache) -> bool {
        if files.py_files.iter().any(|fp| has_py_mcp_marker(cache.text_ref(fp))) {
            return true;
        }
        for fp in files.ts_files.iter().chain(files.js_non_vendor_files.iter()) {
            if !has_js_mcp_marker(cache.text_ref(fp)) {
                continue;
            }
            if let Some(oxc) = cache.shared_oxc(fp) {
                const JS_MCP_PKGS: &[&str] = &[
                    "@modelcontextprotocol/sdk",
                    "@modelcontextprotocol/server",
                    "fastmcp",
                ];
                if oxc.has_mcp_ident
                    || oxc.imports.iter().any(|m| {
                        JS_MCP_PKGS.iter().any(|pkg| {
                            m == pkg || m.strip_prefix(pkg).is_some_and(|rest| rest.starts_with('/'))
                        })
                    })
                {
                    return true;
                }
            } else {
                return true;
            }
        }
        false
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
                let enums = collect_py_enum_values(&module.suite);
                visit_nested_func_defs(&module.suite, &mut |stmt, _| {
                    let (fn_name, fn_line, decorators) = match stmt {
                        Stmt::FunctionDef(f) => (ident(&f.name).to_string(), module.line_of(f.range), f.decorator_list.as_slice()),
                        Stmt::AsyncFunctionDef(f) => (ident(&f.name).to_string(), module.line_of(f.range), f.decorator_list.as_slice()),
                        _ => return,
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
                                        let tool_name = py_kw_resolved(call, "name", &enums)
                                            .or_else(|| call.args.first().and_then(|a| resolve_py_name_expr(a, &enums)))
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
                                            .and_then(|a| resolve_py_name_expr(a, &enums))
                                            .or_else(|| py_kw_resolved(call, "uri", &enums))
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
                });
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
                        || txt.contains(".addTool(")
                        || txt.contains(".resource(")
                        || txt.contains(".registerResource(")
                        || txt.contains(".addResource("))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_ignores_commented_out_mcp_import_in_ts() {
        let dir = std::env::temp_dir().join(format!("codemap-lint-mcp-oxc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fp = dir.join("server.ts");
        std::fs::write(&fp, "// import { McpServer } from \"@modelcontextprotocol/sdk\";\nexport const x = 1;\n").unwrap();
        let mut files = DiscoveredFiles::default();
        files.ts_files.push(fp.to_string_lossy().into_owned());
        let mut cache = FileCache::new(None);
        assert!(!McpAdapter.detect(&files, &mut cache));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn detect_accepts_mcp_sdk_subpath_import() {
        let dir = std::env::temp_dir().join(format!("codemap-lint-mcp-sub-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fp = dir.join("server.ts");
        std::fs::write(&fp, "import { Server } from \"@modelcontextprotocol/sdk/server/index.js\";\nexport const s = new Server();\n").unwrap();
        let mut files = DiscoveredFiles::default();
        files.ts_files.push(fp.to_string_lossy().into_owned());
        let mut cache = FileCache::new(None);
        assert!(McpAdapter.detect(&files, &mut cache));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
