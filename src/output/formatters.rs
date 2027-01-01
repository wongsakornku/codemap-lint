use indexmap::IndexMap;
use serde_json::Value;
use std::collections::BTreeMap;

use crate::constants::{HTML_EXTS, INFO_KEYS, JS_TS_EXTS, JSP_EXTS, JVM_EXTS, ROBOT_EXTS, has_ext};

pub fn prune_empty_in_place(obj: &mut Value) {
    match obj {
        Value::Object(map) => {
            map.retain(|_, v| {
                prune_empty_in_place(v);
                !matches!(v, Value::Array(a) if a.is_empty())
                    && !matches!(v, Value::Object(m) if m.is_empty())
            });
        }
        Value::Array(items) => {
            for item in items {
                prune_empty_in_place(item);
            }
        }
        _ => {}
    }
}

pub fn prune_empty(obj: &Value) -> Value {
    let mut cloned = obj.clone();
    prune_empty_in_place(&mut cloned);
    cloned
}

pub fn format_json(data: &Value) -> String {
    serde_json::to_string(&prune_empty(data)).unwrap_or_else(|_| "{}".into())
}

pub fn format_locs(locs: &[Value]) -> String {
    let mut by_file: IndexMap<String, Vec<String>> = IndexMap::new();
    for x in locs {
        let file = x
            .get("file")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let line = x
            .get("line")
            .and_then(|v| v.as_u64())
            .unwrap_or(0)
            .to_string();
        by_file.entry(file).or_default().push(line);
    }
    by_file
        .into_iter()
        .map(|(f, ls)| format!("{f}:{}", ls.join(",")))
        .collect::<Vec<_>>()
        .join(", ")
}

fn arr<'a>(res: &'a Value, key: &str) -> &'a [Value] {
    res.get(key)
        .and_then(|v| v.as_array())
        .map(|a| a.as_slice())
        .unwrap_or(&[])
}

fn context_lines(operators: &[Value], calls: &[Value]) -> Vec<String> {
    let mut by_line: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    for op in operators {
        let line = op.get("line").and_then(|v| v.as_u64()).unwrap_or(0);
        let end = op.get("end").and_then(|v| v.as_u64()).unwrap_or(line);
        let span = if end != line {
            format!("{line}-{end}")
        } else {
            line.to_string()
        };
        let text = op
            .get("text")
            .and_then(|v| v.as_str())
            .or_else(|| op.get("name").and_then(|v| v.as_str()))
            .unwrap_or("");
        let entry = format!("{span} {text}");
        let entries = by_line.entry(line).or_default();
        if !entries.contains(&entry) {
            entries.push(entry);
        }
    }
    for site in calls {
        let line = site.get("line").and_then(|v| v.as_u64()).unwrap_or(0);
        by_line.entry(line).or_default().push(format!(
            "{}.{} ({})",
            site.get("receiver").and_then(|v| v.as_str()).unwrap_or(""),
            site.get("method").and_then(|v| v.as_str()).unwrap_or(""),
            site.get("type").and_then(|v| v.as_str()).unwrap_or("")
        ));
    }
    by_line
        .into_values()
        .map(|items| format!("    {}", items.join(", ")))
        .collect()
}

fn format_outline_item(it: &Value) -> Vec<String> {
    let suffix = it
        .get("route")
        .and_then(|v| v.as_str())
        .map(|r| format!("\t{r}"))
        .unwrap_or_default();
    let modifier = if it.get("suspend").and_then(|v| v.as_bool()).unwrap_or(false) {
        "suspend "
    } else {
        ""
    };
    let sig = it.get("signature").and_then(|v| v.as_str()).unwrap_or("");
    let raw_name = it.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let kind = it.get("kind").and_then(|v| v.as_str()).unwrap_or("");
    let name = if kind.starts_with("robot_") {
        if !sig.is_empty() {
            sig.to_string()
        } else {
            raw_name.to_string()
        }
    } else if sig.starts_with("async ") {
        format!("{raw_name} {sig}")
    } else {
        format!("{raw_name}{sig}")
    };
    let doc = it
        .get("doc")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|d| format!("\t# {d}"))
        .unwrap_or_default();
    let mut out = vec![format!(
        "{}\t{modifier}{kind}\t{name}{suffix}{doc}",
        it.get("lines").and_then(|v| v.as_str()).unwrap_or(""),
    )];
    out.extend(context_lines(arr(it, "operators"), &[]));
    out
}

pub fn format_outline(res: &Value) -> String {
    if let Some(err) = res.get("error").and_then(|v| v.as_str()) {
        return format!(
            "{}: {err}",
            res.get("file").and_then(|v| v.as_str()).unwrap_or("")
        );
    }
    if res.get("skipped").and_then(Value::as_str) == Some("generated_robot_output") {
        return format!("{}: skipped Robot Framework output", field(res, "file"));
    }
    if let Some(dir) = res.get("directory").and_then(|v| v.as_str()) {
        let total = res.get("total_files").and_then(|v| v.as_u64()).unwrap_or(0);
        let detail = res
            .get("detail")
            .and_then(|v| v.as_str())
            .unwrap_or("structure");
        let mut lines = vec![format!(
            "# outline: {dir} ({total} file(s), detail={detail})"
        )];
        let files = arr(res, "files");
        if files.is_empty() {
            lines.push("  (no symbols found)".into());
            return lines.join("\n");
        }
        for entry in files {
            if entry["deleted"] == true {
                lines.push(format!("## {} (deleted)", field(entry, "file")));
                continue;
            }
            lines.push(format!(
                "## {} ({} lines)",
                entry.get("file").and_then(|v| v.as_str()).unwrap_or(""),
                entry
                    .get("total_lines")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0)
            ));
            for it in arr(entry, "items") {
                lines.extend(format_outline_item(it));
            }
        }
        if let Some(trunc) = res
            .get("truncated")
            .and_then(|v| v.as_u64())
            .filter(|&n| n > 0)
        {
            lines.push(format!("... +{trunc} more file(s) (use --all to show all)"));
        }
        return lines.join("\n");
    }
    let mut lines = vec![format!(
        "# {} ({} lines)",
        res.get("file").and_then(|v| v.as_str()).unwrap_or(""),
        res.get("total_lines").and_then(|v| v.as_u64()).unwrap_or(0)
    )];
    if let Some(items) = res.get("items").and_then(|v| v.as_array()) {
        for it in items {
            lines.extend(format_outline_item(it));
        }
        if res.get("parser_fallback").is_some() {
            lines.push("(used JavaScript fallback parser)".into());
        }
        if items.is_empty() {
            lines.push("(no symbols found)".into());
        }
    } else {
        lines.push("(no symbols found)".into());
    }
    lines.join("\n")
}

fn grouped_locs(items: &[Value], fmt: impl Fn(&str) -> String) -> Vec<String> {
    let mut by_name: IndexMap<String, Vec<Value>> = IndexMap::new();
    for item in items {
        by_name
            .entry(
                item.get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
            )
            .or_default()
            .push(item.clone());
    }
    by_name
        .into_iter()
        .map(|(n, locs)| format!("  {}: {}", fmt(&n), format_locs(&locs)))
        .collect()
}

pub fn format_find(res: &Value, limit: usize) -> String {
    format_find_with_options(res, limit, limit > 0)
}

pub fn format_find_with_options(res: &Value, limit: usize, collapse_noise: bool) -> String {
    format_find_with_filters(res, limit, collapse_noise, false, false)
}

