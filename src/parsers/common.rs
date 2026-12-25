use regex::Regex;
use serde_json::Value;

use crate::constants::DEFAULT_OUTPUT_LIMIT;

#[derive(Clone, Copy)]
pub struct SymbolQuery<'a> {
    pub query: &'a str,
    pub limit: usize,
    pub exact: bool,
    pub case_sensitive: bool,
}

pub fn cap_outline_text(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let keep = limit.saturating_sub(3);
    let mut out: String = text.chars().take(keep).collect();
    out.push_str("...");
    out
}

pub fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn enclosing_fn(spans: &[(usize, usize, String)], lineno: usize) -> String {
    let mut name = String::new();
    for (a, b, n) in spans {
        if *a <= lineno && lineno <= *b {
            name = n.clone();
        }
    }
    name
}

pub fn exact_text_pattern(query: &str, case_sensitive: bool) -> Regex {
    let left = if query.chars().next().is_some_and(|c| c.is_alphanumeric() || c == '_') {
        r"(?:^|[^\w])"
    } else {
        ""
    };
    let right = if query.chars().last().is_some_and(|c| c.is_alphanumeric() || c == '_') {
        r"(?:[^\w]|$)"
    } else {
        ""
    };
    let flags = if case_sensitive { "" } else { "(?i)" };
    Regex::new(&format!("{flags}{left}{}{right}", regex::escape(query))).unwrap()
}

pub fn sub_limit(limit: usize, default_sub: usize) -> usize {
    if limit == 0 {
        0
    } else if limit == DEFAULT_OUTPUT_LIMIT {
        default_sub
    } else {
        limit
    }
}

pub fn cap_results(items: Vec<Value>, limit: usize, label: &str, trunc: &mut serde_json::Map<String, Value>, q: &str, raw_query: &str, match_short: bool) -> Vec<Value> {
    let mut ordered = items;
    ordered.sort_by(|a, b| {
        let rank = |item: &Value| {
            let full = item.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let short = if match_short {
                full.rsplit('.').next().unwrap_or(full)
            } else {
                ""
            };
            if !raw_query.is_empty() && (full == raw_query || (match_short && short == raw_query)) {
                0
            } else if !q.is_empty() && (full.eq_ignore_ascii_case(q) || (match_short && short.eq_ignore_ascii_case(q))) {
                1
            } else {
                2
            }
        };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| {
                a.get("file").and_then(|v| v.as_str()).unwrap_or("").cmp(b.get("file").and_then(|v| v.as_str()).unwrap_or(""))
            })
            .then_with(|| {
                a.get("line").and_then(|v| v.as_u64()).unwrap_or(0).cmp(&b.get("line").and_then(|v| v.as_u64()).unwrap_or(0))
            })
    });
    if limit == 0 || ordered.len() <= limit {
        return ordered;
    }
    trunc.insert(label.to_string(), Value::from((ordered.len() - limit) as u64));
    ordered.truncate(limit);
    ordered
}
