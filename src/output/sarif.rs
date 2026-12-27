use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

use crate::constants::{ERROR_KEYS, INFO_KEYS, VERSION};

fn sarif_rule_meta(rule_id: &str) -> (&'static str, &'static str) {
    match rule_id {
        "unknown_setting_reads" => ("Unknown Setting Read", "Code reads a setting key not defined in known configuration sources."),
        "unmapped_fetches" => ("Unmapped Request", "Frontend or client HTTP request does not match any discovered backend route."),
        "method_mismatches" => ("HTTP Method Mismatch", "Request HTTP method is not registered on the matching backend route."),
        "cross_port_fetches" => ("Cross-Service Request", "Relative request targets a route owned by a different configured service."),
        "missing_onclick_handlers" => ("Missing Event Handler", "UI event hook references a handler function that was not found."),
        "missing_dom_ids" => ("Missing DOM ID", "Code or template references a DOM element ID that is not defined."),
        "doc_issues" => ("Stale Documentation Reference", "Documentation references a path, symbol, route, or DOM ID not found in code."),
        "agent_doc_issues" => ("Agent Instruction Hygiene", "Root AGENTS.md / CLAUDE.md interop or Codex 32 KiB size-limit finding."),
        "unresolved_routes" => ("Unresolved Route", "Backend route registration uses a dynamic or unresolved path/prefix."),
        "duplicate_routes" => ("Duplicate Route", "Multiple handlers register the same HTTP method and path."),
        "unresolved_api_origins" => ("Unresolved API Origin", "Request uses a dynamic host or base URL that cannot be matched statically."),
        "unresolved_api_wrappers" => ("Unresolved API Wrapper", "Configured HTTP wrapper call is missing a static method or path argument."),
        "proxied_fetches" => ("Proxied Request", "Relative request matches an external proxy prefix rather than a local route."),
        "external_api_requests" => ("External API Request", "Request matches an entry declared under [external_api]."),
        "unused_settings" => ("Unused Setting", "Defined configuration key has no detected readers."),
        "unused_window_handlers" => ("Unused Window Handler", "Handler attached to window has no detected UI references."),
        "unused_env_example" => ("Unused Env Declaration", "Variable declared in .env.example has no detected reads."),
        "undeclared_env_reads" => ("Undeclared Env Read", "Code reads an environment variable not declared in .env.example."),
        "suspected_setting_typos" => ("Suspected Setting Typo", "Config key read is one edit away from a known setting key."),
        "duplicate_helpers" => ("Duplicate Helper", "Helper function duplicates a configured canonical shared helper."),
        "nested_git_repos" => ("Nested Git Repositories", "Root contains multiple nested git repositories; rerun with --root."),
        _ => ("Wiring Finding", "Cross-layer wiring finding reported by codemap-lint."),
    }
}

fn sarif_location(uri: &str, line: u64) -> Value {
    let mut physical = json!({
        "artifactLocation": { "uri": uri }
    });
    if line > 0 {
        physical["region"] = json!({ "startLine": line });
    }
    json!([{ "physicalLocation": physical }])
}

fn make_result(rule_id: &str, level: &str, message: String, file: &str, line: u64) -> Value {
    let mut out = json!({
        "ruleId": rule_id,
        "level": level,
        "message": { "text": message },
    });
    if !file.is_empty() {
        out["locations"] = sarif_location(file, line);
    }
    out
}