pub fn format_find_with_filters(
    res: &Value,
    limit: usize,
    collapse_noise: bool,
    has_path_filter: bool,
    has_kind_filter: bool,
) -> String {
    let mut lines = vec![format!(
        "# find: {}",
        res.get("query").and_then(|v| v.as_str()).unwrap_or("")
    )];
    if let Some(err) = res.get("error").and_then(|v| v.as_str()) {
        lines.push(err.to_string());
        return lines.join("\n");
    }
    if let Some(note) = res.get("note").and_then(|v| v.as_str()) {
        lines.push(format!("# note: {note}"));
    }
    let header_lines = lines.len();
    if !arr(res, "routes").is_empty() {
        lines.push("[routes]".into());
        for r in arr(res, "routes") {
            let mut status = String::new();
            if r.get("mount_unresolved")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                status.push_str(" (mount unresolved)");
            }
            if let Some(order) = r.get("order").and_then(|v| v.as_i64())
                && order != 0
            {
                status.push_str(&format!(" #{order}"));
            }
            if let Some(accept) = r.get("accept").and_then(|v| v.as_str())
                && !accept.is_empty()
            {
                status.push_str(&format!(" Accept={accept}"));
            }
            if let Some(handler) = r.get("handler").and_then(|v| v.as_str()) {
                status.push_str(&format!(" ({handler})"));
            }
            if let Some(m) = r.get("match").and_then(|v| v.as_str()) {
                status.push_str(&format!(" [match: {m}]"));
            }
            lines.push(format!(
                "  {} {} -> {}:{}{status}",
                r.get("method").and_then(|v| v.as_str()).unwrap_or(""),
                r.get("path").and_then(|v| v.as_str()).unwrap_or(""),
                r.get("file").and_then(|v| v.as_str()).unwrap_or(""),
                r.get("line").and_then(|v| v.as_u64()).unwrap_or(0)
            ));
        }
    }
    if !arr(res, "fetches").is_empty() {
        lines.push("[fetches]".into());
        for f in arr(res, "fetches") {
            let mut tag = if f
                .get("origin_dynamic")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                "  (unresolved origin)".to_string()
            } else if matches!(
                f.get("via").and_then(|v| v.as_str()),
                Some("ref") | Some("path_ref")
            ) {
                "  (literal)".to_string()
            } else {
                String::new()
            };
            if let Some(missing) = f.get("unresolved_arguments").and_then(|v| v.as_array()) {
                tag = format!(
                    "  (unresolved {})",
                    missing
                        .iter()
                        .filter_map(|x| x.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
            let fn_name = f
                .get("fn")
                .and_then(|v| v.as_str())
                .map(|n| format!(" (in {n})"))
                .unwrap_or_default();
            let method = f
                .get("method")
                .and_then(|v| v.as_str())
                .map(|m| format!("{m} "))
                .unwrap_or_default();
            let raw = if f.get("via").and_then(Value::as_str) == Some("robot") {
                f.get("norm")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| f.get("raw").and_then(Value::as_str).unwrap_or(""))
            } else {
                f.get("raw").and_then(Value::as_str).unwrap_or("")
            };
            let dest = if raw.is_empty() {
                format!(
                    "{}()",
                    f.get("wrapper").and_then(|v| v.as_str()).unwrap_or("")
                )
            } else {
                raw.to_string()
            };
            lines.push(format!(
                "  {method}{dest} -> {}:{}{fn_name}{tag}",
                f.get("file").and_then(|v| v.as_str()).unwrap_or(""),
                f.get("line").and_then(|v| v.as_u64()).unwrap_or(0)
            ));
            if let Some(trace) = f.get("route_trace") {
                let status = match trace.get("status").and_then(|v| v.as_str()).unwrap_or("") {
                    "matched" => "route candidate",
                    "ambiguous" => "multiple route candidates",
                    "no_match" => "no matching local route",
                    "explicit_origin" => "request specifies an origin",
                    "unresolved_origin" => "request origin could not be resolved",
                    "unresolved_request" => "request path or method could not be resolved",
                    other => other,
                };
                lines.push(format!("    {status}"));
                for route in arr(trace, "candidates") {
                    let handler = route
                        .get("handler")
                        .and_then(|v| v.as_str())
                        .map(|h| format!(" ({h})"))
                        .unwrap_or_default();
                    let line = route
                        .get("handler_line")
                        .and_then(|v| v.as_u64())
                        .unwrap_or_else(|| route.get("line").and_then(|v| v.as_u64()).unwrap_or(0));
                    lines.push(format!(
                        "      {} {} -> {}:{}{handler} [match: {}]",
                        route.get("method").and_then(|v| v.as_str()).unwrap_or(""),
                        route.get("path").and_then(|v| v.as_str()).unwrap_or(""),
                        route.get("file").and_then(|v| v.as_str()).unwrap_or(""),
                        line,
                        route.get("match").and_then(|v| v.as_str()).unwrap_or("")
                    ));
                }
            }
        }
    }
    if !arr(res, "includes").is_empty() {
        lines.push("[template_includes]".into());
        let mut by_inc: IndexMap<String, Vec<Value>> = IndexMap::new();
        for i in arr(res, "includes") {
            by_inc
                .entry(
                    i.get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                )
                .or_default()
                .push(i.clone());
        }
        for (n, locs) in by_inc {
            lines.push(format!("  {n}: {}", format_locs(&locs)));
        }
    }
    if !arr(res, "py_path_refs").is_empty() {
        lines.push("[py_path_refs]".into());
        lines.push(format!("  {}", format_locs(arr(res, "py_path_refs"))));
    }
    let js = res.get("js").cloned().unwrap_or(Value::Null);
    if !arr(&js, "definitions").is_empty() {
        lines.push("[js_defs]".into());
        for d in arr(&js, "definitions") {
            lines.push(format!(
                "  {} -> {}:{}",
                d["name"].as_str().unwrap_or(""),
                d["file"].as_str().unwrap_or(""),
                d["line"].as_u64().unwrap_or(0)
            ));
        }
    }
    for (key, title, fmt) in [
        (
            "calls",
            "[js_calls]",
            (|n: &str| format!("{n}()")) as fn(&str) -> String,
        ),
        ("str_refs", "[js_str_refs]", |n| format!("'{n}'")),
        ("props", "[js_props]", |n| format!(".{n}")),
        ("obj_keys", "[js_obj_keys]", |n| n.to_string()),
    ] {
        if !arr(&js, key).is_empty() {
            lines.push(title.into());
            lines.extend(grouped_locs(arr(&js, key), fmt));
        }
    }
    let py = res.get("python").cloned().unwrap_or(Value::Null);
    if !arr(&py, "definitions").is_empty() {
        lines.push("[py_defs]".into());
        for d in arr(&py, "definitions") {
            lines.push(format!(
                "  {} {} -> {}:{}",
                d["kind"].as_str().unwrap_or(""),
                d["name"].as_str().unwrap_or(""),
                d["file"].as_str().unwrap_or(""),
                d["line"].as_u64().unwrap_or(0)
            ));
        }
    }
    for (key, title, fmt) in [
        (
            "calls",
            "[py_calls]",
            (|n: &str| format!("{n}()")) as fn(&str) -> String,
        ),
        ("attrs", "[py_attrs]", |n| format!(".{n}")),
        ("const_refs", "[py_const_refs]", |n| n.to_string()),
        ("dict_keys", "[py_dict_keys]", |n| format!("\"{n}\"")),
        ("imports", "[py_imports]", |n| n.to_string()),
        ("sql_refs", "[py_sql_refs]", |n| n.to_string()),
    ] {
        if !arr(&py, key).is_empty() {
            lines.push(title.into());
            lines.extend(grouped_locs(arr(&py, key), fmt));
        }
    }
    if !arr(&py, "args").is_empty() {
        lines.push("[py_args] (kw= in calls / def params)".into());
        let mut by_arg: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        for a in arr(&py, "args") {
            let label = format!(
                "{}{}",
                a["name"].as_str().unwrap_or(""),
                if a["kind"].as_str() == Some("kw") {
                    "="
                } else {
                    " (param)"
                }
            );
            by_arg.entry(label).or_default().push(a.clone());
        }
        for (n, locs) in by_arg {
            lines.push(format!("  {n}: {}", format_locs(&locs)));
        }
    }
    if !arr(&py, "strings").is_empty() {
        lines.push("[py_strings]".into());
        for st in arr(&py, "strings") {
            let mut quoted = String::from("\"");
            for character in st["name"].as_str().unwrap_or("").chars() {
                if character.is_control() || matches!(character, '"' | '\\') {
                    quoted.extend(character.escape_debug());
                } else {
                    quoted.push(character);
                }
            }
            quoted.push('"');
            lines.push(format!(
                "  {}:{}: {quoted}",
                st["file"].as_str().unwrap_or(""),
                st["line"].as_u64().unwrap_or(0)
            ));
        }
    }
    for language in ["java", "go", "rust", "robot"] {
        let symbols = res.get(language).cloned().unwrap_or(Value::Null);
        if !arr(&symbols, "definitions").is_empty() {
            lines.push(format!("[{language}_defs]"));
            let mut by_file: IndexMap<String, Vec<String>> = IndexMap::new();
            for d in arr(&symbols, "definitions") {
                by_file
                    .entry(d["file"].as_str().unwrap_or("").to_string())
                    .or_default()
                    .push(format!(
                        "{} {}:{}",
                        d["kind"].as_str().unwrap_or(""),
                        d["name"].as_str().unwrap_or(""),
                        d["line"].as_u64().unwrap_or(0)
                    ));
            }
            for (f, items) in by_file {
                lines.push(format!("  {f}: {}", items.join(", ")));
            }
        }
        for key in ["calls", "imports"] {
            if !arr(&symbols, key).is_empty() {
                lines.push(format!("[{language}_{key}]"));
                if language == "robot" && key == "calls" {
                    let mut by_name: IndexMap<String, Vec<Value>> = IndexMap::new();
                    for item in arr(&symbols, key) {
                        let name = item.get("name").and_then(Value::as_str).unwrap_or("");
                        let owner = item.get("owner").and_then(Value::as_str).unwrap_or("");
                        let label = if !owner.is_empty() {
                            let count =
                                item.get("owner_count").and_then(Value::as_u64).unwrap_or(0);
                            if count > 1 {
                                format!("{owner} (+{} more) -> {name}", count - 1)
                            } else {
                                format!("{owner} -> {name}")
                            }
                        } else {
                            format!("{name}()")
                        };
                        by_name.entry(label).or_default().push(item.clone());
                    }
                    for (label, locs) in by_name {
                        lines.push(format!("  {label}: {}", format_locs(&locs)));
                    }
                } else {
                    lines.extend(grouped_locs(arr(&symbols, key), |n| {
                        if key == "calls" {
                            format!("{n}()")
                        } else {
                            n.to_string()
                        }
                    }));
                }
            }
        }
    }
    if let Some(env) = res.get("env").and_then(|v| v.as_object())
        && !env.is_empty()
    {
        lines.push("[env]".into());
        for (k, d) in env {
            let mut parts = Vec::new();
            for (key, lbl) in [("reads", "read"), ("example", "example"), ("sh", "sh")] {
                if let Some(locs) = d.get(key).and_then(|v| v.as_array())
                    && !locs.is_empty()
                {
                    parts.push(format!("{lbl}: {}", format_locs(locs)));
                }
            }
            lines.push(format!(
                "  {k}: {}",
                if parts.is_empty() {
                    "(declared nowhere)".into()
                } else {
                    parts.join(" | ")
                }
            ));
        }
    }
    for sec in [
        "settings_uses",
        "settings_decl",
        "settings_web",
        "onclicks",
        "dom_ids",
    ] {
        if let Some(data) = res.get(sec).and_then(|v| v.as_object()) {
            if data.is_empty() {
                continue;
            }
            lines.push(format!("[{sec}]"));
            for (k, locs) in data {
                let slice = locs.as_array().map(|a| a.as_slice()).unwrap_or(&[]);
                if sec == "settings_uses" {
                    let reads = slice
                        .iter()
                        .map(|x| {
                            let base = format!(
                                "{}:{}",
                                x["file"].as_str().unwrap_or(""),
                                x["line"].as_u64().unwrap_or(0)
                            );
                            if let Some(f) = x.get("fn").and_then(|v| v.as_str()) {
                                format!("{base} (in {f})")
                            } else {
                                base
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    lines.push(format!("  {k}: {reads}"));
                } else {
                    lines.push(format!("  {k}: {}", format_locs(slice)));
                }
            }
        }
    }
    if !arr(res, "css_selectors").is_empty() {
        lines.push("[css_selectors]".into());
        lines.extend(grouped_locs(arr(res, "css_selectors"), str::to_owned));
    }
    if !arr(res, "text").is_empty() {
        lines.push("[text]".into());
        for t in arr(res, "text") {
            lines.push(format!(
                "  {}:{}: {}",
                t["file"].as_str().unwrap_or(""),
                t["line"].as_u64().unwrap_or(0),
                t["text"].as_str().unwrap_or("")
            ));
        }
    }
    let has_primary_hits = lines.len() > header_lines;
    let should_collapse = collapse_noise && has_primary_hits;
    if !arr(res, "unclassified").is_empty() {
        let total = res
            .get("unclassified_total")
            .and_then(|v| v.as_u64())
            .unwrap_or(arr(res, "unclassified").len() as u64);
        if should_collapse {
            lines.push(format!(
                "[unclassified] {total} hit(s) in comments/docstrings/HTML (--kind text or --all)"
            ));
        } else {
            lines.push("[unclassified] (other source text)".into());
            for t in arr(res, "unclassified") {
                lines.push(format!(
                    "  {}:{}: {}",
                    t["file"].as_str().unwrap_or(""),
                    t["line"].as_u64().unwrap_or(0),
                    t["text"].as_str().unwrap_or("")
                ));
            }
        }
    }
    let trunc_other = res
        .get("truncated")
        .and_then(|v| v.as_object())
        .and_then(|m| m.get("other"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    if let Some(trunc) = res.get("truncated").and_then(|v| v.as_object())
        && !trunc.is_empty()
    {
        let mut items: Vec<_> = trunc
            .iter()
            .map(|(k, v)| format!("{k} +{}", v.as_u64().unwrap_or(0)))
            .collect();
        items.sort();
        lines.push(format!(
            "# truncated: {} (rerun with --all)",
            items.join(", ")
        ));
    }
    if !arr(res, "tests").is_empty() {
        lines.push("[tests]".into());
        for t in arr(res, "tests") {
            lines.push(format!(
                "  {}:{} ({} hits)",
                t["file"].as_str().unwrap_or(""),
                t["line"].as_u64().unwrap_or(0),
                t["hits"].as_u64().unwrap_or(0)
            ));
        }
    }
    if !arr(res, "other").is_empty() {
        let other_items = arr(res, "other");
        if should_collapse {
            let file_count = other_items
                .iter()
                .map(|t| t["file"].as_str().unwrap_or(""))
                .collect::<std::collections::HashSet<_>>()
                .len();
            let plus = if trunc_other > 0 { "+" } else { "" };
            lines.push(format!(
                "[other] {}{plus} hit(s) in {file_count} doc/script/config file(s) (--kind text or --all)",
                other_items.len()
            ));
        } else {
            lines.push("[other] (docs, scripts, configs)".into());
            for t in other_items {
                lines.push(format!(
                    "  {}:{}: {}",
                    t["file"].as_str().unwrap_or(""),
                    t["line"].as_u64().unwrap_or(0),
                    t["text"].as_str().unwrap_or("")
                ));
            }
        }
    }
    let _ = limit;
    let no_matches = lines.len() == header_lines;
    if no_matches {
        lines.push("(no matches in scanned files)".into());
    }
    let filtered_out = res.get("filtered_out").and_then(|v| v.as_object());
    let has_filtered_out = filtered_out.is_some_and(|m| !m.is_empty());
    if let Some(map) = filtered_out
        && !map.is_empty()
    {
        let mut hidden: Vec<_> = map
            .iter()
            .map(|(k, v)| format!("[{k}] {}", v.as_u64().unwrap_or(0)))
            .collect();
        hidden.sort();
        lines.push(format!(
            "# hidden by --kind: {} (rerun without --kind or with --all)",
            hidden.join(", ")
        ));
    }
    if let Some(cov) = res.get("scan_coverage") {
        lines.push(format_coverage_line(Some(cov)));
    }
    let query = res.get("query").and_then(|v| v.as_str()).unwrap_or("");
    let has_trunc = res
        .get("truncated")
        .and_then(|v| v.as_object())
        .is_some_and(|m| !m.is_empty());
    let routes = arr(res, "routes");
    if has_trunc {
        if !routes.is_empty() {
            let first_path = routes[0].get("path").and_then(|v| v.as_str()).unwrap_or("");
            lines.push(format!(
                "Next: codemap-lint --trace {first_path} --direction both --depth 2 · codemap-lint --find {query} --kind route --kind caller"
            ));
        } else {
            lines.push(format!(
                "Next: codemap-lint --find {query} --kind definition --kind caller (--all includes docs/comments)"
            ));
        }
    } else if !routes.is_empty() {
        let first_path = routes[0].get("path").and_then(|v| v.as_str()).unwrap_or("");
        lines.push(format!(
            "Next: codemap-lint --trace {first_path} --direction both --depth 2"
        ));
    } else if no_matches {
        if has_filtered_out || (has_path_filter && has_kind_filter) {
            lines.push(format!(
                "Next: codemap-lint --find {query} · codemap-lint --find {query} --all"
            ));
        } else if has_path_filter {
            lines.push(format!(
                "Next: codemap-lint --find {query} (retry without --path) · codemap-lint --outline ."
            ));
        } else if has_kind_filter {
            lines.push(format!("Next: codemap-lint --find {query} --all"));
        } else {
            lines.push("Next: codemap-lint --doctor · codemap-lint --outline .".into());
        }
    }
    lines.join("\n")
}

fn field<'a>(item: &'a Value, key: &str) -> &'a str {
    item[key].as_str().unwrap_or("")
}

pub(crate) fn format_compact_outline(res: &Value) -> String {
    if res.get("error").is_some() || res.get("skipped").is_some() {
        return format_outline(res);
    }
    let files = res["files"]
        .as_array()
        .map_or_else(|| std::slice::from_ref(res), Vec::as_slice);
    let mut lines = Vec::new();
    for file in files {
        lines.push(format!("{}:", compact_outline_path(field(file, "file"))));
        if file["deleted"] == true {
            lines.push("  (deleted)".into());
        }
        lines.extend(arr(file, "items").iter().map(compact_outline_item));
        lines.extend(
            arr(file, "hooks")
                .iter()
                .filter_map(Value::as_str)
                .map(|hook| format!("  {hook}")),
        );
    }
    if files.len() > 2 && lines.len() > 80 {
        let mut summary = Vec::with_capacity(files.len() + 2);
        for file in files {
            let path = compact_outline_path(field(file, "file"));
            if file["deleted"] == true {
                summary.push(format!("{path} (deleted)"));
                continue;
            }
            let total_lines = file["total_lines"].as_u64().unwrap_or(0);
            let items = arr(file, "items");
            let mut names: Vec<String> = Vec::new();
            for item in items.iter().take(5) {
                let name = field(item, "name");
                if !name.is_empty() {
                    names.push(name.to_owned());
                }
            }
            let extra = items.len().saturating_sub(names.len());
            let mut line = format!("{path} ({total_lines} lines, {} items)", items.len());
            if !names.is_empty() {
                line.push_str(": ");
                line.push_str(&names.join(", "));
                if extra > 0 {
                    line.push_str(&format!(" (+{extra} more)"));
                }
            }
            summary.push(line);
        }
        if let Some(truncated) = res["truncated"].as_u64() {
            summary.push(format!("... +{truncated} files (--all)"));
        }
        summary.push(format!(
            "# summary: {} files (pass --outline <file> or --full for details)",
            files.len()
        ));
        return join_compact_lines(&summary);
    }
    if let Some(truncated) = res["truncated"].as_u64() {
        lines.push(format!("... +{truncated} files (--all)"));
    }
    join_compact_lines(&lines)
}

fn compact_outline_item(item: &Value) -> String {
    let kind = field(item, "kind");
    let name = field(item, "name");
    let signature = field(item, "signature");
    let route = field(item, "route");
    let mut label = if matches!(
        kind,
        "fn" | "method" | "function" | "handler" | "component" | "hook"
    ) {
        let suspend = if item["suspend"] == true {
            "suspend "
        } else {
            ""
        };
        let (modifier, signature) = signature
            .strip_prefix("async ")
            .map_or(("", signature), |sig| ("async ", sig));
        let target = format!("{suspend}{modifier}{name}{signature}");
        if route.is_empty() {
            target
        } else {
            format!("{route} -> {target}")
        }
    } else {
        let mut label = if matches!(
            kind,
            "dom" | "route" | "script" | "style" | "selector" | "at-rule"
        ) {
            name.to_owned()
        } else if let Some(short) = kind.strip_prefix("robot_") {
            format!(
                "{short} {}",
                if !signature.is_empty() {
                    signature
                } else {
                    name
                }
            )
        } else {
            format!("{kind} {name}{signature}")
        };
        if !route.is_empty() {
            label.push_str(&format!(" [{route}]"));
        }
        label
    };
    let events = arr(item, "emits");
    if !events.is_empty() {
        label.push_str(&format!(
            " [emits: {}]",
            events
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let location = field(item, "lines");
    if location.is_empty() {
        format!("  {label}")
    } else {
        format!("  {label} :{location}")
    }
}

fn compact_outline_path(path: &str) -> String {
    path.replace('\\', "\\\\")
        .replace('\r', "\\r")
        .replace('\n', "\\n")
        .replace('\t', "\\t")
}

pub(crate) fn outline_fits(text: &str, budget: usize) -> bool {
    (text.chars().count() + usize::from(!text.is_empty())) / 4 <= budget
}

fn budget_note(used: usize, budget: usize, level: u8, omitted: &str) -> String {
    format!("... [budget: {used}/{budget} tok, level: {level}{omitted}]")
}

fn with_budget_footer(mut text: String, budget: usize, level: u8, omitted: &str) -> String {
    if !text.is_empty() {
        text.push('\n');
    }
    let size = text.chars().count();
    // The printed count includes the footer, whose length depends on the count.
    let mut used = 0;
    loop {
        let footer = budget_note(used, budget, level, omitted);
        let actual = (size + footer.len() + 1) / 4;
        if actual == used {
            text.push_str(&footer);
            return text;
        }
        used = actual;
    }
}

pub(crate) fn format_budget_outline(
    res: &Value,
    compact: String,
    budget: usize,
    from_full: bool,
) -> String {
    let truncated = res["truncated"].as_u64().unwrap_or(0);
    let mut omitted = String::new();
    if truncated > 0 {
        omitted = format!(", +{truncated} files (--all)");
        if !outline_fits(
            &with_budget_footer(String::new(), budget, 2, &omitted),
            budget,
        ) {
            omitted.clear();
        }
    }
    if from_full {
        // The compact renderer already prints the omission as a separate line.
        let body = if truncated > 0 {
            compact
                .rsplit_once('\n')
                .map_or(String::new(), |(body, _)| body.to_string())
        } else {
            compact
        };
        let candidate = with_budget_footer(body, budget, 0, &omitted);
        if outline_fits(&candidate, budget) {
            return candidate;
        }
    }

    let entries = res["files"]
        .as_array()
        .map_or_else(|| std::slice::from_ref(res), Vec::as_slice);
    let mut bridges = Vec::new();
    let mut files = Vec::new();
    let mut count = 0;
    for file in entries {
        let mut rows: Vec<_> = arr(file, "items")
            .iter()
            .filter(|item| {
                matches!(field(item, "kind"), "route" | "dom" | "selector")
                    || !field(item, "route").is_empty()
                    || !arr(item, "emits").is_empty()
            })
            .map(compact_outline_item)
            .collect();
        rows.extend(
            arr(file, "hooks")
                .iter()
                .filter_map(Value::as_str)
                .map(|hook| format!("  {hook}")),
        );
        if !rows.is_empty() {
            let name = compact_outline_path(field(file, "file"));
            bridges.push(format!("{name}:"));
            count += rows.len();
            bridges.extend(rows);
            files.push(name);
        }
    }
    let candidate = with_budget_footer(join_compact_lines(&bridges), budget, 1, &omitted);
    if outline_fits(&candidate, budget) {
        return candidate;
    }

    // Reserve a newline for every emitted line, including the footer.
    let max_size = budget
        .saturating_mul(4)
        .saturating_add(3)
        .saturating_sub(budget_note(budget, budget, 2, &omitted).len() + 1);
    let mut size = 0;
    let mut kept = Vec::new();
    for line in std::iter::once(format!("{} files, {count} bridges", files.len())).chain(files) {
        let next_size = size + line.chars().count() + 1;
        if next_size > max_size {
            break;
        }
        kept.push(line);
        size = next_size;
    }
    with_budget_footer(kept.join("\n"), budget, 2, &omitted)
}

fn join_compact_lines(lines: &[String]) -> String {
    lines
        .iter()
        .map(|line| line.lines().collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join("\n")
}

fn request_bridge(file: &str) -> &'static str {
    if has_ext(file, JS_TS_EXTS) || file.ends_with(".vue") {
        "JS->API"
    } else if has_ext(file, HTML_EXTS) || has_ext(file, JSP_EXTS) {
        "HTML->API"
    } else if file.ends_with(".py") {
        "PY->API"
    } else if file.ends_with(".go") {
        "GO->API"
    } else if file.ends_with(".rs") {
        "RUST->API"
    } else if has_ext(file, JVM_EXTS) {
        "JVM->API"
    } else if has_ext(file, ROBOT_EXTS) {
        "ROBOT->API"
    } else {
        "CLIENT->API"
    }
}

fn request_label(item: &Value) -> String {
    let path = item["raw"].as_str().unwrap_or_else(|| field(item, "path"));
    let method = field(item, "method");
    if method.is_empty() {
        path.to_owned()
    } else {
        format!("{method} {path}")
    }
}

fn compact_check_errors(res: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    for (key, bridge, prefix, suffix, reason) in [
        (
            "missing_onclick_handlers",
            "DOM->JS",
            "",
            "()",
            "no handler",
        ),
        ("missing_dom_ids", "JS->DOM", "#", "", "missing ID"),
    ] {
        if let Some(items) = res[key].as_object() {
            for (name, locs) in items {
                for loc in locs.as_array().into_iter().flatten() {
                    lines.push(format!(
                        "[{bridge}] {}:{} {prefix}{name}{suffix} ({reason})",
                        field(loc, "file"),
                        loc["line"]
                    ));
                }
            }
        }
    }
    for key in [
        "unmapped_fetches",
        "method_mismatches",
        "cross_port_fetches",
    ] {
        for item in arr(res, key) {
            let reason = match key {
                "method_mismatches" => format!(
                    "allowed: {}",
                    arr(item, "allowed")
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(",")
                ),
                "cross_port_fetches" => format!("served on {}", field(item, "target_server")),
                _ => "no matching route".into(),
            };
            let file = field(item, "file");
            lines.push(format!(
                "[{}] {file}:{} {} ({reason})",
                request_bridge(file),
                item["line"],
                request_label(item)
            ));
        }
    }
    for key in arr(res, "unknown_setting_reads")
        .iter()
        .filter_map(Value::as_str)
    {
        lines.push(format!("[CODE->CONFIG] {key} (unknown setting)"));
    }
    lines.extend(
        arr(res, "doc_issues")
            .iter()
            .map(|item| format!("[DOC] {}", format_doc_issue(item))),
    );
    lines
}

fn format_doc_issue(item: &Value) -> String {
    format!(
        "{}:{} `{}` (missing {})",
        field(item, "file"),
        item["line"],
        field(item, "token"),
        field(item, "kind")
    )
}

fn compact_strict_info(res: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    for (key, bridge, reason) in [
        ("unresolved_routes", "API", "unresolved route"),
        ("duplicate_routes", "API", "duplicate route"),
        ("unresolved_api_origins", "CLIENT->API", "unresolved origin"),
        (
            "unresolved_api_wrappers",
            "CLIENT->API",
            "unresolved request arguments",
        ),
        ("proxied_fetches", "CLIENT->API", "proxied request"),
        ("external_api_requests", "CLIENT->API", "external request"),
        ("unused_settings", "CODE->CONFIG", "unused setting"),
        ("unused_window_handlers", "DOM->JS", "unused handler"),
        ("unused_env_example", "CODE->ENV", "unused declaration"),
        (
            "undeclared_env_reads",
            "CODE->ENV",
            "undeclared environment variable",
        ),
        ("suspected_setting_typos", "CODE->CONFIG", "possible typo"),
        ("duplicate_helpers", "HELPER", "duplicate helper"),
    ] {
        if let Some(items) = res[key].as_object() {
            for (name, locs) in items {
                let where_at = format_locs(locs.as_array().map_or(&[], Vec::as_slice));
                lines.push(format!("[{bridge}] {where_at} {name} ({reason})"));
            }
        }
        for item in arr(res, key) {
            if let Some(name) = item.as_str() {
                lines.push(format!("[{bridge}] {name} ({reason})"));
            } else {
                let locs = item["locations"]
                    .as_array()
                    .map_or_else(|| std::slice::from_ref(item), Vec::as_slice);
                let where_at = format_locs(locs);
                let name = item["wrapper"]
                    .as_str()
                    .or_else(|| item["fn"].as_str())
                    .map_or_else(|| request_label(item), str::to_owned);
                lines.push(format!("[{bridge}] {where_at} {name} ({reason})"));
            }
        }
    }
    lines
}

pub(crate) fn format_compact_check(
    res: &Value,
    files_scanned: usize,
    elapsed_ms: u128,
    strict: bool,
    errors_only: bool,
) -> String {
    if res.get("skipped").is_some() {
        if res.get("skipped").and_then(|v| v.as_str()) == Some("scan_blocked") {
            return res
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("SKIPPED (scan blocked)")
                .to_string();
        }
        return format!("SKIPPED ({elapsed_ms}ms, multi-repo root; use --root <repo>)");
    }
    let errors = compact_check_errors(res);
    let info = if strict && !errors_only {
        compact_strict_info(res)
    } else {
        Vec::new()
    };
    let count = errors.len() + info.len();
    let coverage = if res.get("scan_coverage").is_some() && !errors_only {
        ", partial scan"
    } else {
        ""
    };
    if count == 0 {
        return format!("OK ({files_scanned} files, 0 issues, {elapsed_ms}ms{coverage})");
    }
    let plural = if count == 1 { "" } else { "s" };
    let mut lines = vec![format!(
        "FAIL ({count} issue{plural}, {elapsed_ms}ms{coverage})"
    )];
    lines.extend(errors);
    lines.extend(info);
    join_compact_lines(&lines)
}

pub fn format_check(res: &Value, info_limit: usize) -> String {
    let mut res = res.clone();
    let mut omitted = Vec::new();
    if info_limit > 0
        && let Some(obj) = res.as_object_mut()
    {
        for key in INFO_KEYS {
            if *key == "nested_git_repos" {
                continue;
            }
            if let Some(items) = obj.get(*key).cloned() {
                match items {
                    Value::Array(arr) if arr.len() > info_limit => {
                        omitted.push(format!("{key} +{}", arr.len() - info_limit));
                        obj.insert(
                            (*key).to_string(),
                            Value::Array(arr.into_iter().take(info_limit).collect()),
                        );
                    }
                    Value::Object(map) if map.len() > info_limit => {
                        omitted.push(format!("{key} +{}", map.len() - info_limit));
                        obj.insert(
                            (*key).to_string(),
                            Value::Object(map.into_iter().take(info_limit).collect()),
                        );
                    }
                    _ => {}
                }
            }
        }
    }
    let mut lines = Vec::new();
    if let Some(items) = res.get("unknown_setting_reads").and_then(|v| v.as_array())
        && !items.is_empty()
    {
        lines.push(format!(
            "unknown_setting_reads: {}",
            items
                .iter()
                .filter_map(|v| v.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !arr(&res, "unmapped_fetches").is_empty() {
        lines.push("unmapped_fetches:".into());
        for f in arr(&res, "unmapped_fetches") {
            let hint = if f["raw"].as_str().unwrap_or("").starts_with("${") {
                "  [hint: use explicit literal '/api/...' strings instead of dynamic prefix]"
            } else {
                ""
            };
            lines.push(format!(
                "  {} -> {}:{}{hint}",
                f["raw"].as_str().unwrap_or(""),
                f["file"].as_str().unwrap_or(""),
                f["line"].as_u64().unwrap_or(0)
            ));
        }
    }
    if !arr(&res, "method_mismatches").is_empty() {
        lines.push("method_mismatches:".into());
        for f in arr(&res, "method_mismatches") {
            let allowed = f
                .get("allowed")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str())
                        .collect::<Vec<_>>()
                        .join(",")
                })
                .unwrap_or_default();
            lines.push(format!(
                "  {} {} (allowed: {allowed}) -> {}:{}",
                f["method"].as_str().unwrap_or(""),
                f["raw"].as_str().unwrap_or(""),
                f["file"].as_str().unwrap_or(""),
                f["line"].as_u64().unwrap_or(0)
            ));
        }
    }
    if !arr(&res, "cross_port_fetches").is_empty() {
        lines.push("cross_port_fetches:".into());
        for f in arr(&res, "cross_port_fetches") {
            lines.push(format!(
                "  {} (served only on {}) -> {}:{}",
                f["raw"].as_str().unwrap_or(""),
                f["target_server"].as_str().unwrap_or(""),
                f["file"].as_str().unwrap_or(""),
                f["line"].as_u64().unwrap_or(0)
            ));
        }
    }
    if let Some(map) = res
        .get("missing_onclick_handlers")
        .and_then(|v| v.as_object())
        && !map.is_empty()
    {
        lines.push("missing_onclick_handlers:".into());
        for (fn_name, locs) in map {
            lines.push(format!(
                "  {fn_name}: {}",
                format_locs(locs.as_array().map(|a| a.as_slice()).unwrap_or(&[]))
            ));
        }
    }
    if let Some(map) = res.get("missing_dom_ids").and_then(|v| v.as_object())
        && !map.is_empty()
    {
        lines.push("missing_dom_ids:".into());
        for (el, locs) in map {
            lines.push(format!(
                "  #{el}: {}",
                format_locs(locs.as_array().map(|a| a.as_slice()).unwrap_or(&[]))
            ));
        }
    }
    if !arr(&res, "doc_issues").is_empty() {
        lines.push("doc_issues:".into());
        lines.extend(
            arr(&res, "doc_issues")
                .iter()
                .map(|item| format!("  {}", format_doc_issue(item))),
        );
    }
    let skipped = res.get("skipped").and_then(|v| v.as_str());
    if skipped.is_some() && lines.is_empty() {
        lines.push("SKIPPED (multi-repo parent root; rerun with --root <repo>)".into());
    } else if lines.is_empty() {
        lines.push("OK (0 wiring issues)".into());
    }
    if skipped.is_none()
        && let Some(coverage) = res.get("coverage")
    {
        let route_paths = coverage
            .get("route_paths")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let checked = coverage
            .get("checked_requests")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let matched = coverage
            .get("matched_paths")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let unresolved = coverage
            .get("unresolved_origins")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let wrappers = coverage
            .get("unresolved_wrapper_calls")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        if route_paths + checked + matched + unresolved + wrappers > 0 {
            let wrapper_info = if wrappers > 0 {
                format!(", {wrappers} wrapper calls with unresolved arguments")
            } else {
                String::new()
            };
            lines.push(format!("API coverage: {route_paths} route paths, {matched}/{checked} requests matched by path, {unresolved} unresolved origins{wrapper_info}"));
        } else {
            lines.push("API coverage: no routes or requests detected".into());
        }
    }
    if !arr(&res, "unresolved_routes").is_empty() {
        lines.push("info unresolved_routes:".into());
        for route in arr(&res, "unresolved_routes") {
            let expressions = route
                .get("expressions")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            lines.push(format!(
                "  {} -> {}:{} ({expressions})",
                route["fn"].as_str().unwrap_or(""),
                route["file"].as_str().unwrap_or(""),
                route["line"].as_u64().unwrap_or(0)
            ));
        }
    }
    if !arr(&res, "duplicate_routes").is_empty() {
        lines.push("info duplicate_routes:".into());
        for dup in arr(&res, "duplicate_routes") {
            let svc = dup
                .get("service")
                .and_then(|v| v.as_str())
                .map(|s| format!(" [{s}]"))
                .unwrap_or_default();
            lines.push(format!(
                "  {} {}{svc}: {}",
                dup["method"].as_str().unwrap_or(""),
                dup["path"].as_str().unwrap_or(""),
                format_locs(
                    dup.get("locations")
                        .and_then(|v| v.as_array())
                        .map(|a| a.as_slice())
                        .unwrap_or(&[])
                )
            ));
        }
    }
    if !arr(&res, "unresolved_api_origins").is_empty() {
        lines.push("info unresolved_api_origins:".into());
        for f in arr(&res, "unresolved_api_origins") {
            let reason = f
                .get("reason")
                .and_then(|v| v.as_str())
                .map(|r| format!(" ({r})"))
                .unwrap_or_default();
            lines.push(format!(
                "  {} -> {}:{}{reason}",
                f["norm"].as_str().unwrap_or(""),
                f["file"].as_str().unwrap_or(""),
                f["line"].as_u64().unwrap_or(0)
            ));
        }
    }
    if !arr(&res, "unresolved_api_wrappers").is_empty() {
        lines.push("info unresolved_api_wrappers:".into());
        for f in arr(&res, "unresolved_api_wrappers") {
            let missing = f
                .get("unresolved_arguments")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            let reason = f
                .get("reason")
                .and_then(|v| v.as_str())
                .map(|r| format!(" ({r})"))
                .unwrap_or_default();
            lines.push(format!(
                "  {}() unresolved {missing} -> {}:{}{reason}",
                f["wrapper"].as_str().unwrap_or(""),
                f["file"].as_str().unwrap_or(""),
                f["line"].as_u64().unwrap_or(0)
            ));
        }
    }
    if !arr(&res, "proxied_fetches").is_empty() {
        lines.push("info proxied_fetches:".into());
        for f in arr(&res, "proxied_fetches") {
            lines.push(format!(
                "  {} -> {}:{}",
                f["raw"].as_str().unwrap_or(""),
                f["file"].as_str().unwrap_or(""),
                f["line"].as_u64().unwrap_or(0)
            ));
        }
    }
    if !arr(&res, "external_api_requests").is_empty() {
        lines.push("info external_api_requests:".into());
        let mut groups: IndexMap<String, IndexMap<(String, String), Vec<Value>>> = IndexMap::new();
        for call in arr(&res, "external_api_requests") {
            let target = call
                .get("target_service")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let method = call
                .get("method")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let norm = call
                .get("norm")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            groups
                .entry(target)
                .or_default()
                .entry((method, norm))
                .or_default()
                .push(call.clone());
        }
        for (target, signatures) in groups {
            lines.push(format!("  {target}"));
            for ((method, path), locs) in signatures {
                let signature = if method.is_empty() {
                    path
                } else {
                    format!("{method} {path}")
                };
                lines.push(format!("    {signature}: {}", format_locs(&locs)));
            }
        }
    }
    for key in [
        "unused_settings",
        "unused_window_handlers",
        "unused_env_example",
        "undeclared_env_reads",
    ] {
        if let Some(items) = res
            .get(key)
            .and_then(|v| if v.is_array() { v.as_array() } else { None })
        {
            if !items.is_empty() {
                lines.push(format!(
                    "info {key}: {}",
                    items
                        .iter()
                        .filter_map(|v| v.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        } else if let Some(map) = res.get(key).and_then(|v| v.as_object())
            && !map.is_empty()
        {
            lines.push(format!(
                "info {key}: {}",
                map.keys().cloned().collect::<Vec<_>>().join(", ")
            ));
        }
    }
    if let Some(map) = res
        .get("suspected_setting_typos")
        .and_then(|v| v.as_object())
        && !map.is_empty()
    {
        lines.push("info suspected_setting_typos:".into());
        for (k, locs) in map {
            lines.push(format!(
                "  {k}: {}",
                format_locs(locs.as_array().map(|a| a.as_slice()).unwrap_or(&[]))
            ));
        }
    }
    if let Some(map) = res.get("duplicate_helpers").and_then(|v| v.as_object())
        && !map.is_empty()
    {
        lines.push("info duplicate_helpers (reuse canonical shared helper):".into());
        for (name, locs) in map {
            let slice = locs.as_array().map(|a| a.as_slice()).unwrap_or(&[]);
            let canon = slice
                .first()
                .and_then(|x| x.get("canonical"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            lines.push(format!("  {name} (use {canon}): {}", format_locs(slice)));
        }
    }
    if let Some(repos) = res.get("nested_git_repos").and_then(|v| v.as_array())
        && !repos.is_empty()
    {
        let names: Vec<_> = repos.iter().filter_map(|v| v.as_str()).collect();
        let shown = if names.len() > 5 {
            format!("{}, ... (+{} more)", names[..5].join(", "), names.len() - 5)
        } else {
            names.join(", ")
        };
        lines.push(format!("info nested_git_repos: root has no .git/.codemap.toml but contains {} git repos ({shown}); rerun with --root <repo>", names.len()));
    }
    if !arr(&res, "diagnostics").is_empty() {
        lines.push("diagnostics:".into());
        for diag in arr(&res, "diagnostics") {
            let line_part = diag
                .get("line")
                .and_then(|v| v.as_u64())
                .filter(|n| *n > 0)
                .map(|n| format!(":{n}"))
                .unwrap_or_default();
            let loc = diag
                .get("file")
                .and_then(|v| v.as_str())
                .map(|f| format!(" ({f}{line_part})"))
                .unwrap_or_default();
            lines.push(format!(
                "  [{}] {}{loc}: {}",
                diag["severity"].as_str().unwrap_or(""),
                diag["code"].as_str().unwrap_or(""),
                diag["message"].as_str().unwrap_or("")
            ));
        }
    }
    if !arr(&res, "hotspots").is_empty() {
        lines.push("git_hotspots (90d):".into());
        for item in arr(&res, "hotspots") {
            lines.push(format!(
                "  {:>4}  {}",
                item["commits"].as_u64().unwrap_or(0),
                item["file"].as_str().unwrap_or("")
            ));
        }
    }
    if !omitted.is_empty() {
        lines.push(format!(
            "# info omitted: {} (rerun with --all for details)",
            omitted.join(", ")
        ));
    }
    let has_cov_meta = res.get("coverage").is_some() || res.get("scan_coverage").is_some();
    if has_cov_meta {
        let scan_cov = res.get("scan_coverage");
        if scan_cov.is_some() {
            lines.push(format_coverage_line(scan_cov));
        } else if skipped.is_some() {
            lines.push("Coverage: unavailable (nested_git_repos)".into());
        } else {
            lines.push("Coverage: complete".into());
        }
        let unmapped = arr(&res, "unmapped_fetches");
        let mismatches = arr(&res, "method_mismatches");
        if skipped.is_some() {
            lines.push("Next: codemap-lint --root <repo> --check".into());
        } else if !unmapped.is_empty() || !mismatches.is_empty() {
            let first = unmapped.first().or_else(|| mismatches.first());
            let target_p = first
                .and_then(|f| f.get("norm").or_else(|| f.get("raw")))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            lines.push(format!("Next: codemap-lint --find {target_p} · codemap-lint --trace {target_p} --direction both --depth 2"));
        } else if !omitted.is_empty() {
            lines.push("Next: codemap-lint --check --all · codemap-lint --diff".into());
        } else if scan_cov
            .and_then(|c| c.get("status"))
            .and_then(|v| v.as_str())
            == Some("partial")
        {
            lines.push("Next: codemap-lint --doctor · codemap-lint --diff".into());
        } else {
            lines.push("Next: codemap-lint --diff · codemap-lint --find <symbol>".into());
        }
    }
    lines.join("\n")
}

pub fn format_coverage_line(scan_coverage: Option<&Value>) -> String {
    let Some(cov) = scan_coverage else {
        return "Coverage: complete".into();
    };
    match cov
        .get("status")
        .and_then(|v| v.as_str())
        .unwrap_or("complete")
    {
        "unavailable" => {
            let reason = cov
                .get("reason")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown");
            format!("Coverage: unavailable ({reason})")
        }
        "partial" => {
            let details: Vec<String> = arr(cov, "gaps")
                .iter()
                .filter_map(|g| {
                    g.get("detail")
                        .or_else(|| g.get("code"))
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string())
                })
                .collect();
            if details.is_empty() {
                "Coverage: partial".into()
            } else {
                format!("Coverage: partial ({})", details.join("; "))
            }
        }
        _ => "Coverage: complete".into(),
    }
}

pub fn format_diff(res: &Value) -> String {
    if let Some(err) = res.get("error").and_then(|v| v.as_str()) {
        let cov = res.get("scan_coverage");
        let cov_line = match cov {
            Some(c) => format_coverage_line(Some(c)),
            None => "Coverage: unavailable (error)".into(),
        };
        return format!("# diff: {err}\n{cov_line}");
    }
    let changed_files = arr(res, "changed_files");
    let git_ref = res.get("ref").and_then(|v| v.as_str()).unwrap_or("HEAD");
    let mut lines = vec![format!(
        "# diff: {} changed file(s) (vs {git_ref})",
        changed_files.len()
    )];
    if !changed_files.is_empty() {
        lines.push("[changed_files]".into());
        for entry in changed_files {
            let status = entry["status"].as_str().unwrap_or("");
            let file = entry["file"].as_str().unwrap_or("");
            if let Some(old) = entry.get("old_file").and_then(|v| v.as_str()) {
                lines.push(format!("  {status} {old} -> {file}"));
            } else {
                lines.push(format!("  {status} {file}"));
            }
        }
    }
    let routes = arr(res, "routes_in_changed");
    if !routes.is_empty() {
        lines.push("[routes_in_changed]".into());
        for r in routes {
            let handler = r
                .get("handler")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|h| format!(" ({h})"))
                .unwrap_or_default();
            lines.push(format!(
                "  {} {} -> {}:{}{handler}",
                r["method"].as_str().unwrap_or(""),
                r["path"].as_str().unwrap_or(""),
                r["file"].as_str().unwrap_or(""),
                r["line"].as_u64().unwrap_or(0)
            ));
        }
    }
    let callers = arr(res, "impacted_callers");
    if !callers.is_empty() {
        lines.push("[impacted_callers]".into());
        for c in callers {
            let scope = if c["in_changed_file"].as_bool().unwrap_or(false) {
                "changed"
            } else {
                "external"
            };
            let m = c
                .get("method")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| format!("{s} "))
                .unwrap_or_default();
            lines.push(format!(
                "  {m}{} -> {}:{} ({scope})",
                c["path"].as_str().unwrap_or(""),
                c["file"].as_str().unwrap_or(""),
                c["line"].as_u64().unwrap_or(0)
            ));
        }
    }
    let own_calls = arr(res, "calls_in_changed");
    if !own_calls.is_empty() {
        lines.push("[calls_in_changed]".into());
        for c in own_calls {
            let m = c
                .get("method")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| format!("{s} "))
                .unwrap_or_default();
            let status = c["status"].as_str().unwrap_or("");
            let targets = arr(c, "targets");
            let badge = if status == "matched" && !targets.is_empty() {
                format!(
                    "matched -> {}:{}",
                    targets[0]["file"].as_str().unwrap_or(""),
                    targets[0]["line"].as_u64().unwrap_or(0)
                )
            } else {
                status.to_string()
            };
            let path_s = c["path"].as_str().unwrap_or("");
            let dest = if !path_s.is_empty() {
                path_s.to_string()
            } else if let Some(raw) = c
                .get("raw")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            {
                raw.to_string()
            } else if let Some(w) = c
                .get("wrapper")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            {
                format!("{w}()")
            } else {
                "<unresolved>".to_string()
            };
            lines.push(format!(
                "  {m}{dest} -> {}:{} [{badge}]",
                c["file"].as_str().unwrap_or(""),
                c["line"].as_u64().unwrap_or(0)
            ));
        }
    }
    let cg = arr(res, "call_graph_impact");
    if !cg.is_empty() {
        lines.push("[call_graph_impact]".into());
        for item in cg {
            let deps: Vec<&str> = arr(item, "external_dependents")
                .iter()
                .filter_map(|v| v.as_str())
                .collect();
            let hub_tag = if item["hub"].as_bool().unwrap_or(false) {
                " [HUB: threshold 3+]"
            } else {
                ""
            };
            let preview = if deps.is_empty() {
                String::new()
            } else if deps.len() > 5 {
                format!(
                    " -> {}, ... (+{} more)",
                    deps[..5].join(", "),
                    deps.len() - 5
                )
            } else {
                format!(" -> {}", deps.join(", "))
            };
            lines.push(format!(
                "  {}: {} external dependent(s){hub_tag}{preview}",
                item["file"].as_str().unwrap_or(""),
                deps.len()
            ));
            for caller in arr(item, "callers").iter().take(5) {
                lines.push(format!(
                    "    d={} {} ({}:{}) --[{}]--> {}",
                    caller["depth"].as_u64().unwrap_or(0),
                    caller["caller"].as_str().unwrap_or(""),
                    caller["file"].as_str().unwrap_or(""),
                    caller["line"].as_u64().unwrap_or(0),
                    caller["edge"].as_str().unwrap_or(""),
                    caller["target"].as_str().unwrap_or("")
                ));
            }
        }
    }
    let sql_items = arr(res, "sql_in_changed");
    if !sql_items.is_empty() {
        lines.push("[sql_in_changed]".into());
        for item in sql_items {
            let line = item["line"].as_u64().unwrap_or(0);
            let end_line = item["end_line"].as_u64().unwrap_or(line);
            let loc = if end_line > line {
                format!("{}:{line}-{end_line}", item["file"].as_str().unwrap_or(""))
            } else {
                format!("{}:{line}", item["file"].as_str().unwrap_or(""))
            };
            let dynamic = if item["dynamic"].as_bool().unwrap_or(false) {
                " [dynamic]"
            } else {
                ""
            };
            lines.push(format!(
                "  [{}|{}] {loc}{dynamic}",
                item["kind"].as_str().unwrap_or(""),
                item["lang"].as_str().unwrap_or("")
            ));
        }
    }
    if let Some(errs) = res.get("wiring_errors").and_then(|v| v.as_object())
        && !errs.is_empty()
    {
        lines.push("[wiring_errors]".into());
        for f in arr(&Value::Object(errs.clone()), "unmapped_fetches") {
            lines.push(format!(
                "  unmapped_fetch: {} -> {}:{}",
                f["raw"].as_str().unwrap_or(""),
                f["file"].as_str().unwrap_or(""),
                f["line"].as_u64().unwrap_or(0)
            ));
        }
        for f in arr(&Value::Object(errs.clone()), "method_mismatches") {
            let allowed = arr(f, "allowed")
                .iter()
                .filter_map(|v| v.as_str())
                .collect::<Vec<_>>()
                .join(",");
            lines.push(format!(
                "  method_mismatch: {} {} (allowed: {allowed}) -> {}:{}",
                f["method"].as_str().unwrap_or(""),
                f["raw"].as_str().unwrap_or(""),
                f["file"].as_str().unwrap_or(""),
                f["line"].as_u64().unwrap_or(0)
            ));
        }
        for f in arr(&Value::Object(errs.clone()), "cross_port_fetches") {
            lines.push(format!(
                "  cross_port_fetch: {} (served only on {}) -> {}:{}",
                f["raw"].as_str().unwrap_or(""),
                f["target_server"].as_str().unwrap_or(""),
                f["file"].as_str().unwrap_or(""),
                f["line"].as_u64().unwrap_or(0)
            ));
        }
        if let Some(map) = errs
            .get("missing_onclick_handlers")
            .and_then(|v| v.as_object())
        {
            for (fn_name, locs) in map {
                lines.push(format!(
                    "  missing_onclick_handler: {fn_name}: {}",
                    format_locs(locs.as_array().map(|a| a.as_slice()).unwrap_or(&[]))
                ));
            }
        }
        if let Some(map) = errs.get("missing_dom_ids").and_then(|v| v.as_object()) {
            for (el, locs) in map {
                lines.push(format!(
                    "  missing_dom_id: #{el}: {}",
                    format_locs(locs.as_array().map(|a| a.as_slice()).unwrap_or(&[]))
                ));
            }
        }
    }
    if let Some(trunc) = res.get("truncated").and_then(|v| v.as_object())
        && !trunc.is_empty()
    {
        let mut items: Vec<_> = trunc
            .iter()
            .map(|(k, v)| format!("{k} +{}", v.as_u64().unwrap_or(0)))
            .collect();
        items.sort();
        lines.push(format!(
            "# truncated: {} (rerun with --all)",
            items.join(", ")
        ));
    }
    lines.push(format_coverage_line(res.get("scan_coverage")));
    if !routes.is_empty() {
        let first_path = routes[0]["path"].as_str().unwrap_or("");
        lines.push(format!("Next: codemap-lint --trace {first_path} --direction both --depth 2 · codemap-lint --check"));
    } else if let Some(first_file) = changed_files
        .iter()
        .find(|e| e["status"].as_str() != Some("D"))
        .and_then(|e| e["file"].as_str())
    {
        lines.push(format!(
            "Next: codemap-lint --outline {first_file} · codemap-lint --check"
        ));
    } else {
        lines.push("Next: codemap-lint --check · codemap-lint --diff HEAD~1".into());
    }
    lines.join("\n")
}

pub fn format_pr_summary(res: &Value) -> String {
    if let Some(err) = res.get("error").and_then(Value::as_str) {
        return format!("## codemap-lint PR Summary\n\nError: {err}");
    }
    let changed = arr(res, "changed_files");
    let routes = arr(res, "routes_in_changed");
    let err_count = res
        .get("wiring_error_count")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let mut lines = vec![
        "## codemap-lint PR Summary".to_string(),
        String::new(),
        format!(
            "- **Changed files:** {} | **Impacted routes:** {} | **Wiring errors:** {}",
            changed.len(),
            routes.len(),
            err_count
        ),
        String::new(),
        "### Impacted Routes".to_string(),
    ];
    if routes.is_empty() {
        lines.push("None detected.".to_string());
    } else {
        lines.push("| Method | Path | Location | Handler |".to_string());
        lines.push("| --- | --- | --- | --- |".to_string());
        for r in routes {
            let method = r["method"].as_str().unwrap_or("");
            let path = r["path"].as_str().unwrap_or("");
            let loc = format!(
                "{}:{}",
                r["file"].as_str().unwrap_or(""),
                r["line"].as_u64().unwrap_or(0)
            );
            let handler = r["handler"].as_str().unwrap_or("-");
            lines.push(format!("| `{method}` | `{path}` | `{loc}` | `{handler}` |"));
        }
    }
    lines.push(String::new());
    lines.push("### Wiring Errors".to_string());
    let mut err_lines = Vec::new();
    if let Some(errs) = res.get("wiring_errors").and_then(Value::as_object) {
        for f in arr(&Value::Object(errs.clone()), "unmapped_fetches") {
            err_lines.push(format!(
                "- **Unmapped request:** `{}` at `{}:{}`",
                f["raw"].as_str().unwrap_or(""),
                f["file"].as_str().unwrap_or(""),
                f["line"].as_u64().unwrap_or(0)
            ));
        }
        for f in arr(&Value::Object(errs.clone()), "method_mismatches") {
            let allowed = arr(f, "allowed")
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            err_lines.push(format!(
                "- **Method mismatch:** `{} {}` (allowed: `{allowed}`) at `{}:{}`",
                f["method"].as_str().unwrap_or(""),
                f["raw"].as_str().unwrap_or(""),
                f["file"].as_str().unwrap_or(""),
                f["line"].as_u64().unwrap_or(0)
            ));
        }
        for f in arr(&Value::Object(errs.clone()), "cross_port_fetches") {
            err_lines.push(format!(
                "- **Cross-service request:** `{}` (served on `{}`) at `{}:{}`",
                f["raw"].as_str().unwrap_or(""),
                f["target_server"].as_str().unwrap_or(""),
                f["file"].as_str().unwrap_or(""),
                f["line"].as_u64().unwrap_or(0)
            ));
        }
        if let Some(map) = errs
            .get("missing_onclick_handlers")
            .and_then(Value::as_object)
        {
            for (name, locs) in map {
                err_lines.push(format!(
                    "- **Missing handler:** `{name}` at `{}`",
                    format_locs(locs.as_array().map(Vec::as_slice).unwrap_or(&[]))
                ));
            }
        }
        if let Some(map) = errs.get("missing_dom_ids").and_then(Value::as_object) {
            for (el, locs) in map {
                err_lines.push(format!(
                    "- **Missing DOM ID:** `#{el}` at `{}`",
                    format_locs(locs.as_array().map(Vec::as_slice).unwrap_or(&[]))
                ));
            }
        }
    }
    if err_lines.is_empty() {
        lines.push("None detected.".to_string());
    } else {
        lines.extend(err_lines);
    }
    let unprotected = arr(res, "unprotected_route_warnings");
    if !unprotected.is_empty() {
        lines.push(String::new());
        lines.push("### Unprotected Mutating Routes (Heuristic)".to_string());
        lines.push("| Method | Path | Location | Handler | Note |".to_string());
        lines.push("| --- | --- | --- | --- | --- |".to_string());
        for w in unprotected {
            let method = w["method"].as_str().unwrap_or("");
            let path = w["path"].as_str().unwrap_or("");
            let loc = format!(
                "{}:{}",
                w["file"].as_str().unwrap_or(""),
                w["line"].as_u64().unwrap_or(0)
            );
            let handler = w["handler"].as_str().unwrap_or("-");
            let reason = w["reason"].as_str().unwrap_or("");
            lines.push(format!(
                "| `{method}` | `{path}` | `{loc}` | `{handler}` | {reason} |"
            ));
        }
    }
    lines.push(String::new());
    lines.push(format_coverage_line(res.get("scan_coverage")));
    lines.join("\n")
}

pub fn format_doctor(res: &Value) -> String {
    if let Some(error) = res.get("error").and_then(|v| v.as_str()) {
        return error.to_string();
    }
    let files = res.get("files").cloned().unwrap_or(Value::Null);
    let mut lines = vec![
        format!(
            "codemap-lint {} (Rust)",
            res.get("version").and_then(|v| v.as_str()).unwrap_or("")
        ),
        format!(
            "root: {}",
            res.get("root").and_then(|v| v.as_str()).unwrap_or("")
        ),
        format!(
            "config: {} (limit={}, max_file_bytes={})",
            res.pointer("/config/source")
                .and_then(|v| v.as_str())
                .unwrap_or("defaults"),
            res.pointer("/config/output_limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
            res.pointer("/config/max_file_bytes")
                .and_then(|v| v.as_u64())
                .unwrap_or(0)
        ),
    ];
    let nonzero = files
        .as_object()
        .map(|o| {
            o.iter()
                .filter(|(k, v)| *k != "total" && v.as_u64().unwrap_or(0) > 0)
                .map(|(k, v)| format!("{k}={}", v.as_u64().unwrap_or(0)))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    lines.push(format!(
        "files: total={}{}",
        files.get("total").and_then(|v| v.as_u64()).unwrap_or(0),
        if nonzero.is_empty() {
            String::new()
        } else {
            format!(" ({nonzero})")
        }
    ));
    let frameworks = res
        .get("detected_frameworks")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    lines.push(format!(
        "frameworks: {}",
        if frameworks.is_empty() {
            "(none detected)"
        } else {
            &frameworks
        }
    ));
    if let Some(pc) = res.get("parse_cache").and_then(|v| v.as_object()) {
        if pc.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false) {
            lines.push(format!(
                "parse_cache: enabled ({} entries) -> {}",
                pc.get("entries").and_then(|v| v.as_u64()).unwrap_or(0),
                pc.get("path").and_then(|v| v.as_str()).unwrap_or("")
            ));
        } else {
            lines.push("parse_cache: disabled".into());
        }
    }
    let oversized = arr(res, "skipped_oversized");
    if !oversized.is_empty() {
        let names: Vec<&str> = oversized
            .iter()
            .take(10)
            .filter_map(|v| v.as_str())
            .collect();
        lines.push(format!(
            "skipped_oversized ({}): {}",
            oversized.len(),
            names.join(", ")
        ));
    }
    let hints = arr(res, "version_hints");
    if !hints.is_empty() {
        lines.push("version_hints:".into());
        for hint in hints {
            lines.push(format!(
                "  [{}] {}: {}",
                hint["severity"].as_str().unwrap_or("warning"),
                hint["manifest"].as_str().unwrap_or(""),
                hint["message"].as_str().unwrap_or("")
            ));
        }
    }
    let diags = arr(res, "diagnostics");
    if !diags.is_empty() {
        lines.push("diagnostics:".into());
        for diag in diags {
            let line_part = diag
                .get("line")
                .and_then(|v| v.as_u64())
                .filter(|n| *n > 0)
                .map(|n| format!(":{n}"))
                .unwrap_or_default();
            let loc = diag
                .get("file")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|f| format!(" ({f}{line_part})"))
                .unwrap_or_default();
            lines.push(format!(
                "  [{}] {}{loc}: {}",
                diag["severity"].as_str().unwrap_or(""),
                diag["code"].as_str().unwrap_or(""),
                diag["message"].as_str().unwrap_or("")
            ));
        }
    }
    lines.push(format_coverage_line(res.get("scan_coverage")));
    lines.join("\n")
}

#[allow(dead_code)]
pub fn format_trace(res: &Value) -> String {
    format_trace_with_depth(res, 4)
}

pub fn format_trace_with_depth(res: &Value, default_depth: usize) -> String {
    if let Some(err) = res.get("error").and_then(|v| v.as_str()) {
        return format!("trace: {err}");
    }
    if res.get("path").is_some() {
        let start = res["start"].as_str().unwrap_or("");
        if !res.get("found").and_then(|v| v.as_bool()).unwrap_or(false) {
            let mut lines = vec![format!(
                "No path found from {start} to {}",
                res["to"].as_str().unwrap_or("")
            )];
            if let Some(cov) = res.get("scan_coverage") {
                lines.push(format_coverage_line(Some(cov)));
            }
            let base_depth = res
                .get("max_depth")
                .and_then(|v| v.as_u64())
                .unwrap_or(default_depth as u64);
            let next_depth = base_depth + 2;
            lines.push(format!(
                "Next: codemap-lint --trace {start} --direction both --depth {next_depth}"
            ));
            return lines.join("\n");
        }
        let path = arr(res, "path");
        let mut lines = vec![format!(
            "# trace path: {start} -> {} ({} hops)",
            res["to"].as_str().unwrap_or(""),
            path.len()
        )];
        for (idx, edge) in path.iter().enumerate() {
            let where_ = match (
                edge.get("file").and_then(|v| v.as_str()),
                edge.get("line").and_then(|v| v.as_u64()),
            ) {
                (Some(f), Some(l)) => format!(" ({f}:{l})"),
                _ => String::new(),
            };
            lines.push(format!(
                "  {}. {} --[{}]--> {}{where_}",
                idx + 1,
                edge["from"].as_str().unwrap_or(""),
                edge["kind"].as_str().unwrap_or(""),
                edge["to"].as_str().unwrap_or("")
            ));
        }
        if let Some(cov) = res.get("scan_coverage") {
            lines.push(format_coverage_line(Some(cov)));
        }
        lines.push(format!("Next: codemap-lint --find {start}"));
        return lines.join("\n");
    }
    let mut lines = vec![format!(
        "# trace: {} (depth={})",
        res["start"].as_str().unwrap_or(""),
        res["max_depth"].as_u64().unwrap_or(0)
    )];
    fn walk(node: &Value, indent: usize, lines: &mut Vec<String>) {
        let pad = "  ".repeat(indent);
        let edge = node
            .get("edge")
            .and_then(|v| v.as_str())
            .map(|e| format!(" via {e}"))
            .unwrap_or_default();
        let where_ = match (
            node.get("file").and_then(|v| v.as_str()),
            node.get("line").and_then(|v| v.as_u64()),
        ) {
            (Some(f), Some(l)) => format!(" -> {f}:{l}"),
            _ => String::new(),
        };
        lines.push(format!(
            "{pad}{}{edge}{where_}",
            node.get("label").and_then(|v| v.as_str()).unwrap_or("")
        ));
        for child in arr(node, "children") {
            walk(child, indent + 1, lines);
        }
    }
    let direction = res["direction"].as_str().unwrap_or("downstream");
    match direction {
        "both" => lines.push("Downstream".into()),
        "upstream" => lines.push("Upstream".into()),
        _ => {}
    }
    for chain in arr(res, "chains") {
        walk(chain, 1, &mut lines);
    }
    if direction == "both" {
        lines.push("Upstream".into());
        for chain in arr(res, "upstream_chains") {
            walk(chain, 1, &mut lines);
        }
    }
    if let Some(cov) = res.get("scan_coverage") {
        lines.push(format_coverage_line(Some(cov)));
    }
    let start = res["start"].as_str().unwrap_or("");
    let max_depth = res["max_depth"].as_u64().unwrap_or(4);
    if direction == "downstream" {
        lines.push(format!(
            "Next: codemap-lint --trace {start} --direction both --depth {max_depth}"
        ));
    } else {
        lines.push(format!("Next: codemap-lint --find {start}"));
    }
    lines.join("\n")
}

pub fn format_check_docs(res: &Value) -> String {
    if let Some(error) = res.get("error").and_then(|v| v.as_str()) {
        return error.to_string();
    }
    let checked = arr(res, "docs_checked");
    let mut lines = vec![format!(
        "# check-docs ({} {}){}",
        checked.len(),
        if checked.len() == 1 { "file" } else { "files" },
        if checked.is_empty() {
            String::new()
        } else {
            format!(
                ": {}",
                checked
                    .iter()
                    .filter_map(|v| v.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
    )];
    for doc in arr(res, "missing_docs") {
        lines.push(format!(
            "  document not found: {}",
            doc.as_str().unwrap_or("")
        ));
    }
    let mut findings: IndexMap<(String, String, String), Vec<Value>> = IndexMap::new();
    for m in arr(res, "missing") {
        findings
            .entry((
                m["kind"].as_str().unwrap_or("").to_string(),
                m["token"].as_str().unwrap_or("").to_string(),
                m["missing"].as_str().unwrap_or("").to_string(),
            ))
            .or_default()
            .push(m.clone());
    }
    for ((kind, token, missing), locs) in &findings {
        let extra = if missing != token {
            format!(" ({missing})")
        } else {
            String::new()
        };
        lines.push(format!(
            "  {kind} `{token}`{extra} -> {}",
            format_locs(locs)
        ));
    }
    let agent_issues = arr(res, "agent_doc_issues");
    for issue in agent_issues {
        let file = issue["file"].as_str().unwrap_or("");
        let msg = issue["message"].as_str().unwrap_or("");
        lines.push(format!("  [agent-docs] {file}: {msg}"));
    }
    if !checked.is_empty()
        && findings.is_empty()
        && arr(res, "missing_docs").is_empty()
        && agent_issues.is_empty()
    {
        lines.push("OK (every backticked name/path/route/#id exists)".into());
    } else if !findings.is_empty() {
        lines.push("Next: codemap-lint --find <symbol> · codemap-lint --check".into());
    }
    lines.join("\n")
}

pub fn format_sql(res: &Value, _limit: usize) -> String {
    let total = res.get("total").and_then(|v| v.as_u64()).unwrap_or(0);
    let filter_part = res
        .get("filter")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| format!(" [filter: {s}]"))
        .unwrap_or_default();
    let lang_part = res
        .get("by_lang")
        .and_then(|v| v.as_object())
        .filter(|m| !m.is_empty())
        .map(|m| {
            let pairs: Vec<String> = m
                .iter()
                .map(|(k, v)| format!("{k}={}", v.as_u64().unwrap_or(0)))
                .collect();
            format!(" ({})", pairs.join(", "))
        })
        .unwrap_or_default();
    let mut lines = vec![format!(
        "# sql: {total} statement(s){filter_part}{lang_part}"
    )];
    let filter_str = res
        .get("filter")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("");
    let filter_arg = if filter_str.is_empty() {
        String::new()
    } else {
        format!(" {filter_str}")
    };
    if total == 0 {
        lines.push("  (no SQL statements found)".into());
        lines.push(format_coverage_line(res.get("scan_coverage")));
        lines.push("Next: codemap-lint --check".into());
        return lines.join("\n");
    }
    let mut has_dynamic = false;
    for item in arr(res, "items") {
        let kind = item["kind"].as_str().unwrap_or("");
        let lang = item["lang"].as_str().unwrap_or("");
        let file = item["file"].as_str().unwrap_or("");
        let line = item["line"].as_u64().unwrap_or(0);
        let end_line = item["end_line"].as_u64().unwrap_or(line);
        let loc = if end_line > line {
            format!("{file}:{line}-{end_line}")
        } else {
            format!("{file}:{line}")
        };
        let is_dyn = item["dynamic"].as_bool().unwrap_or(false);
        if is_dyn {
            has_dynamic = true;
        }
        let dynamic_suffix = if is_dyn { " [dynamic]" } else { "" };
        lines.push(format!("  [{kind}|{lang}] {loc}{dynamic_suffix}"));
        let sql_lines: Vec<&str> = item["sql"].as_str().unwrap_or("").lines().collect();
        for sl in sql_lines.iter().take(6) {
            lines.push(format!("    {sl}"));
        }
        if sql_lines.len() > 6 {
            lines.push(format!("    ... (+{} more lines)", sql_lines.len() - 6));
        }
    }
    let truncated = res.get("truncated").and_then(|v| v.as_u64()).unwrap_or(0);
    if truncated > 0 {
        lines.push(format!("... +{truncated} more (use --all to show all)"));
    }
    lines.push(format_coverage_line(res.get("scan_coverage")));
    if truncated > 0 {
        lines.push(format!("Next: codemap-lint --sql{filter_arg} --all"));
    } else if has_dynamic {
        lines.push(format!("Next: codemap-lint --sql{filter_arg} --all --json"));
    } else {
        lines.push("Next: codemap-lint --check · codemap-lint --find <table_or_symbol>".into());
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn compact_check_errors_only_excludes_strict_info_count() {
        let res = json!({
            "unused_env_example": ["FOO"]
        });
        let strict_out = format_compact_check(&res, 1, 5, true, false);
        assert!(strict_out.starts_with("FAIL (1 issue"), "{strict_out}");
        let errors_only_out = format_compact_check(&res, 1, 5, true, true);
        assert!(
            errors_only_out.starts_with("OK (1 files, 0 issues"),
            "{errors_only_out}"
        );
    }
}
