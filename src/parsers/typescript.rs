use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::OnceLock;

use crate::cache::FileCache;
use crate::constants::HTTP_VERBS;
use crate::discovery::rel_path;
use crate::models::{LayerFacts, Location, OutlineItem, ProjectConfig};
use crate::parsers::javascript::{
    dom_def_pats, dom_ref_pats, extract_js_env_reads, has_js_api_signal,
    is_class_or_obj_header, js_block_end, js_def, js_line_str_clean, strip_js_comments, AxiosClients,
    ImportedHttpWrappers,
};
use crate::parsers::js_source::LiteralPositions;

const JS_SKIP_PREFIXES: &[&str] = &[
    "return ", "return;", "import ", "if ", "if(", "for ", "for(", "while ", "while(", "throw ",
    "await ", "else ", "else{", "case ",
];
const JS_CONTROL: &[&str] = &[
    "if", "for", "while", "switch", "catch", "else", "with", "function", "return", "throw", "new",
    "typeof", "delete", "await", "yield", "try", "finally", "do",
];

fn ts_fn() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*(?:export\s+)?(?:default\s+)?(?:async\s+)?function\s*\*?\s*([A-Za-z_$][\w$]*)\s*(?:<[^>]*>)?\s*\(").unwrap())
}
fn ts_const_fn() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*(?:export\s+)?(?:const|let|var)\s+([A-Za-z_$][\w$]*)(?:\s*:\s*[^=]+)?\s*=\s*(?:[\w$]+\s*\(\s*)?(?:async\s+)?(?:function\b|(?:<[^>]*>\s*)?\([^)]*\)\s*(?::\s*[^=]+)?=>|[A-Za-z_$][\w$]*\s*=>)").unwrap())
}
fn ts_const_head() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*(?:export\s+)?(?:const|let|var)\s+([A-Za-z_$][\w$]*)(?:\s*:\s*[^=]+)?\s*=\s*(?:async\s+)?(?:<[^>]*>\s*)?\(").unwrap())
}
fn ts_class() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*(?:export\s+)?(?:default\s+)?(?:abstract\s+)?class\s+([A-Za-z_$][\w$]*)\b").unwrap())
}
fn ts_iface() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*(?:export\s+)?interface\s+([A-Za-z_$][\w$]*)\b").unwrap())
}
fn ts_type() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*(?:export\s+)?type\s+([A-Za-z_$][\w$]*)\s*(?:<[^>]*>)?\s*=").unwrap())
}
fn ts_const() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*(?:export\s+)?const\s+([A-Z][A-Z0-9_]{1,})\b(?:\s*:\s*[^=]+)?\s*=").unwrap())
}
fn ts_method() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*(?:(?:public|private|protected|static|readonly|override|abstract|async)\s+)*(?:(?:get|set)\s+)?([A-Za-z_$][\w$]*)\s*(?:<[^>{};]*>)?\s*\([^;{}]*\)\s*(?::\s*[^{;=]+)?\s*\{").unwrap())
}
fn wrapped_default() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*export\s+default\s+([\w$]+)\s*\(").unwrap())
}

pub fn ts_method_def(line: &str) -> String {
    let s = line.trim_start();
    if s.is_empty() {
        return String::new();
    }
    let first = s.chars().next().unwrap();
    if !(first.is_ascii_alphabetic() || first == '_' || first == '$') {
        return String::new();
    }
    if JS_SKIP_PREFIXES.iter().any(|p| s.starts_with(p)) || !s.contains('{') {
        return String::new();
    }
    if let Some(caps) = ts_method().captures(line) {
        if !JS_CONTROL.contains(&caps[1].as_ref()) {
            return caps[1].to_string();
        }
    }
    String::new()
}

pub fn ts_def(line: &str) -> String {
    let s = line.trim_start();
    if s.is_empty() {
        return String::new();
    }
    let first = s.chars().next().unwrap();
    if !(first.is_ascii_alphabetic() || first == '_' || first == '$') {
        return String::new();
    }
    for pat in [ts_fn(), ts_const_fn(), ts_class(), ts_iface(), ts_type()] {
        if let Some(caps) = pat.captures(line) {
            return caps[1].to_string();
        }
    }
    ts_method_def(line)
}

fn paren_expr_end(lines: &[String], start_idx: usize, col_after_arrow: usize) -> usize {
    let mut depth = 0i32;
    let mut seen_open = false;
    for idx in start_idx..lines.len() {
        let segment = if idx == start_idx {
            lines[idx].chars().skip(col_after_arrow).collect::<String>()
        } else {
            lines[idx].clone()
        };
        for ch in segment.chars() {
            if ch == '(' {
                depth += 1;
                seen_open = true;
            } else if ch == ')' {
                depth -= 1;
                if seen_open && depth <= 0 {
                    return idx + 1;
                }
            }
        }
    }
    start_idx + 1
}

pub fn match_multiline_ts_arrow(lines: &[String], start_idx: usize) -> Option<(String, usize)> {
    let m = ts_const_head().captures(lines.get(start_idx)?)?;
    let head_end = m.get(0).unwrap().end();
    let mut depth = 0i32;
    let mut end_param_idx: Option<usize> = None;
    let mut close_col = 0usize;
    let max_j = lines.len().min(start_idx + 15);
    for j in start_idx..max_j {
        let (seg, offset) = if j == start_idx {
            (lines[j].get(head_end.saturating_sub(1)..).unwrap_or(""), head_end.saturating_sub(1))
        } else {
            (lines[j].as_str(), 0)
        };
        for (col, ch) in seg.chars().enumerate() {
            if ch == '(' {
                depth += 1;
            } else if ch == ')' {
                depth -= 1;
                if depth == 0 {
                    end_param_idx = Some(j);
                    close_col = offset + col;
                    break;
                }
            }
        }
        if end_param_idx.is_some() {
            break;
        }
    }
    let end_param_idx = end_param_idx?;
    let after = lines[end_param_idx].get(close_col + 1..).unwrap_or("");
    let (arrow_idx, arrow_pos) = if after.contains("=>") {
        (end_param_idx, close_col + 1 + after.find("=>").unwrap())
    } else if end_param_idx + 1 < lines.len() && lines[end_param_idx + 1].contains("=>") {
        let next = lines[end_param_idx + 1].trim_start();
        if next.starts_with("=>") || next.starts_with(':') {
            (end_param_idx + 1, lines[end_param_idx + 1].find("=>").unwrap())
        } else {
            return None;
        }
    } else {
        return None;
    };
    let post_arrow = lines[arrow_idx].get(arrow_pos + 2..).unwrap_or("").trim_start();
    let end_line = if post_arrow.starts_with('(') {
        paren_expr_end(lines, arrow_idx, arrow_pos + 2)
    } else {
        js_block_end(lines, arrow_idx)
    };
    Some((m[1].to_string(), end_line))
}

fn classify_ts_callable(name: &str) -> &'static str {
    if name.starts_with("use") && name.chars().nth(3).is_some_and(|c| c.is_uppercase()) {
        "hook"
    } else if name.chars().next().is_some_and(|c| c.is_uppercase()) && name.chars().any(|c| c.is_lowercase()) {
        "component"
    } else {
        "fn"
    }
}

