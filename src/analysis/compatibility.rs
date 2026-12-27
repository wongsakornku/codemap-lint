use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::Path;
use std::sync::OnceLock;

use crate::cache::FileCache;
use crate::discovery::rel_path;
use crate::frameworks::common::{file_name, posix_dirname};
use crate::models::{Diagnostic, DiagnosticSeverity, DiscoveredFiles, LayerFacts};

const MAX_TESTED_PYTHON: (u32, u32) = (3, 13);
const MAX_TESTED_GO: (u32, u32) = (1, 27);

fn py_route_dec_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?m)^[ \t]*@[\w.]+\.(?:route|get|post|put|patch|delete)\s*\(\s*["']/"#).unwrap()
    })
}

fn go_route_call_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"(?m)^[ \t]*[\w.]+\.(?:Get|Post|Put|Patch|Delete|Head|Options|All|GET|POST|PUT|PATCH|DELETE|Any|Handle|HandleFunc)\s*\(\s*["`]/"#,
        )
        .unwrap()
    })
}

fn js_route_call_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"(?m)^[ \t]*(?:app|router|server|fastify|api|r)\s*\.\s*(?:get|post|put|patch|delete|all)\s*\(\s*['"`]/"#,
        )
        .unwrap()
    })
}

fn js_fw_import_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?:from|require\s*\()\s*['"](?:express|fastify|hono|koa|@koa/router)(?:/[^'"]*)?['"]"#)
            .unwrap()
    })
}

fn version_pair_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(\d+)(?:\.(\d+))?").unwrap())
}

fn mask_block_comments(text: &str, allow_backtick_escape: bool) -> std::borrow::Cow<'_, str> {
    if !text.contains("/*") {
        return std::borrow::Cow::Borrowed(text);
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    let mut in_block = false;
    let mut in_line = false;
    let mut quote: u8 = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_block {
            if i + 1 < bytes.len() && b == b'*' && bytes[i + 1] == b'/' {
                in_block = false;
                out.extend_from_slice(b"  ");
                i += 2;
            } else {
                out.push(if b == b'\n' { b'\n' } else { b' ' });
                i += 1;
            }
        } else if in_line {
            out.push(b);
            if b == b'\n' {
                in_line = false;
            }
            i += 1;
        } else if quote != 0 {
            out.push(b);
            if b == b'\\' && (quote != b'`' || allow_backtick_escape) && i + 1 < bytes.len() {
                out.push(bytes[i + 1]);
                i += 2;
            } else {
                if b == quote || (b == b'\n' && quote != b'`') {
                    quote = 0;
                }
                i += 1;
            }
        } else if matches!(b, b'"' | b'\'' | b'`') {
            quote = b;
            out.push(b);
            i += 1;
        } else if i + 1 < bytes.len() && b == b'/' && bytes[i + 1] == b'/' {
            in_line = true;
            out.extend_from_slice(b"//");
            i += 2;
        } else if i + 1 < bytes.len() && b == b'/' && bytes[i + 1] == b'*' {
            in_block = true;
            out.extend_from_slice(b"  ");
            i += 2;
        } else {
            out.push(b);
            i += 1;
        }
    }
    std::borrow::Cow::Owned(String::from_utf8_lossy(&out).into_owned())
}

fn first_match_line(text: &str, start_byte: usize) -> usize {
    text[..start_byte].bytes().filter(|&b| b == b'\n').count() + 1
}

fn is_test_like_js(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    lower.contains("/__tests__/")
        || lower.starts_with("__tests__/")
        || lower.ends_with(".test.js")
        || lower.ends_with(".spec.js")
        || lower.ends_with(".test.ts")
        || lower.ends_with(".spec.ts")
        || lower.ends_with(".test.mjs")
        || lower.ends_with(".spec.mjs")
        || lower.ends_with(".test.mts")
        || lower.ends_with(".spec.mts")
}

fn has_go_framework_import(text: &str) -> bool {
    text.contains("github.com/gin-gonic/gin")
        || text.contains("github.com/labstack/echo")
        || text.contains("github.com/go-chi/chi")
        || text.contains("github.com/gofiber/fiber")
        || text.contains("github.com/gorilla/mux")
}