fn format_request_label(item: &Value) -> String {
    let raw = item
        .get("raw")
        .or_else(|| item.get("norm"))
        .or_else(|| item.get("path"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if let Some(method) = item.get("method").and_then(Value::as_str).filter(|m| !m.is_empty()) {
        format!("{method} {raw}")
    } else {
        raw.to_string()
    }
}

fn collect_check_results(res: &Value, key: &str, level: &str, out: &mut Vec<Value>) {
    let Some(val) = res.get(key) else {
        return;
    };
    match val {
        Value::Array(items) => {
            for item in items {
                if let Some(text) = item.as_str() {
                    out.push(make_result(key, level, format!("{key}: {text}"), "", 0));
                    continue;
                }
                let file = item
                    .get("file")
                    .or_else(|| {
                        item.get("locations")
                            .and_then(Value::as_array)
                            .and_then(|a| a.first())
                            .and_then(|l| l.get("file"))
                    })
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let line = item
                    .get("line")
                    .or_else(|| {
                        item.get("locations")
                            .and_then(Value::as_array)
                            .and_then(|a| a.first())
                            .and_then(|l| l.get("line"))
                    })
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let msg = match key {
                    "unmapped_fetches" => format!("Unmapped request: {}", format_request_label(item)),
                    "method_mismatches" => {
                        let allowed = item
                            .get("allowed")
                            .and_then(Value::as_array)
                            .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "))
                            .unwrap_or_default();
                        format!("Method mismatch: {} (allowed: {allowed})", format_request_label(item))
                    }
                    "cross_port_fetches" => format!(
                        "Cross-service request: {} (served on {})",
                        format_request_label(item),
                        item.get("target_server").and_then(Value::as_str).unwrap_or("")
                    ),
                    "duplicate_routes" => format!("Duplicate route: {}", format_request_label(item)),
                    "unresolved_routes" => {
                        let detail = item
                            .get("raw")
                            .or_else(|| item.get("path"))
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                            .unwrap_or_else(|| {
                                let func = item.get("fn").and_then(Value::as_str).unwrap_or("");
                                let exprs = item
                                    .get("expressions")
                                    .and_then(Value::as_array)
                                    .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "))
                                    .unwrap_or_default();
                                match (func.is_empty(), exprs.is_empty()) {
                                    (false, false) => format!("{func} ({exprs})"),
                                    (false, true) => func.to_string(),
                                    (true, false) => exprs,
                                    (true, true) => String::new(),
                                }
                            });
                        format!("Unresolved route: {detail}")
                    }
                    "unresolved_api_origins" | "unresolved_api_wrappers" => format!(
                        "{}: {}",
                        format_request_label(item),
                        item.get("reason").and_then(Value::as_str).unwrap_or("unresolved")
                    ),
                    "proxied_fetches" => format!("Proxied request: {}", format_request_label(item)),
                    "external_api_requests" => format!(
                        "External API request: {} -> {}",
                        format_request_label(item),
                        item.get("target_service").and_then(Value::as_str).unwrap_or("")
                    ),
                    "doc_issues" => {
                        let kind = item.get("kind").and_then(Value::as_str).unwrap_or("reference");
                        let missing = item.get("missing").and_then(Value::as_str).unwrap_or("");
                        format!("Missing {kind} referenced in docs: {missing}")
                    }
                    _ => format!("{key}: {}", format_request_label(item)),
                };
                out.push(make_result(key, level, msg, file, line));
            }
        }
        Value::Object(map) => {
            let mut keys: Vec<_> = map.keys().collect();
            keys.sort();
            for name in keys {
                let locs = map[name].as_array().map(Vec::as_slice).unwrap_or(&[]);
                if locs.is_empty() {
                    out.push(make_result(key, level, format!("{key}: {name}"), "", 0));
                    continue;
                }
                for loc in locs {
                    let file = loc.get("file").and_then(Value::as_str).unwrap_or("");
                    let line = loc.get("line").and_then(Value::as_u64).unwrap_or(0);
                    let msg = match key {
                        "missing_onclick_handlers" => format!("Missing handler: {name}"),
                        "missing_dom_ids" => format!("Missing DOM ID: #{name}"),
                        "unused_window_handlers" => format!("Unused window handler: {name}"),
                        "suspected_setting_typos" => format!("Suspected setting typo: {name}"),
                        "duplicate_helpers" => {
                            let canon = loc.get("canonical").and_then(Value::as_str).unwrap_or("");
                            if canon.is_empty() {
                                format!("Duplicate helper: {name}")
                            } else {
                                format!("Duplicate helper: {name} (use {canon})")
                            }
                        }
                        _ => format!("{key}: {name}"),
                    };
                    out.push(make_result(key, level, msg, file, line));
                }
            }
        }
        _ => {}
    }
}

fn wrap_sarif(results: Vec<Value>) -> String {
    let mut seen_rules = BTreeSet::new();
    let mut rules = Vec::new();
    for r in &results {
        if let Some(id) = r.get("ruleId").and_then(Value::as_str)
            && seen_rules.insert(id.to_string())
        {
            let (short, full) = sarif_rule_meta(id);
            rules.push(json!({
                "id": id,
                "name": short,
                "shortDescription": { "text": short },
                "fullDescription": { "text": full },
            }));
        }
    }
    let sarif = json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": {
                "driver": {
                    "name": "codemap-lint",
                    "version": VERSION,
                    "informationUri": "https://github.com/wongsakornku/codemap-lint",
                    "rules": rules,
                }
            },
            "results": results,
        }]
    });
    serde_json::to_string_pretty(&sarif).unwrap_or_else(|_| "{}".into())
}

pub fn format_sarif_check(res: &Value) -> String {
    let mut results = Vec::new();
    for key in ERROR_KEYS {
        collect_check_results(res, key, "error", &mut results);
    }
    for key in INFO_KEYS {
        collect_check_results(res, key, "warning", &mut results);
    }
    wrap_sarif(results)
}