fn ts_callable_end(lines: &[String], start_idx: usize) -> usize {
    let line = &lines[start_idx];
    if let Some(arrow_idx) = line.find("=>") {
        if line[arrow_idx + 2..].trim_start().starts_with('(') {
            let mut depth = 0i32;
            let mut seen_open = false;
            for idx in start_idx..lines.len() {
                let segment = if idx == start_idx { &line[arrow_idx + 2..] } else { lines[idx].as_str() };
                for ch in segment.chars() {
                    if ch == '(' {
                        depth += 1;
                        seen_open = true;
                    } else if ch == ')' {
                        depth -= 1;
                        if seen_open && depth <= 0 {
                            return idx + 1;
                        }
                    }
                }
            }
            return start_idx + 1;
        }
    }
    js_block_end(lines, start_idx)
}

fn ts_type_or_block_end(lines: &[String], start_idx: usize) -> usize {
    if lines[start_idx].contains('{') {
        return js_block_end(lines, start_idx);
    }
    if lines[start_idx].contains(';') {
        return start_idx + 1;
    }
    for idx in start_idx + 1..lines.len().min(start_idx + 40) {
        if lines[idx].contains('{') {
            return js_block_end(lines, start_idx);
        }
        if lines[idx].contains(';') {
            return idx + 1;
        }
    }
    start_idx + 1
}