pub fn silent_miss_route_diagnostics(
    discovered: &DiscoveredFiles,
    root: &Path,
    cache: &mut FileCache,
    facts: &LayerFacts,
    py_frameworks_detected: bool,
) -> Vec<Diagnostic> {
    let route_files: HashSet<&str> = facts.routes.iter().map(|r| r.file.as_str()).collect();
    let py_syntax_failed: HashSet<&str> = facts
        .diagnostics
        .iter()
        .filter(|d| d.code == "PY001")
        .map(|d| d.file.as_str())
        .collect();
    let mut out = Vec::new();

    if py_frameworks_detected {
        for fp in &discovered.py_files {
            let rel = rel_path(fp, root);
            if route_files.contains(rel.as_str()) || py_syntax_failed.contains(rel.as_str()) {
                continue;
            }
            let text = cache.text_ref(fp);
            if !text.contains('@')
                || ![".route", ".get", ".post", ".put", ".patch", ".delete"]
                    .iter()
                    .any(|kw| text.contains(kw))
            {
                continue;
            }
            if let Some(m) = py_route_dec_re().find(text) {
                let mut d = Diagnostic::new(
                    "ROUTE001",
                    DiagnosticSeverity::Warning,
                    "route-like decorator found but 0 routes extracted; pattern may be unsupported — verify this file or check for a newer codemap-lint",
                );
                d.file = rel;
                d.line = first_match_line(text, m.start());
                d.producer = "compatibility".into();
                out.push(d);
            }
        }
    }

    for fp in &discovered.go_files {
        let rel = rel_path(fp, root);
        if rel.ends_with("_test.go") || route_files.contains(rel.as_str()) {
            continue;
        }
        let text = cache.text_ref(fp);
        if !has_go_framework_import(text) {
            continue;
        }
        let scan = mask_block_comments(text, false);
        if let Some(m) = go_route_call_re().find(&scan) {
            let mut d = Diagnostic::new(
                "ROUTE001",
                DiagnosticSeverity::Warning,
                "Go router call found but 0 routes extracted; routing pattern may be unsupported — verify this file or check for a newer codemap-lint",
            );
            d.file = rel;
            d.line = first_match_line(&scan, m.start());
            d.producer = "compatibility".into();
            out.push(d);
        }
    }

    for fp in discovered
        .js_non_vendor_files
        .iter()
        .chain(discovered.ts_files.iter())
    {
        let rel = rel_path(fp, root);
        if is_test_like_js(&rel) || route_files.contains(rel.as_str()) {
            continue;
        }
        let text = cache.text_ref(fp);
        if !js_fw_import_re().is_match(text) {
            continue;
        }
        let scan = mask_block_comments(text, true);
        if let Some(m) = js_route_call_re().find(&scan) {
            let mut d = Diagnostic::new(
                "ROUTE001",
                DiagnosticSeverity::Warning,
                "JS/TS route call found but 0 routes extracted; routing pattern may be unsupported — verify this file or check for a newer codemap-lint",
            );
            d.file = rel;
            d.line = first_match_line(&scan, m.start());
            d.producer = "compatibility".into();
            out.push(d);
        }
    }

    out
}

fn parse_lower_bound_version(spec: &str) -> Option<(u32, u32)> {
    let trimmed = spec.trim();
    if trimmed.is_empty()
        || trimmed == "*"
        || trimmed.eq_ignore_ascii_case("latest")
        || trimmed.starts_with("workspace:")
        || trimmed.starts_with("file:")
        || trimmed.starts_with("link:")
        || trimmed.starts_with("npm:")
        || trimmed.starts_with("git+")
        || trimmed.starts_with("git://")
        || trimmed.starts_with("github:")
        || trimmed.starts_with("gitlab:")
        || trimmed.starts_with("bitbucket:")
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with('@')
    {
        return None;
    }
    // For OR ranges (e.g. "^17.0.0 || ^15.0.0"), take the lowest alternative bound.
    // If any branch is unconstrained (e.g. "*" or "latest"), return None.
    if trimmed.contains("||") {
        let mut lowest: Option<(u32, u32)> = None;
        for branch in trimmed.split("||") {
            let v = parse_lower_bound_version(branch)?;
            lowest = Some(lowest.map_or(v, |cur| cur.min(v)));
        }
        return lowest;
    }
    // Maven/Gradle version range (e.g. "[4.0.0, 5.0.0)" -> 4.0, "(4.0.0, 5.0.0]" -> 4.0).
    // Exclusive lower bound "(4.0.0" still allows patch releases like 4.0.1, so keep (major, minor).
    if (trimmed.starts_with('[') || trimmed.starts_with('('))
        && (trimmed.ends_with(']') || trimmed.ends_with(')'))
        && trimmed.contains(',')
    {
        let lower = trimmed[1..].split(',').next()?.trim();
        if lower.is_empty() || lower.contains("${") {
            return None;
        }
        let rest = lower.trim_start_matches('v');
        if !rest.starts_with(|c: char| c.is_ascii_digit()) {
            return None;
        }
        let caps = version_pair_re().captures(rest)?;
        let major: u32 = caps.get(1)?.as_str().parse().ok()?;
        let minor: u32 = caps.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
        return Some((major, minor));
    }
    // npm hyphen range (e.g. "14.0.0 - 17.0.0" -> 14.0).
    if let Some((left, _)) = trimmed.split_once(" - ") {
        return parse_lower_bound_version(left);
    }
    // Evaluate comma/space-separated constraints (e.g. ">=3.11,<3.15" -> 3.11).
    let mut best: Option<(u32, u32)> = None;
    for part in trimmed.split([',', ';']) {
        let mut tokens = part.split_whitespace().map(|tok| tok.trim_matches(['(', ')'])).peekable();
        while let Some(token) = tokens.next() {
            let operator_len = token.bytes().take_while(|b| matches!(b, b'>' | b'<' | b'=' | b'!' | b'~' | b'^')).count();
            let (operator, version) = token.split_at(operator_len);
            let version = if !operator.is_empty() && version.is_empty()
                && tokens.peek().is_some_and(|next| next.starts_with(|c: char| c.is_ascii_digit() || c == 'v'))
            {
                tokens.next().unwrap_or_default()
            } else {
                version
            };
            if operator.starts_with('<') || operator == "!=" {
                continue;
            }
            let rest = version.trim_start_matches('v');
            if rest.contains("${") || !rest.starts_with(|c: char| c.is_ascii_digit()) {
                continue;
            }
            if let Some(caps) = version_pair_re().captures(rest) {
                let major: u32 = caps.get(1)?.as_str().parse().ok()?;
                let minor: u32 = caps
                    .get(2)
                    .and_then(|m| m.as_str().parse().ok())
                    .unwrap_or(0);
                let pair = if operator == ">" {
                    (major, minor.saturating_add(1))
                } else {
                    (major, minor)
                };
                if best.is_none_or(|b| pair > b) {
                    best = Some(pair);
                }
            }
        }
    }
    best
}