pub fn format_sarif_check_docs(res: &Value) -> String {
    let mut results = Vec::new();
    if let Some(items) = res.get("missing").and_then(Value::as_array) {
        for item in items {
            let file = item.get("file").and_then(Value::as_str).unwrap_or("");
            let line = item.get("line").and_then(Value::as_u64).unwrap_or(0);
            let kind = item.get("kind").and_then(Value::as_str).unwrap_or("reference");
            let missing = item.get("missing").and_then(Value::as_str).unwrap_or("");
            results.push(make_result(
                "doc_issues",
                "error",
                format!("Missing {kind} referenced in docs: {missing}"),
                file,
                line,
            ));
        }
    }
    if let Some(items) = res.get("agent_doc_issues").and_then(Value::as_array) {
        for item in items {
            let file = item.get("file").and_then(Value::as_str).unwrap_or("");
            let msg = item.get("message").and_then(Value::as_str).unwrap_or("Agent instruction issue");
            results.push(make_result("agent_doc_issues", "warning", msg.to_string(), file, 1));
        }
    }
    wrap_sarif(results)
}

fn toml_escape_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 || c == '\x7f' => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn build_baseline_toml(res: &Value) -> String {
    let mut entries: BTreeMap<&'static str, BTreeSet<String>> = BTreeMap::new();

    for key in ["unmapped_fetches", "cross_port_fetches", "proxied_fetches"] {
        if let Some(items) = res.get(key).and_then(Value::as_array) {
            for item in items {
                if let Some(val) = item.get("norm").or_else(|| item.get("raw")).and_then(Value::as_str)
                    && !val.is_empty()
                {
                    entries.entry(key).or_default().insert(val.to_string());
                }
            }
        }
    }

    for key in ["method_mismatches", "duplicate_routes"] {
        if let Some(items) = res.get(key).and_then(Value::as_array) {
            for item in items {
                let path = item.get("norm").or_else(|| item.get("path")).or_else(|| item.get("raw")).and_then(Value::as_str).unwrap_or("");
                let method = item.get("method").and_then(Value::as_str).unwrap_or("");
                if !path.is_empty() {
                    let sig = if method.is_empty() {
                        path.to_string()
                    } else {
                        format!("{method} {path}")
                    };
                    entries.entry(key).or_default().insert(sig);
                }
            }
        }
    }

    for key in ["missing_onclick_handlers", "missing_dom_ids"] {
        if let Some(map) = res.get(key).and_then(Value::as_object) {
            for name in map.keys() {
                if !name.is_empty() {
                    entries.entry(key).or_default().insert(name.clone());
                }
            }
        }
    }

    for key in ["undeclared_env_reads", "unknown_setting_reads"] {
        if let Some(items) = res.get(key).and_then(Value::as_array) {
            for item in items {
                if let Some(name) = item.as_str()
                    && !name.is_empty()
                {
                    entries.entry(key).or_default().insert(name.to_string());
                }
            }
        }
    }

    let mut lines = vec!["[baseline]".to_string()];
    for (key, vals) in entries {
        if vals.is_empty() {
            continue;
        }
        let formatted: Vec<String> = vals.iter().map(|v| toml_escape_string(v)).collect();
        if formatted.len() == 1 {
            lines.push(format!("{key} = [{}]", formatted[0]));
        } else {
            lines.push(format!("{key} = ["));
            for v in formatted {
                lines.push(format!("    {v},"));
            }
            lines.push("]".to_string());
        }
    }
    lines.push(String::new());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::toml_escape_string;

    #[test]
    fn toml_escape_string_handles_control_chars() {
        let input = "a\0b\x07c\x08d\x0ce\x1bf\x7fg";
        let escaped = toml_escape_string(input);
        assert_eq!(escaped, r#""a\u0000b\u0007c\bd\fe\u001bf\u007fg""#);
        let parsed: toml::Value = toml::from_str(&format!("v = {escaped}")).expect("valid TOML");
        assert_eq!(parsed["v"].as_str(), Some(input));
    }

    #[test]
    fn sarif_unresolved_routes_falls_back_to_fn_and_expressions() {
        let res = serde_json::json!({
            "unresolved_routes": [{
                "file": "app.py",
                "line": 10,
                "fn": "register",
                "expressions": ["prefix + '/x'"]
            }]
        });
        let sarif: serde_json::Value = serde_json::from_str(&super::format_sarif_check(&res)).expect("valid sarif");
        let msg = sarif["runs"][0]["results"][0]["message"]["text"].as_str().unwrap_or("");
        assert_eq!(msg, "Unresolved route: register (prefix + '/x')");
    }
}