pub fn outline_ts_react(lines: &[String], route_path: &str) -> Vec<OutlineItem> {
    let mut items = Vec::new();
    let mut brace_depth = 0i32;
    let mut containers: Vec<(i32, String)> = Vec::new();
    let mut in_block = false;
    for (idx, raw_line) in lines.iter().enumerate() {
        let (code_line, next) = strip_js_comments(raw_line, in_block);
        in_block = next;
        let cleaned = js_line_str_clean(&code_line);
        while containers.last().is_some_and(|(d, _)| *d > brace_depth) {
            containers.pop();
        }
        let in_class = brace_depth == 1 && containers.last().is_some_and(|(_, k)| k == "class_or_obj");
        let in_component = brace_depth == 1 && containers.last().is_some_and(|(_, k)| k == "component");
        let allow_decl = brace_depth == 0 || in_class || in_component;
        let mut matched_kind = String::new();
        if !route_path.is_empty() {
            if let Some(wrapped) = wrapped_default().captures(&code_line) {
                let mut item = OutlineItem::new("handler", wrapped[1].to_string(), idx + 1, js_block_end(lines, idx));
                item.extra = route_path.to_string();
                items.push(item);
                matched_kind = "fn".into();
            }
        }
        if matched_kind.is_empty() && allow_decl {
            if let Some(m) = ts_class().captures(&code_line) {
                items.push(OutlineItem::new("class", m[1].to_string(), idx + 1, js_block_end(lines, idx)));
                matched_kind = "class_or_obj".into();
            } else if brace_depth == 0 {
                if let Some(m) = ts_iface().captures(&code_line) {
                    items.push(OutlineItem::new("interface", m[1].to_string(), idx + 1, ts_type_or_block_end(lines, idx)));
                    matched_kind = "fn".into();
                } else if let Some(m) = ts_type().captures(&code_line) {
                    items.push(OutlineItem::new("type", m[1].to_string(), idx + 1, ts_type_or_block_end(lines, idx)));
                    matched_kind = "fn".into();
                }
            }
            if matched_kind.is_empty() {
                if let Some(m) = ts_fn().captures(&code_line).or_else(|| ts_const_fn().captures(&code_line)) {
                    let name = m[1].to_string();
                    let kind = classify_ts_callable(&name);
                    let mut item = OutlineItem::new(kind, name.clone(), idx + 1, ts_callable_end(lines, idx));
                    if !route_path.is_empty() && HTTP_VERBS.contains(&name.as_str()) {
                        item.extra = format!("{name} {route_path}");
                    }
                    items.push(item);
                    matched_kind = kind.into();
                } else if let Some((name, end_line)) = match_multiline_ts_arrow(lines, idx) {
                    let kind = classify_ts_callable(&name);
                    let mut item = OutlineItem::new(kind, name.clone(), idx + 1, end_line);
                    if !route_path.is_empty() && HTTP_VERBS.contains(&name.as_str()) {
                        item.extra = format!("{name} {route_path}");
                    }
                    items.push(item);
                    matched_kind = kind.into();
                } else if in_class {
                    let mname = {
                        let t = ts_method_def(&code_line);
                        if t.is_empty() { js_def(&code_line) } else { t }
                    };
                    if !mname.is_empty() {
                        items.push(OutlineItem::new("method", mname, idx + 1, js_block_end(lines, idx)));
                        matched_kind = "fn".into();
                    }
                } else if brace_depth == 0 {
                    if let Some(m) = ts_const().captures(&code_line) {
                        items.push(OutlineItem::new("const", m[1].to_string(), idx + 1, idx + 1));
                    }
                }
            }
        }
        let delta = cleaned.matches('{').count() as i32 - cleaned.matches('}').count() as i32;
        if delta > 0 {
            let new_depth = brace_depth + delta;
            if !matched_kind.is_empty() {
                containers.push((new_depth, matched_kind));
            } else if brace_depth == 0 {
                containers.push((new_depth, if is_class_or_obj_header(&cleaned) { "class_or_obj".into() } else { "fn".into() }));
            }
        }
        brace_depth = (brace_depth + delta).max(0);
    }
    items
}