fn push_hint(
    hints: &mut Vec<Value>,
    diags: &mut Vec<Diagnostic>,
    manifest: &str,
    ecosystem: &str,
    package: &str,
    declared: &str,
    tested_max: &str,
) {
    let message = format!(
        "{package} ({declared}) is newer than tested max {tested_max}; syntax or APIs may not be fully supported — consider updating codemap-lint"
    );
    hints.push(json!({
        "ecosystem": ecosystem,
        "package": package,
        "declared": declared,
        "tested_max": tested_max,
        "manifest": manifest,
        "severity": "warning",
        "message": message,
    }));
    let mut d = Diagnostic::new("VER001", DiagnosticSeverity::Warning, message);
    d.file = manifest.to_string();
    d.producer = "compatibility".into();
    diags.push(d);
}

fn parse_pep508_dep(dep: &str) -> Option<(String, String)> {
    let main = dep.split(';').next()?.trim();
    let idx = main
        .find(['>', '<', '=', '~', '!', '[', ' '])
        .unwrap_or(main.len());
    let name = main[..idx].trim().to_ascii_lowercase().replace('_', "-");
    let rest = main[idx..].trim();
    let spec = if rest.starts_with('[') {
        rest.find(']').map(|end| rest[end + 1..].trim()).unwrap_or("")
    } else {
        rest
    };
    if name.is_empty() || spec.is_empty() {
        return None;
    }
    Some((name, spec.to_string()))
}

fn check_pyproject(
    rel: &str,
    text: &str,
    hints: &mut Vec<Value>,
    diags: &mut Vec<Diagnostic>,
) {
    let Ok(val) = toml::from_str::<toml::Value>(text) else {
        return;
    };
    let mut reported_python = false;
    if let Some(req_py) = val
        .get("project")
        .and_then(|p| p.get("requires-python"))
        .and_then(|v| v.as_str())
        && let Some(ver) = parse_lower_bound_version(req_py)
        && ver > MAX_TESTED_PYTHON
    {
        reported_python = true;
        push_hint(
            hints,
            diags,
            rel,
            "python",
            "python",
            req_py,
            &format!("{}.{}", MAX_TESTED_PYTHON.0, MAX_TESTED_PYTHON.1),
        );
    }

    let mut reported_deps = HashSet::new();
    let mut check_py_dep = |name: &str, spec: &str, hints: &mut Vec<Value>, diags: &mut Vec<Diagnostic>| {
        let Some((major, _)) = parse_lower_bound_version(spec) else {
            return;
        };
        let (max_major, tested_label) = match name {
            "fastapi" => (0, "0.x"),
            "flask" => (3, "3.x"),
            "django" => (5, "5.x"),
            "mcp" => (1, "1.x"),
            "fastmcp" => (2, "2.x"),
            _ => return,
        };
        if major > max_major && reported_deps.insert(name.to_string()) {
            push_hint(hints, diags, rel, "python", name, spec, tested_label);
        }
    };

    if let Some(deps) = val
        .get("project")
        .and_then(|p| p.get("dependencies"))
        .and_then(|v| v.as_array())
    {
        for dep in deps.iter().filter_map(|d| d.as_str()) {
            if let Some((name, spec)) = parse_pep508_dep(dep) {
                check_py_dep(&name, &spec, hints, diags);
            }
        }
    }
    if let Some(groups) = val
        .get("project")
        .and_then(|p| p.get("optional-dependencies"))
        .and_then(|v| v.as_table())
    {
        for list in groups.values().filter_map(|v| v.as_array()) {
            for dep in list.iter().filter_map(|d| d.as_str()) {
                if let Some((name, spec)) = parse_pep508_dep(dep) {
                    check_py_dep(&name, &spec, hints, diags);
                }
            }
        }
    }
    if let Some(groups) = val.get("dependency-groups").and_then(|v| v.as_table()) {
        for list in groups.values().filter_map(|v| v.as_array()) {
            for dep in list.iter().filter_map(|d| d.as_str()) {
                if let Some((name, spec)) = parse_pep508_dep(dep) {
                    check_py_dep(&name, &spec, hints, diags);
                }
            }
        }
    }
    if let Some(poetry_deps) = val
        .get("tool")
        .and_then(|t| t.get("poetry"))
        .and_then(|p| p.get("dependencies"))
        .and_then(|v| v.as_table())
    {
        for (name, spec_val) in poetry_deps {
            let spec = spec_val
                .as_str()
                .or_else(|| spec_val.get("version").and_then(|v| v.as_str()));
            let Some(spec) = spec else { continue };
            let norm = name.to_ascii_lowercase().replace('_', "-");
            if norm == "python" {
                if !reported_python
                    && let Some(ver) = parse_lower_bound_version(spec)
                    && ver > MAX_TESTED_PYTHON
                {
                    reported_python = true;
                    push_hint(
                        hints,
                        diags,
                        rel,
                        "python",
                        "python",
                        spec,
                        &format!("{}.{}", MAX_TESTED_PYTHON.0, MAX_TESTED_PYTHON.1),
                    );
                }
            } else {
                check_py_dep(&norm, spec, hints, diags);
            }
        }
    }
}

fn is_go_module(module: &str, base: &str) -> bool {
    module == base
        || module.strip_prefix(base).is_some_and(|rest| {
            rest.strip_prefix("/v")
                .is_some_and(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
        })
}

fn check_go_mod(rel: &str, text: &str, hints: &mut Vec<Value>, diags: &mut Vec<Diagnostic>) {
    let mut in_require = false;
    for raw in text.lines() {
        let line = raw.split("//").next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("go ")
            && let Some(ver) = parse_lower_bound_version(rest)
            && ver > MAX_TESTED_GO
        {
            push_hint(
                hints,
                diags,
                rel,
                "go",
                "go",
                rest.trim(),
                &format!("{}.{}", MAX_TESTED_GO.0, MAX_TESTED_GO.1),
            );
            continue;
        }
        if line == "require (" {
            in_require = true;
            continue;
        }
        if in_require && line == ")" {
            in_require = false;
            continue;
        }
        let req_line = if in_require {
            line
        } else if let Some(rest) = line.strip_prefix("require ") {
            rest.trim()
        } else {
            continue;
        };
        if raw.contains("// indirect") {
            continue;
        }
        let mut parts = req_line.split_whitespace();
        let (Some(module), Some(version)) = (parts.next(), parts.next()) else {
            continue;
        };
        let Some((major, _)) = parse_lower_bound_version(version) else {
            continue;
        };
        let (pkg, max_major, tested_label) = if is_go_module(module, "github.com/gofiber/fiber") {
            ("github.com/gofiber/fiber", 3, "v3.x")
        } else if is_go_module(module, "github.com/gin-gonic/gin") {
            ("github.com/gin-gonic/gin", 1, "v1.x")
        } else if is_go_module(module, "github.com/labstack/echo") {
            ("github.com/labstack/echo", 4, "v4.x")
        } else if is_go_module(module, "github.com/go-chi/chi") {
            ("github.com/go-chi/chi", 5, "v5.x")
        } else {
            continue;
        };
        if major > max_major {
            push_hint(hints, diags, rel, "go", pkg, version, tested_label);
        }
    }
}

fn check_package_json(rel: &str, text: &str, hints: &mut Vec<Value>, diags: &mut Vec<Diagnostic>) {
    let Ok(val) = serde_json::from_str::<Value>(text) else {
        return;
    };
    let mut reported_pkgs = HashSet::new();
    for section in ["dependencies", "devDependencies"] {
        let Some(obj) = val.get(section).and_then(|v| v.as_object()) else {
            continue;
        };
        for (name, spec_val) in obj {
            let Some(spec) = spec_val.as_str() else {
                continue;
            };
            let Some((major, _)) = parse_lower_bound_version(spec) else {
                continue;
            };
            let (max_major, tested_label) = match name.as_str() {
                "express" => (5, "5.x"),
                "fastify" => (5, "5.x"),
                "hono" => (4, "4.x"),
                "next" => (16, "16.x"),
                "@sveltejs/kit" => (2, "2.x"),
                "@trpc/server" => (11, "11.x"),
                "@tanstack/react-start" => (1, "1.x"),
                "@modelcontextprotocol/sdk" => (1, "1.x"),
                "@modelcontextprotocol/server" => (1, "1.x"),
                "fastmcp" => (3, "3.x"),
                _ => continue,
            };
            if major > max_major && reported_pkgs.insert(name.clone()) {
                push_hint(hints, diags, rel, "node", name, spec, tested_label);
            }
        }
    }
}

fn pyproject_newer_python(text: &str) -> Option<String> {
    let val = toml::from_str::<toml::Value>(text).ok()?;
    if let Some(req_py) = val
        .get("project")
        .and_then(|p| p.get("requires-python"))
        .and_then(|v| v.as_str())
        && let Some(ver) = parse_lower_bound_version(req_py)
        && ver > MAX_TESTED_PYTHON
    {
        return Some(req_py.to_string());
    }
    if let Some(spec) = val
        .get("tool")
        .and_then(|t| t.get("poetry"))
        .and_then(|p| p.get("dependencies"))
        .and_then(|d| d.get("python"))
        .and_then(|v| v.as_str().or_else(|| v.get("version").and_then(|s| s.as_str())))
        && let Some(ver) = parse_lower_bound_version(spec)
        && ver > MAX_TESTED_PYTHON
    {
        return Some(spec.to_string());
    }
    None
}

pub fn enrich_py001_diagnostics(
    discovered: &DiscoveredFiles,
    root: &Path,
    cache: &mut FileCache,
    diagnostics: &mut [Diagnostic],
) {
    if !diagnostics
        .iter()
        .any(|d| d.code == "PY001" && !d.message.contains("requires Python "))
    {
        return;
    }
    let mut manifests: Vec<(String, String, String)> = Vec::new();
    for fp in &discovered.all_files {
        if file_name(fp) != "pyproject.toml" {
            continue;
        }
        let text = cache.read_text(fp);
        if let Some(declared) = pyproject_newer_python(&text) {
            let rel = rel_path(fp, root);
            let dir = posix_dirname(&rel).to_string();
            manifests.push((dir, rel, declared));
        }
    }
    if manifests.is_empty() {
        return;
    }
    let tested = format!("{}.{}", MAX_TESTED_PYTHON.0, MAX_TESTED_PYTHON.1);
    for diag in diagnostics.iter_mut() {
        if diag.code != "PY001" || diag.message.contains("requires Python ") {
            continue;
        }
        let best = manifests
            .iter()
            .filter(|(dir, _, _)| dir.is_empty() || diag.file.starts_with(&format!("{dir}/")))
            .max_by_key(|(dir, _, _)| dir.len());
        if let Some((_, manifest_rel, declared)) = best {
            diag.message = format!(
                "{} — {manifest_rel} requires Python {declared} (tested max {tested}); consider updating codemap-lint or inspecting this file directly",
                diag.message
            );
        }
    }
}

fn check_cargo_toml(rel: &str, text: &str, hints: &mut Vec<Value>, diags: &mut Vec<Diagnostic>) {
    let Ok(val) = toml::from_str::<toml::Value>(text) else {
        return;
    };
    let edition = val
        .get("package")
        .and_then(|p| p.get("edition"))
        .and_then(|v| v.as_str())
        .or_else(|| {
            val.get("workspace")
                .and_then(|w| w.get("package"))
                .and_then(|p| p.get("edition"))
                .and_then(|v| v.as_str())
        });
    if let Some(edition) = edition
        && let Ok(ed) = edition.trim().parse::<u32>()
        && ed > 2024
    {
        push_hint(hints, diags, rel, "rust", "edition", edition, "2024");
    }
    let mut reported_deps = HashSet::new();
    let mut check_dep = |name: &str, spec: &str, hints: &mut Vec<Value>, diags: &mut Vec<Diagnostic>| {
        let Some((major, minor)) = parse_lower_bound_version(spec) else {
            return;
        };
        let (exceeded, tested_label) = match name {
            "axum" => ((major, minor) > (0, 8), "0.8.x"),
            "actix-web" => (major > 4, "4.x"),
            "rocket" => ((major, minor) > (0, 5), "0.5.x"),
            _ => return,
        };
        if exceeded && reported_deps.insert(name.to_string()) {
            push_hint(hints, diags, rel, "rust", name, spec, tested_label);
        }
    };
    let mut check_table = |table: &toml::map::Map<String, toml::Value>,
                           hints: &mut Vec<Value>,
                           diags: &mut Vec<Diagnostic>| {
        for (name, spec_val) in table {
            let spec = spec_val
                .as_str()
                .or_else(|| spec_val.get("version").and_then(|v| v.as_str()));
            if let Some(s) = spec {
                check_dep(name, s, hints, diags);
            }
        }
    };
    for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(table) = val.get(section).and_then(|v| v.as_table()) {
            check_table(table, hints, diags);
        }
    }
    if let Some(table) = val
        .get("workspace")
        .and_then(|w| w.get("dependencies"))
        .and_then(|v| v.as_table())
    {
        check_table(table, hints, diags);
    }
    if let Some(targets) = val.get("target").and_then(|v| v.as_table()) {
        for target_cfg in targets.values().filter_map(|v| v.as_table()) {
            for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
                if let Some(table) = target_cfg.get(section).and_then(|v| v.as_table()) {
                    check_table(table, hints, diags);
                }
            }
        }
    }
}