pub fn extract_ts_facts(
    ts_files: &[String],
    root: &Path,
    cache: &mut FileCache,
    config: &ProjectConfig,
    mode: &str,
    include_enclosing_fn: bool,
    route_literals: Option<&HashMap<String, LiteralPositions>>,
    hono_files: Option<&HashSet<String>>,
    axios_imports: Option<&HashMap<String, AxiosClients>>,
    http_imports: Option<&ImportedHttpWrappers>,
) -> LayerFacts {
    let mut facts = LayerFacts::default();
    let collect_defs = !config.duplicate_helpers.js.is_empty();
    let api_patterns = crate::parsers::javascript::ApiRequestPatterns::new(&config.api_prefixes);
    let _ = mode;
    for fp in ts_files {
        let rel = rel_path(fp, root);
        let imported = axios_imports.and_then(|m| m.get(&rel));
        let wrappers = http_imports.and_then(|m| m.get(&rel));
        let hono = hono_files.is_some_and(|files| files.contains(&rel));
        let (has_api, has_dom_def, has_dom_ref) = {
            let src = cache.text_ref(fp);
            for (key, locs) in extract_js_env_reads(src, &rel, hono) {
                facts.env_reads.entry(key).or_default().extend(locs);
            }
            (
                imported.is_some() || wrappers.is_some() || has_js_api_signal(src, &config.api_prefixes),
                src.contains("id"),
                ["getElementById", "querySelector", "$(", "jQuery("].iter().any(|k| src.contains(k)),
            )
        };
        if !has_api && !collect_defs && !has_dom_def && !has_dom_ref {
            continue;
        }
        let lines = cache.shared_lines(fp);
        if has_api {
            facts.api_calls.extend(crate::parsers::javascript::extract_api_calls_with_patterns(
                &lines,
                &rel,
                fp,
                cache,
                &api_patterns,
                true,
                include_enclosing_fn,
                route_literals.and_then(|m| m.get(&rel)),
                imported,
                wrappers,
            ));
        }
        if has_dom_def || has_dom_ref {
            for (idx, line) in lines.iter().enumerate() {
                let lineno = idx + 1;
                if line.contains("id") {
                    for pat in dom_def_pats() {
                        for caps in pat.captures_iter(line) {
                            facts.dom_defs.entry(caps[1].to_string()).or_default().push(Location::new(rel.clone(), lineno));
                        }
                    }
                }
                if line.contains("getElementById") || line.contains("querySelector") || line.contains("$(") || line.contains("jQuery(") {
                    let mut ids = Vec::new();
                    for pat in dom_ref_pats() {
                        for caps in pat.captures_iter(line) {
                            facts.dom_refs.entry(caps[1].to_string()).or_default().push(Location::new(rel.clone(), lineno));
                            ids.push(caps[1].to_string());
                        }
                    }
                    let mut uniq = Vec::new();
                    for id in &ids {
                        if !uniq.contains(id) {
                            uniq.push(id.clone());
                        }
                    }
                    if uniq.len() >= 2 && (line.contains("||") || line.contains("??")) {
                        facts.dom_fallback_groups.insert((rel.clone(), lineno), uniq);
                    }
                }
            }
        }
        if !collect_defs {
            continue;
        }
        for (idx, line) in lines.iter().enumerate() {
            let name = {
                let t = ts_def(line);
                if t.is_empty() { js_def(line) } else { t }
            };
            if !name.is_empty() {
                facts.js_defs.entry(name).or_default().push(Location::new(rel.clone(), idx + 1));
            }
        }
    }
    facts
}