fn check_pom_xml(rel: &str, text: &str, hints: &mut Vec<Value>, diags: &mut Vec<Diagnostic>) {
    static XML_COMMENT_RE: OnceLock<Regex> = OnceLock::new();
    let comment_re = XML_COMMENT_RE.get_or_init(|| Regex::new(r"(?s)<!--.*?-->").unwrap());
    let cleaned = comment_re.replace_all(text, "");
    static PARENT_RE: OnceLock<Regex> = OnceLock::new();
    let parent_re = PARENT_RE.get_or_init(|| Regex::new(r"(?s)<parent>(.*?)</parent>").unwrap());
    static DEP_RE: OnceLock<Regex> = OnceLock::new();
    let dep_re = DEP_RE.get_or_init(|| Regex::new(r"(?s)<dependency>(.*?)</dependency>").unwrap());
    static ARTIFACT_RE: OnceLock<Regex> = OnceLock::new();
    let artifact_re = ARTIFACT_RE.get_or_init(|| Regex::new(r"<artifactId>\s*([^<\s]+)\s*</artifactId>").unwrap());
    static VERSION_RE: OnceLock<Regex> = OnceLock::new();
    let version_re = VERSION_RE.get_or_init(|| Regex::new(r"<version>\s*([^<\s]+)\s*</version>").unwrap());
    static SB_PROP_RE: OnceLock<Regex> = OnceLock::new();
    let sb_prop_re = SB_PROP_RE.get_or_init(|| {
        Regex::new(r"<spring-boot\.version>\s*([^<\s]+)\s*</spring-boot\.version>").unwrap()
    });
    let mut reported_sb = false;
    for parent in parent_re.captures_iter(&cleaned) {
        let body = &parent[1];
        if artifact_re
            .captures(body)
            .is_some_and(|a| &a[1] == "spring-boot-starter-parent")
            && let Some(ver) = version_re.captures(body)
            && let Some((major, _)) = parse_lower_bound_version(&ver[1])
            && major > 4
        {
            push_hint(hints, diags, rel, "jvm", "spring-boot", &ver[1], "3.x/4.x");
            reported_sb = true;
            break;
        }
    }
    if !reported_sb {
        for dep in dep_re.captures_iter(&cleaned) {
            let body = &dep[1];
            if artifact_re
                .captures(body)
                .is_some_and(|a| &a[1] == "spring-boot-dependencies")
                && let Some(ver) = version_re.captures(body)
                && let Some((major, _)) = parse_lower_bound_version(&ver[1])
                && major > 4
            {
                push_hint(hints, diags, rel, "jvm", "spring-boot", &ver[1], "3.x/4.x");
                reported_sb = true;
                break;
            }
        }
    }
    if !reported_sb
        && let Some(ver) = sb_prop_re.captures(&cleaned)
        && let Some((major, _)) = parse_lower_bound_version(&ver[1])
        && major > 4
    {
        push_hint(hints, diags, rel, "jvm", "spring-boot", &ver[1], "3.x/4.x");
    }
    static JAVA_VER_RE: OnceLock<Regex> = OnceLock::new();
    let jv_re = JAVA_VER_RE.get_or_init(|| {
        Regex::new(r"<(?:java\.version|maven\.compiler\.(?:source|release))>\s*(\d+)\s*</").unwrap()
    });
    for caps in jv_re.captures_iter(&cleaned) {
        if let Ok(ver) = caps[1].parse::<u32>()
            && ver > 25
        {
            push_hint(hints, diags, rel, "jvm", "java", &caps[1], "25");
            break;
        }
    }
}

fn extract_gradle_version_str(val: &toml::Value) -> Option<String> {
    if let Some(s) = val.as_str() {
        return Some(s.to_string());
    }
    for key in ["strictly", "require", "prefer"] {
        if let Some(s) = val.get(key).and_then(|v| v.as_str()) {
            return Some(s.to_string());
        }
    }
    None
}

fn check_gradle_version_catalog(
    rel: &str,
    text: &str,
    hints: &mut Vec<Value>,
    diags: &mut Vec<Diagnostic>,
) {
    let Ok(val) = toml::from_str::<toml::Value>(text) else {
        return;
    };
    let versions = val.get("versions").and_then(|v| v.as_table());
    let resolve_version = |entry: &toml::Value| -> Option<String> {
        let ver = entry.get("version")?;
        if let Some(s) = extract_gradle_version_str(ver) {
            return Some(s);
        }
        let vref = ver.get("ref").and_then(|r| r.as_str())?;
        extract_gradle_version_str(versions?.get(vref)?)
    };
    if let Some(plugins) = val.get("plugins").and_then(|v| v.as_table()) {
        for entry in plugins.values() {
            let ver = if let Some(s) = entry.as_str() {
                s.strip_prefix("org.springframework.boot:").map(ToString::to_string)
            } else if entry.get("id").and_then(|v| v.as_str()) == Some("org.springframework.boot") {
                resolve_version(entry)
            } else {
                None
            };
            if let Some(v) = ver
                && let Some((major, _)) = parse_lower_bound_version(&v)
                && major > 4
            {
                push_hint(hints, diags, rel, "jvm", "spring-boot", &v, "3.x/4.x");
                return;
            }
        }
    }
    if let Some(libs) = val.get("libraries").and_then(|v| v.as_table()) {
        for entry in libs.values() {
            let matches_sb = if let Some(s) = entry.as_str() {
                s.starts_with("org.springframework.boot:")
            } else {
                entry
                    .get("module")
                    .and_then(|v| v.as_str())
                    .is_some_and(|m| m.starts_with("org.springframework.boot:"))
                    || entry.get("group").and_then(|v| v.as_str())
                        == Some("org.springframework.boot")
            };
            if !matches_sb {
                continue;
            }
            let ver = if let Some(s) = entry.as_str() {
                s.split(':').nth(2).map(ToString::to_string)
            } else {
                resolve_version(entry)
            };
            if let Some(v) = ver
                && let Some((major, _)) = parse_lower_bound_version(&v)
                && major > 4
            {
                push_hint(hints, diags, rel, "jvm", "spring-boot", &v, "3.x/4.x");
                return;
            }
        }
    }
}

fn check_gradle(rel: &str, text: &str, hints: &mut Vec<Value>, diags: &mut Vec<Diagnostic>) {
    let no_block = mask_block_comments(text, false);
    let cleaned: String = no_block
        .lines()
        .map(|l| l.split("//").next().unwrap_or(l))
        .collect::<Vec<_>>()
        .join("\n");
    static SB_PLUGIN_RE: OnceLock<Regex> = OnceLock::new();
    let re = SB_PLUGIN_RE.get_or_init(|| {
        Regex::new(r#"org\.springframework\.boot["']?\s*(?:\)|,)?\s*version\s*\(?["']([^"']+)["']"#)
            .unwrap()
    });
    if let Some(caps) = re.captures(&cleaned)
        && let Some((major, _)) = parse_lower_bound_version(&caps[1])
        && major > 4
    {
        push_hint(hints, diags, rel, "jvm", "spring-boot", &caps[1], "3.x/4.x");
    }
}

pub fn check_manifest_versions(
    discovered: &DiscoveredFiles,
    root: &Path,
    cache: &mut FileCache,
) -> (Vec<Value>, Vec<Diagnostic>) {
    let mut hints = Vec::new();
    let mut diags = Vec::new();
    for fp in &discovered.all_files {
        let name = file_name(fp);
        if !matches!(
            name,
            "pyproject.toml"
                | "go.mod"
                | "package.json"
                | "Cargo.toml"
                | "pom.xml"
                | "build.gradle"
                | "build.gradle.kts"
                | "libs.versions.toml"
        ) {
            continue;
        }
        let rel = rel_path(fp, root);
        let text = cache.read_text(fp);
        match name {
            "pyproject.toml" => check_pyproject(&rel, &text, &mut hints, &mut diags),
            "go.mod" => check_go_mod(&rel, &text, &mut hints, &mut diags),
            "package.json" => check_package_json(&rel, &text, &mut hints, &mut diags),
            "Cargo.toml" => check_cargo_toml(&rel, &text, &mut hints, &mut diags),
            "pom.xml" => check_pom_xml(&rel, &text, &mut hints, &mut diags),
            "build.gradle" | "build.gradle.kts" => check_gradle(&rel, &text, &mut hints, &mut diags),
            "libs.versions.toml" => check_gradle_version_catalog(&rel, &text, &mut hints, &mut diags),
            _ => {}
        }
    }
    (hints, diags)
}

#[cfg(test)]
mod tests {
    use super::{
        check_cargo_toml, check_gradle_version_catalog, check_package_json, check_pom_xml,
        check_pyproject, is_go_module, parse_lower_bound_version,
    };

    #[test]
    fn parse_lower_bound_handles_upper_before_lower() {
        assert_eq!(parse_lower_bound_version("<17.0.0 >=16.0.0"), Some((16, 0)));
        assert_eq!(parse_lower_bound_version(">= 3.11, < 3.30"), Some((3, 11)));
        assert_eq!(parse_lower_bound_version("< 17.0.0 >= 16.0.0"), Some((16, 0)));
        assert_eq!(parse_lower_bound_version("!= 3.14, < 3.30"), None);
    }

    #[test]
    fn is_go_module_requires_numeric_version_suffix() {
        assert!(is_go_module("github.com/gofiber/fiber/v2", "github.com/gofiber/fiber"));
        assert!(is_go_module("github.com/gofiber/fiber/v12", "github.com/gofiber/fiber"));
        assert!(!is_go_module("github.com/gofiber/fiber/validator", "github.com/gofiber/fiber"));
    }

    #[test]
    fn manifest_checks_cover_extended_sections() {
        let mut hints = Vec::new();
        let mut diags = Vec::new();
        check_cargo_toml(
            "Cargo.toml",
            "[workspace.package]\nedition = \"2027\"\n[workspace.dependencies]\naxum = \"0.9\"\n[build-dependencies]\nrocket = \"0.6\"\n[target.'cfg(unix)'.dependencies]\nactix-web = \"5.0\"\n",
            &mut hints,
            &mut diags,
        );
        let cargo_pkgs: Vec<&str> = hints.iter().map(|h| h["package"].as_str().unwrap()).collect();
        assert_eq!(cargo_pkgs, vec!["edition", "rocket", "axum", "actix-web"]);

        hints.clear();
        diags.clear();
        check_pyproject(
            "pyproject.toml",
            "[dependency-groups]\ndev = [{ include-group = \"lint\" }, \"fastapi>=1.0\"]\n",
            &mut hints,
            &mut diags,
        );
        assert_eq!(hints.len(), 1);
        assert_eq!(hints[0]["package"], "fastapi");

        hints.clear();
        diags.clear();
        check_package_json(
            "package.json",
            r#"{"dependencies":{"@modelcontextprotocol/server":"^2.0.0","fastmcp":"^4.0.0"}}"#,
            &mut hints,
            &mut diags,
        );
        let node_pkgs: Vec<&str> = hints.iter().map(|h| h["package"].as_str().unwrap()).collect();
        assert!(node_pkgs.contains(&"@modelcontextprotocol/server"));
        assert!(node_pkgs.contains(&"fastmcp"));

        hints.clear();
        diags.clear();
        check_pom_xml(
            "pom.xml",
            "<project><properties><spring-boot.version>5.0.0</spring-boot.version></properties><dependencyManagement><dependencies><dependency><artifactId>spring-boot-dependencies</artifactId><version>5.1.0</version></dependency></dependencies></dependencyManagement></project>",
            &mut hints,
            &mut diags,
        );
        assert_eq!(hints.len(), 1);
        assert_eq!(hints[0]["package"], "spring-boot");

        hints.clear();
        diags.clear();
        check_pom_xml(
            "pom.xml",
            "<project><properties><spring-boot.version>5.2.0</spring-boot.version></properties></project>",
            &mut hints,
            &mut diags,
        );
        assert_eq!(hints.len(), 1);
        assert_eq!(hints[0]["declared"], "5.2.0");

        hints.clear();
        diags.clear();
        check_gradle_version_catalog(
            "gradle/libs.versions.toml",
            "[versions]\nspringBoot = \"5.0.0\"\n[plugins]\nspring-boot = { id = \"org.springframework.boot\", version.ref = \"springBoot\" }\n",
            &mut hints,
            &mut diags,
        );
        assert_eq!(hints.len(), 1);
        assert_eq!(hints[0]["declared"], "5.0.0");

        hints.clear();
        diags.clear();
        check_gradle_version_catalog(
            "gradle/libs.versions.toml",
            "[libraries]\nsb-bom = \"org.springframework.boot:spring-boot-dependencies:5.3.0\"\n",
            &mut hints,
            &mut diags,
        );
        assert_eq!(hints.len(), 1);
        assert_eq!(hints[0]["declared"], "5.3.0");

        hints.clear();
        diags.clear();
        check_gradle_version_catalog(
            "gradle/libs.versions.toml",
            "[versions]\nspringBoot = { strictly = \"5.4.0\" }\n[libraries]\nsb-starter = { module = \"org.springframework.boot:spring-boot-starter-web\", version.ref = \"springBoot\" }\n",
            &mut hints,
            &mut diags,
        );
        assert_eq!(hints.len(), 1);
        assert_eq!(hints[0]["declared"], "5.4.0");

        hints.clear();
        diags.clear();
        check_pyproject(
            "pyproject.toml",
            "[project]\ndependencies = [\"fastapi>=1.0\"]\n[dependency-groups]\ndev = [\"fastapi>=1.1\"]\n",
            &mut hints,
            &mut diags,
        );
        assert_eq!(hints.len(), 1);
    }

    #[test]
    fn parse_lower_bound_handles_hyphen_maven_or_and_placeholders() {
        assert_eq!(parse_lower_bound_version("14.0.0 - 17.0.0"), Some((14, 0)));
        assert_eq!(parse_lower_bound_version("[4.0.0, 5.0.0)"), Some((4, 0)));
        assert_eq!(parse_lower_bound_version("(4.0.0, 5.0.0]"), Some((4, 0)));
        assert_eq!(parse_lower_bound_version("${springBoot5Version}"), None);
        assert_eq!(parse_lower_bound_version("^18.0.0 || *"), None);
        assert_eq!(parse_lower_bound_version("^18.0.0 || ^16.2.0"), Some((16, 2)));
    }
}
