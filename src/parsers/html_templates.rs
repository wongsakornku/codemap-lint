use aho_corasick::AhoCorasick;
use rayon::prelude::*;
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, OnceLock};

use crate::cache::FileCache;
use crate::constants::DEFAULT_API_PREFIXES;
use crate::discovery::rel_path;
use crate::frameworks::common::normalize_api_path;
use crate::models::{ApiCall, LayerFacts, Location, OutlineItem, ProjectConfig, TemplateInclude};
use crate::parsers::go_lang::{is_go_identifier, GoSource};
use crate::parsers::javascript::{
    dom_def_pats, dom_ref_pats, extract_api_calls_pure, extract_api_calls_with_patterns, extract_js_env_reads,
    js_block_end_ex, js_def, ApiRequestPatterns, ApiScanOptions,
};
use crate::parsers::vue_sfc::vue_script_lines;

fn html_signal_ac() -> &'static AhoCorasick {
    static AC: OnceLock<AhoCorasick> = OnceLock::new();
    AC.get_or_init(|| {
        AhoCorasick::builder()
            .ascii_case_insensitive(true)
            .build(["hx-", "action", "th:href", "<script"])
            .unwrap()
    })
}

fn landmark_id() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(?:modal|dialog|tab|panel|grid|card|list|table|chart|log|header|footer|nav|sidebar|drawer|toolbar|stats|calendar|settings|history|hud|dock|bar|menu|picker|result|overlay|canvas|viewport|controls|tools|coach|notice|callout|compass|timing|scene|root|app|banner|toast|popup|popover|wrapper|container|shell)").unwrap()
    })
}
fn html_id_attr() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"id\s*=\s*(?:"([^"]+)"|'([^']+)')"#).unwrap())
}
fn html_open_tag() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^<([a-zA-Z][a-zA-Z0-9-]*)(?:[\s/>]|$)").unwrap())
}
fn html_inline_block_strip() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)<(script|style)\b[^>]*>.*?</(?:script|style)>").unwrap())
}
fn html_comment_block_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?s)<!--.*?-->").unwrap())
}
fn inline_style_block_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?is)<style\b[^>]*>(?P<body>[\s\S]*?)</style\s*>").unwrap())
}
fn external_script_attr_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\bsrc\s*=").unwrap())
}
fn script_type_attr_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?i)\btype\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>"']+))"#).unwrap())
}
fn go_include() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"\{\{-?\s*(template|block)\s+("(?:\\.|[^"\\])*"|`[^`]*`)"#).unwrap())
}
fn go_comment() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?s)\{\{-?\s*/\*.*?\*/\s*-?\}\}").unwrap())
}
fn html_attr() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"([^\s=/"'<>]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+)))?"#).unwrap())
}
fn templ_attr() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"([^\s=/"'<>]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|(\{(?:"(?:\\.|[^"\\])*"|[^{}"<>])*\})|([^\s>]+)))?"#).unwrap()
    })
}
fn inline_call() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\b(?:fetch|api|EventSource)\s*\(").unwrap())
}
fn htmx_id() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"#[A-Za-z][\w-]*").unwrap())
}
fn go_format() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"%([%sdv])").unwrap())
}
fn thymeleaf_params() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\([^)]*\)$").unwrap())
}

const LANDMARK_TAGS: &[&str] = &[
    "section", "main", "header", "footer", "nav", "aside", "dialog", "template", "form",
    "fieldset", "canvas", "table", "article", "details", "menu",
];
const INLINE_LEAF_TAGS: &[&str] = &[
    "span", "strong", "em", "b", "i", "small", "dd", "dt", "option", "label", "a", "output",
];
const HTML_SMALL_ID_LIMIT: usize = 20;
const JS_SCRIPT_TYPES: &[&str] = &[
    "text/javascript",
    "application/javascript",
    "module",
    "text/ecmascript",
    "application/ecmascript",
    "text/typescript",
    "application/typescript",
];
const EVENT_KEYWORDS: &[&str] = &["if", "for", "while", "switch", "return", "typeof"];
const JSP_CONTEXT: &str = "${pageContext.request.contextPath}";

fn jinja_inc() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"\{%-?\s*(include|extends|import|from)\s+["']([^"']+)["']"#).unwrap())
}
fn event_pat() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"\bon(?:click|change|input|submit)=["']([a-zA-Z_][a-zA-Z0-9_]*)\("#).unwrap())
}

fn overlay_at_char_col(dst: &mut String, col: usize, part: &str) {
    let mut line_chars: Vec<char> = dst.chars().collect();
    let part_chars: Vec<char> = part.chars().collect();
    if line_chars.len() < col {
        line_chars.resize(col, ' ');
    }
    let end = col + part_chars.len();
    if line_chars.len() < end {
        line_chars.resize(end, ' ');
    }
    line_chars[col..end].copy_from_slice(&part_chars);
    *dst = line_chars.into_iter().collect();
}

fn mask_html_blocks(
    src: &str,
    pattern: &Regex,
    skip_fn: Option<&dyn Fn(&regex::Captures<'_>) -> bool>,
) -> Vec<String> {
    let normalized = src.replace("\r\n", "\n").replace('\r', "\n");
    let masked = html_comment_block_re().replace_all(&normalized, |caps: &regex::Captures| {
        caps[0].chars().map(|c| if c == '\n' { '\n' } else { ' ' }).collect::<String>()
    });
    let raw_lines: Vec<&str> = masked.split('\n').collect();
    let mut out = vec![String::new(); raw_lines.len()];
    let mut has_content = false;
    let mut offset = 0usize;
    let mut line_index = 0usize;
    for caps in pattern.captures_iter(&masked) {
        if skip_fn.is_some_and(|f| f(&caps)) {
            continue;
        }
        let Some(body_m) = caps.name("body") else {
            continue;
        };
        let body = body_m.as_str();
        if body.trim().is_empty() {
            continue;
        }
        let start = body_m.start();
        line_index += masked[offset..start].bytes().filter(|b| *b == b'\n').count();
        offset = start;
        let line_start = masked[..start].rfind('\n').map(|p| p + 1).unwrap_or(0);
        let mut column = masked[line_start..start].chars().count();
        for (idx_off, part) in body.split('\n').enumerate() {
            let idx = line_index + idx_off;
            if !part.is_empty() && idx < out.len() {
                overlay_at_char_col(&mut out[idx], column, part);
                if !part.trim().is_empty() {
                    has_content = true;
                }
            }
            column = 0;
        }
    }
    if has_content { out } else { Vec::new() }
}

/// Return line-aligned inline `<style>` bodies with HTML comments and markup masked.
pub fn extract_html_style_lines(src: &str) -> Vec<String> {
    mask_html_blocks(src, inline_style_block_re(), None)
}

fn skip_non_js_script_attrs(attrs: &str) -> bool {
    if external_script_attr_re().is_match(attrs) {
        return true;
    }
    if let Some(tm) = script_type_attr_re().captures(attrs) {
        let raw_type = tm.get(1).or(tm.get(2)).or(tm.get(3)).map(|m| m.as_str()).unwrap_or("");
        let script_type = raw_type.trim().to_ascii_lowercase();
        if !script_type.is_empty() && !JS_SCRIPT_TYPES.contains(&script_type.as_str()) {
            return true;
        }
    }
    false
}

/// Return line-aligned inline JS/TS `<script>` bodies (skipping external `src=` and non-JS `type=`).
pub fn extract_html_script_lines(src: &str) -> Vec<String> {
    let normalized = src.replace("\r\n", "\n").replace('\r', "\n");
    let masked = html_comment_block_re().replace_all(&normalized, |caps: &regex::Captures| {
        caps[0].chars().map(|c| if c == '\n' { '\n' } else { ' ' }).collect::<String>()
    });
    let raw_lines: Vec<&str> = masked.split('\n').collect();
    let mut out = vec![String::new(); raw_lines.len()];
    let mut has_content = false;
    let mut offset = 0usize;
    let mut line_index = 0usize;
    let mut cursor = 0usize;
    while let Some(open) = crate::parsers::vue_sfc::script_open().captures_at(&masked, cursor) {
        let full = open.get(0).unwrap();
        let attrs = open.name("attrs").map(|m| m.as_str()).unwrap_or("");
        let body_start = full.end();
        let Some((body_end, close_end)) = crate::parsers::vue_sfc::find_script_close(&masked, body_start) else {
            break;
        };
        cursor = close_end;
        if skip_non_js_script_attrs(attrs) {
            continue;
        }
        let body = &masked[body_start..body_end];
        if body.trim().is_empty() {
            continue;
        }
        line_index += masked[offset..body_start].bytes().filter(|b| *b == b'\n').count();
        offset = body_start;
        let line_start = masked[..body_start].rfind('\n').map(|p| p + 1).unwrap_or(0);
        let mut column = masked[line_start..body_start].chars().count();
        for (idx_off, part) in body.split('\n').enumerate() {
            let idx = line_index + idx_off;
            if !part.is_empty() && idx < out.len() {
                overlay_at_char_col(&mut out[idx], column, part);
                if !part.trim().is_empty() {
                    has_content = true;
                }
            }
            column = 0;
        }
    }
    if has_content { out } else { Vec::new() }
}

fn html_unescape(value: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = value.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '&'
            && let Some(end) = chars[i + 1..].iter().position(|c| *c == ';') {
                let entity: String = chars[i + 1..i + 1 + end].iter().collect();
                let decoded = match entity.as_str() {
                    "quot" => Some('"'),
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "apos" => Some('\''),
                    "nbsp" => Some('\u{00a0}'),
                    _ => {
                        if let Some(num) = entity.strip_prefix("#x").or_else(|| entity.strip_prefix("#X")) {
                            u32::from_str_radix(num, 16).ok().and_then(char::from_u32)
                        } else if let Some(num) = entity.strip_prefix('#') {
                            num.parse::<u32>().ok().and_then(char::from_u32)
                        } else {
                            None
                        }
                    }
                };
                if let Some(ch) = decoded {
                    out.push(ch);
                    i += end + 2;
                    continue;
                }
            }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn go_template_includes(src: &str) -> Vec<(String, String, usize)> {
    if !src.contains("{{") || (!src.contains("template") && !src.contains("block")) {
        return Vec::new();
    }
    let masked = go_comment().replace_all(src, |caps: &regex::Captures| {
        caps[0].chars().map(|c| if c == '\n' { '\n' } else { ' ' }).collect::<String>()
    });
    let mut out = Vec::new();
    let mut lineno = 1usize;
    let mut offset = 0usize;
    for caps in go_include().captures_iter(&masked) {
        let m = caps.get(0).unwrap();
        lineno += masked[offset..m.start()].bytes().filter(|b| *b == b'\n').count();
        offset = m.start();
        let raw = caps[2].to_string();
        let target = if raw.len() >= 2 { raw[1..raw.len() - 1].to_string() } else { raw };
        out.push((caps[1].to_string(), target, lineno));
    }
    out
}

fn find_id_attr(raw_attrs: &str) -> Option<(String, usize)> {
    for caps in html_id_attr().captures_iter(raw_attrs) {
        let m = caps.get(0).unwrap();
        let prev = raw_attrs[..m.start()].chars().next_back();
        if prev.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            continue;
        }
        let dom_id = caps.get(1).or(caps.get(2)).map(|g| g.as_str().to_string())?;
        return Some((dom_id, m.start()));
    }
    None
}

pub fn outline_html(lines: &[String], templ: bool, detail: &str) -> Vec<OutlineItem> {
    outline_html_views(lines, templ, &[detail]).pop().unwrap()
}

pub(crate) fn outline_html_views(lines: &[String], templ: bool, details: &[&str]) -> Vec<Vec<OutlineItem>> {
    let mut items = Vec::new();
    let mut dom_candidates: Vec<(String, String, usize)> = Vec::new();
    let n = lines.len();
    let mut i = 0usize;
    let mut in_comment = false;
    let mut tag_name = String::new();
    let mut tag_buf = String::new();
    let mut tag_quote: Option<char> = None;

    let scan_tag_text = |text: &str,
                         lineno: usize,
                         tag_name: &mut String,
                         tag_buf: &mut String,
                         tag_quote: &mut Option<char>,
                         dom_candidates: &mut Vec<(String, String, usize)>| {
        let mut pos = 0usize;
        let len = text.len();
        while pos < len {
            if !tag_name.is_empty() {
                let ch = text[pos..].chars().next().unwrap();
                let ch_len = ch.len_utf8();
                if let Some(q) = *tag_quote {
                    tag_buf.push(ch);
                    if ch == q {
                        *tag_quote = None;
                    }
                    pos += ch_len;
                    continue;
                }
                if ch == '"' || ch == '\'' {
                    *tag_quote = Some(ch);
                    tag_buf.push(ch);
                    pos += ch_len;
                    continue;
                }
                if ch == '>' {
                    let raw_attrs = std::mem::take(tag_buf);
                    if let Some((dom_id, start_byte)) = find_id_attr(&raw_attrs) {
                        let newlines_after = raw_attrs[start_byte..].bytes().filter(|b| *b == b'\n').count();
                        let id_line = lineno.saturating_sub(newlines_after);
                        dom_candidates.push((std::mem::take(tag_name), dom_id, id_line));
                    } else {
                        tag_name.clear();
                    }
                    pos += ch_len;
                    continue;
                }
                tag_buf.push(ch);
                pos += ch_len;
                continue;
            }
            let Some(rel_lt) = text[pos..].find('<') else {
                break;
            };
            let lt = pos + rel_lt;
            if let Some(caps) = html_open_tag().captures(&text[lt..]) {
                let name = caps.get(1).unwrap();
                *tag_name = name.as_str().to_ascii_lowercase();
                tag_buf.clear();
                *tag_quote = None;
                // The regex validates the delimiter. Let the scanner consume it.
                pos = lt + name.end();
            } else {
                pos = lt + 1;
            }
        }
    };

    while i < n {
        let line = &lines[i];
        let low = line.to_lowercase();
        if !in_comment && tag_name.is_empty() {
            if let Some(style_pos) = low.find("<style")
                && !low[..style_pos].contains("<!--") {
                    let start = i + 1;
                    let mut j = i;
                    while j < n && !lines[j].to_lowercase().contains("</style>") {
                        j += 1;
                    }
                    items.push(OutlineItem::new("style", "<style>", start, (j + 1).min(n)));
                    i = j + 1;
                    continue;
                }
            if let Some(script_pos) = low.find("<script")
                && !low.contains("</script>") && !low[..script_pos].contains("<!--") {
                    let start = i + 1;
                    let mut j = i + 1;
                    while j < n && !lines[j].to_lowercase().contains("</script>") {
                        j += 1;
                    }
                    items.push(OutlineItem::new("script", "<script>", start, (j + 1).min(n)));
                    for k in i + 1..j {
                        let name = js_def(&lines[k]);
                        if !name.is_empty() {
                            items.push(OutlineItem::new("fn", name, k + 1, js_block_end_ex(lines, k, Some(j))));
                        }
                    }
                    i = j + 1;
                    continue;
                }
        }

        // Strip HTML comments while preserving state across multi-line comments.
        let mut pos = 0usize;
        let mut visible = String::new();
        while pos < line.len() {
            if in_comment {
                let Some(rel_end) = line[pos..].find("-->") else {
                    break;
                };
                in_comment = false;
                pos += rel_end + 3;
                continue;
            }
            let Some(rel_start) = line[pos..].find("<!--") else {
                visible.push_str(&line[pos..]);
                break;
            };
            visible.push_str(&line[pos..pos + rel_start]);
            in_comment = true;
            pos += rel_start + 4;
        }

        for caps in jinja_inc().captures_iter(&visible) {
            items.push(OutlineItem::new(&caps[1], caps[2].to_string(), i + 1, i + 1));
        }

        let vis_low = visible.to_lowercase();
        let scan_visible = if tag_name.is_empty() && (vis_low.contains("<script") || vis_low.contains("<style")) {
            html_inline_block_strip().replace_all(&visible, "")
        } else {
            std::borrow::Cow::Borrowed(visible.as_str())
        };
        if !tag_name.is_empty() {
            tag_buf.push('\n');
        }
        scan_tag_text(&scan_visible, i + 1, &mut tag_name, &mut tag_buf, &mut tag_quote, &mut dom_candidates);
        i += 1;
    }

    let common_items = std::mem::take(&mut items);
    let src = lines.join("\n");
    for (kind, target, line) in go_template_includes(&src) {
        items.push(OutlineItem::new(&kind, target, line, line));
    }
    if templ {
        let go = GoSource::new(&src);
        for i in 0..go.tokens.len() {
            let name = go.text(i + 1);
            if go.tokens[i].text != "templ" || go.text(i + 2) != "(" || !is_go_identifier(name) {
                continue;
            }
            let body = go.closes.get(&(i + 2)).copied().unwrap_or(i + 2) + 1;
            if go.text(body) == "{"
                && let Some(&close) = go.closes.get(&body) {
                    items.push(OutlineItem::new("templ", name, go.tokens[i].line, go.tokens[close].line));
                }
        }
    }
    std::iter::repeat_n(common_items, details.len())
        .zip(std::iter::repeat_n(items, details.len()))
        .zip(details)
        .map(|((mut view, template_items), &detail)| {
            let include_all_ids = detail == "docs" || dom_candidates.len() <= HTML_SMALL_ID_LIMIT;
            for (tag_lower, dom_id, id_lineno) in &dom_candidates {
                if include_all_ids
                    || LANDMARK_TAGS.contains(&tag_lower.as_str())
                    || (!INLINE_LEAF_TAGS.contains(&tag_lower.as_str()) && landmark_id().is_match(dom_id))
                {
                    view.push(OutlineItem::new("dom", format!("#{dom_id}"), *id_lineno, *id_lineno));
                }
            }
            view.extend(template_items);
            view.sort_by_key(|item| item.start_line);
            view
        }).collect()
}

fn templ_request_path(value: &str) -> String {
    let go = GoSource::new(value);
    if go.words(0, 5) != ["{", "fmt", ".", "Sprintf", "("] {
        return String::new();
    }
    if go.closes.get(&4).copied() != Some(go.tokens.len().saturating_sub(2)) {
        return String::new();
    }
    let args = go.parts(4);
    let pattern = args.first().and_then(|(s, e)| go.string(*s, *e)).unwrap_or_default();
    if pattern.is_empty() {
        return String::new();
    }
    let verbs: Vec<_> = go_format().captures_iter(&pattern).map(|c| c[1].to_string()).collect();
    let stripped = go_format().replace_all(&pattern, "");
    if stripped.contains('%') || verbs.iter().filter(|v| v.as_str() != "%").count() != args.len().saturating_sub(1) {
        return String::new();
    }
    go_format()
        .replace_all(&pattern, |caps: &regex::Captures| if &caps[1] == "%" { "%" } else { "{}" })
        .into_owned()
}

struct HtmlParser<'a> {
    rel: &'a str,
    templ: bool,
    facts: &'a mut LayerFacts,
    api_prefixes: Vec<String>,
    inline_scripts: HashMap<usize, Vec<String>>,
}

impl<'a> HtmlParser<'a> {
    fn feed(&mut self, src: &str) {
        let chars: Vec<char> = src.chars().collect();
        let mut i = 0usize;
        let mut line = 1usize;
        while i < chars.len() {
            if chars[i] == '\n' {
                line += 1;
                i += 1;
                continue;
            }
            if chars[i] == '<' && starts_with_at(&chars, i, &['<', '!', '-', '-']) {
                i += 4;
                while i < chars.len() && !(chars[i] == '-' && starts_with_at(&chars, i, &['-', '-', '>'])) {
                    if chars[i] == '\n' {
                        line += 1;
                    }
                    i += 1;
                }
                i = (i + 3).min(chars.len());
                continue;
            }
            if chars[i] == '<' && i + 1 < chars.len() && (chars[i + 1].is_ascii_alphabetic() || chars[i + 1] == '/' || chars[i + 1] == '!') {
                let tag_line = line;
                let (raw, next, next_line, closing, tag, attrs) = parse_tag(&chars, i, line);
                if closing {
                    i = next;
                    line = next_line;
                    continue;
                }
                if tag == "script" {
                    let attributes: HashMap<_, _> = attrs.iter().cloned().collect();
                    let kind = attributes
                        .get("type")
                        .cloned()
                        .unwrap_or_default()
                        .split(';')
                        .next()
                        .unwrap_or("")
                        .trim()
                        .to_ascii_lowercase();
                    let in_script = !attributes.contains_key("src")
                        && matches!(
                            kind.as_str(),
                            "" | "module" | "text/javascript" | "application/javascript" | "text/ecmascript" | "application/ecmascript"
                        );
                    i = next;
                    line = next_line;
                    if in_script {
                        let start_line = line;
                        let mut content = String::new();
                        while i < chars.len() && !(chars[i] == '<' && starts_with_ignore_case(&chars, i, &['<', '/', 's', 'c', 'r', 'i', 'p', 't'])) {
                            if chars[i] == '\n' {
                                line += 1;
                            }
                            content.push(chars[i]);
                            i += 1;
                        }
                        self.add_script(&content, start_line);
                    }
                    continue;
                }
                if attrs.iter().any(|(n, _)| matches!(n.as_str(), "action" | "th:action" | "th:href")) {
                    self.form_and_link_requests(&tag, &attrs, tag_line);
                }
                let interesting = attrs.iter().any(|(name, value)| {
                    name.strip_prefix("data-").unwrap_or(name).starts_with("hx-")
                        || (name.starts_with("on") && !value.is_empty() && inline_call().is_match(value))
                });
                if interesting {
                    self.handle_request_attrs(&raw, tag_line);
                }
                i = next;
                line = next_line;
                continue;
            }
            i += 1;
        }
    }

    fn add_script(&mut self, content: &str, first_line: usize) {
        for (offset, part) in content.split('\n').enumerate() {
            if !part.is_empty() {
                self.inline_scripts.entry(first_line + offset).or_default().push(part.to_string());
            }
        }
    }

    fn handle_request_attrs(&mut self, raw_tag: &str, tag_line: usize) {
        let re = if self.templ { templ_attr() } else { html_attr() };
        let mut matches = re.captures_iter(raw_tag);
        let _ = matches.next();
        let mut lineno = tag_line;
        let mut offset = 0usize;
        for caps in matches {
            let m = caps.get(0).unwrap();
            lineno += raw_tag[offset..m.start()].bytes().filter(|b| *b == b'\n').count();
            offset = m.start();
            let attr_name = caps[1].to_string();
            let attr = attr_name.to_lowercase();
            let attr = attr.strip_prefix("data-").unwrap_or(&attr).to_string();
            let value = (2..=caps.len().saturating_sub(1))
                .find_map(|i| caps.get(i).map(|g| g.as_str().to_string()))
                .unwrap_or_default();
            let mut clean = html_unescape(&value).trim().to_string();
            if attr_name.to_lowercase().starts_with("on") && inline_call().is_match(&clean) {
                let value_start = (2..caps.len()).find_map(|i| caps.get(i).map(|g| g.start())).unwrap_or(m.start());
                let first_line = lineno + raw_tag[m.start()..value_start.min(raw_tag.len())].bytes().filter(|b| *b == b'\n').count();
                self.add_script(&html_unescape(&value), first_line);
            } else if attr == "hx-target" && htmx_id().is_match(&clean) && htmx_id().find(&clean).is_some_and(|g| g.start() == 0 && g.end() == clean.len()) {
                self.facts.dom_refs.entry(clean[1..].to_string()).or_default().push(Location::new(self.rel, lineno));
            } else if let Some(method) = htmx_verb(&attr) {
                if self.templ && clean.starts_with('{') && !clean.starts_with("{{") {
                    clean = templ_request_path(&clean);
                }
                if !clean.starts_with('/') || clean.starts_with("//") {
                    continue;
                }
                let mut call = ApiCall::new(clean.clone(), normalize_api_path(&clean), self.rel, lineno, attr);
                call.method = Some(method.into());
                self.facts.api_calls.push(call);
            }
        }
    }

    fn form_and_link_requests(&mut self, tag: &str, attrs: &[(String, String)], line: usize) {
        let map: HashMap<_, _> = attrs.iter().cloned().collect();
        let method = map
            .get("th:method")
            .or_else(|| map.get("method"))
            .map(|s| s.trim().to_ascii_uppercase())
            .unwrap_or_default();
        for name in ["th:href", "th:action", "action"] {
            let value = map.get(name).map(|s| s.trim().to_string()).unwrap_or_default();
            let path = if name == "action" {
                if map.contains_key("th:action") || tag.rsplit(':').next().unwrap_or(tag) != "form" {
                    continue;
                }
                value.strip_prefix(JSP_CONTEXT).unwrap_or(&value).to_string()
            } else if value.starts_with("@{") && value.ends_with('}') {
                thymeleaf_params().replace(&value[2..value.len() - 1], "").trim().to_string()
            } else {
                continue;
            };
            if !self.api_prefixes.iter().any(|prefix| path.starts_with(prefix)) {
                continue;
            }
            if name != "th:href" && method == "DIALOG" {
                continue;
            }
            let mut verb = "GET".to_string();
            if name != "th:href" && matches!(method.as_str(), "GET" | "POST" | "PUT" | "DELETE" | "PATCH") {
                verb = method.clone();
            }
            let mut call = ApiCall::new(path.clone(), normalize_api_path(&path), self.rel, line, name);
            call.method = Some(verb);
            self.facts.api_calls.push(call);
        }
    }
}

fn htmx_verb(attr: &str) -> Option<&'static str> {
    match attr {
        "hx-get" => Some("GET"),
        "hx-post" => Some("POST"),
        "hx-put" => Some("PUT"),
        "hx-patch" => Some("PATCH"),
        "hx-delete" => Some("DELETE"),
        _ => None,
    }
}

fn starts_with_at(chars: &[char], i: usize, pat: &[char]) -> bool {
    chars.get(i..i + pat.len()) == Some(pat)
}

fn starts_with_ignore_case(chars: &[char], i: usize, pat: &[char]) -> bool {
    chars
        .get(i..i + pat.len())
        .is_some_and(|slice| slice.iter().zip(pat).all(|(a, b)| a.eq_ignore_ascii_case(b)))
}

fn parse_tag(chars: &[char], start: usize, mut line: usize) -> (String, usize, usize, bool, String, Vec<(String, String)>) {
    let mut i = start + 1;
    let closing = chars.get(i) == Some(&'/');
    if closing {
        i += 1;
    }
    let mut raw = String::from('<');
    if closing {
        raw.push('/');
    }
    let mut tag = String::new();
    while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '-' || chars[i] == ':') {
        let ch = chars[i];
        tag.push(ch.to_ascii_lowercase());
        raw.push(ch);
        i += 1;
    }
    let mut attrs = Vec::new();
    while i < chars.len() && chars[i] != '>' {
        if chars[i] == '\n' {
            line += 1;
            raw.push('\n');
            i += 1;
            continue;
        }
        if chars[i].is_whitespace() {
            raw.push(chars[i]);
            i += 1;
            continue;
        }
        if chars[i] == '/' {
            raw.push('/');
            i += 1;
            continue;
        }
        let mut name = String::new();
        while i < chars.len() && !chars[i].is_whitespace() && chars[i] != '=' && chars[i] != '>' && chars[i] != '/' {
            let ch = chars[i];
            name.push(ch.to_ascii_lowercase());
            raw.push(ch);
            i += 1;
        }
        while i < chars.len() && chars[i].is_whitespace() {
            if chars[i] == '\n' {
                line += 1;
            }
            raw.push(chars[i]);
            i += 1;
        }
        let mut value = String::new();
        if i < chars.len() && chars[i] == '=' {
            raw.push('=');
            i += 1;
            while i < chars.len() && chars[i].is_whitespace() {
                if chars[i] == '\n' {
                    line += 1;
                }
                raw.push(chars[i]);
                i += 1;
            }
            if i < chars.len() && (chars[i] == '"' || chars[i] == '\'') {
                let q = chars[i];
                raw.push(q);
                i += 1;
                while i < chars.len() && chars[i] != q {
                    if chars[i] == '\n' {
                        line += 1;
                    }
                    value.push(chars[i]);
                    raw.push(chars[i]);
                    i += 1;
                }
                if i < chars.len() {
                    raw.push(chars[i]);
                    i += 1;
                }
            } else if i < chars.len() && chars[i] == '{' {
                let mut depth = 0i32;
                while i < chars.len() {
                    if chars[i] == '\n' {
                        line += 1;
                    }
                    raw.push(chars[i]);
                    value.push(chars[i]);
                    if chars[i] == '{' {
                        depth += 1;
                    } else if chars[i] == '}' {
                        depth -= 1;
                        i += 1;
                        if depth <= 0 {
                            break;
                        }
                        continue;
                    }
                    i += 1;
                }
            } else {
                while i < chars.len() && !chars[i].is_whitespace() && chars[i] != '>' {
                    value.push(chars[i]);
                    raw.push(chars[i]);
                    i += 1;
                }
            }
        }
        if !name.is_empty() {
            attrs.push((name, value));
        }
    }
    if i < chars.len() && chars[i] == '>' {
        raw.push('>');
        i += 1;
    }
    (raw, i, line, closing, tag, attrs)
}

#[allow(clippy::too_many_arguments)]
fn extract_single_html_facts(
    rel: &str,
    src: &str,
    lines: &[String],
    prefixes: &[String],
    api_patterns: &ApiRequestPatterns,
    need_full: bool,
    need_find_or_check: bool,
    collect_js_defs: bool,
) -> LayerFacts {
    static WINDOW_DEF_RE: OnceLock<Regex> = OnceLock::new();
    static FN_DEF_RE: OnceLock<Regex> = OnceLock::new();
    let window_def = WINDOW_DEF_RE.get_or_init(|| Regex::new(r"window\.([a-zA-Z_][a-zA-Z0-9_]*)\s*=").unwrap());
    let fn_def = FN_DEF_RE.get_or_init(|| Regex::new(r"(?:async\s+)?function\s+([a-zA-Z_][a-zA-Z0-9_]*)\s*\(").unwrap());
    let mut facts = LayerFacts::default();
    if need_find_or_check {
        let inline_scripts = {
            let mut parser = HtmlParser {
                rel,
                templ: rel.ends_with(".templ"),
                facts: &mut facts,
                api_prefixes: prefixes.to_vec(),
                inline_scripts: HashMap::new(),
            };
            if html_signal_ac().is_match(src) || inline_call().is_match(src) {
                parser.feed(src);
            }
            parser.inline_scripts
        };
        facts.template_includes.extend(go_template_includes(src).into_iter().map(|(_, target, lineno)| {
            TemplateInclude { name: target, file: rel.to_string(), line: lineno }
        }));
        if !inline_scripts.is_empty() {
            let script_lines: Vec<String> = (1..=lines.len())
                .map(|lineno| inline_scripts.get(&lineno).map(|parts| parts.join("; ")).unwrap_or_default())
                .collect();
            facts.api_calls.extend(extract_api_calls_pure(&script_lines, rel, api_patterns));
        }
    }
    for (idx, line) in lines.iter().enumerate() {
        let lineno = idx + 1;
        if line.contains("id") {
            for pat in dom_def_pats() {
                for caps in pat.captures_iter(line) {
                    facts.dom_defs.entry(caps[1].to_string()).or_default().push(Location::new(rel, lineno));
                }
            }
        }
        if need_find_or_check {
            if line.contains("on") {
                for caps in event_pat().captures_iter(line) {
                    if !EVENT_KEYWORDS.contains(&caps[1].as_ref()) {
                        facts.event_refs.entry(caps[1].to_string()).or_default().push(Location::new(rel, lineno));
                    }
                }
            }
            if line.contains("getElementById") || line.contains("querySelector") || line.contains("$(") || line.contains("jQuery(") {
                let mut ids = Vec::new();
                for pat in dom_ref_pats() {
                    for caps in pat.captures_iter(line) {
                        facts.dom_refs.entry(caps[1].to_string()).or_default().push(Location::new(rel, lineno));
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
                    facts.dom_fallback_groups.insert((rel.to_string(), lineno), uniq);
                }
            }
            if line.contains("{%") {
                for caps in jinja_inc().captures_iter(line) {
                    facts.template_includes.push(TemplateInclude { name: caps[2].to_string(), file: rel.to_string(), line: lineno });
                }
            }
        }
        if need_full && (line.contains("window.") || line.contains("function")) {
            for caps in window_def.captures_iter(line) {
                facts.handler_defs.entry(caps[1].to_string()).or_default().push(Location::new(rel, lineno));
            }
            for caps in fn_def.captures_iter(line) {
                facts.handler_defs.entry(caps[1].to_string()).or_default().push(Location::new(rel, lineno));
            }
        }
        if collect_js_defs {
            let name = js_def(line);
            if !name.is_empty() {
                facts.js_defs.entry(name).or_default().push(Location::new(rel, lineno));
            }
        }
    }
    facts
}

pub fn extract_html_facts(
    html_files: &[String],
    root: &Path,
    cache: &mut FileCache,
    config: &ProjectConfig,
    mode: &str,
) -> LayerFacts {
    let mut facts = LayerFacts::default();
    let need_full = mode == "check";
    let need_find_or_check = mode == "check" || mode == "find" || mode == "trace";
    let collect_js_defs = !config.duplicate_helpers.js.is_empty() && need_full;
    let api_patterns = ApiRequestPatterns::new(&config.api_prefixes);
    let prefixes = if config.api_prefixes.is_empty() {
        DEFAULT_API_PREFIXES.iter().map(|s| s.to_string()).collect::<Vec<_>>()
    } else {
        config.api_prefixes.clone()
    };
    let has_vue = html_files.iter().any(|fp| fp.ends_with(".vue"));
    if html_files.len() >= 8 && !has_vue {
        cache.prepare_texts(html_files);
        let inputs: Vec<(String, String, Arc<[String]>)> = html_files
            .iter()
            .map(|fp| {
                let rel = rel_path(fp, root);
                let src = cache.text_ref(fp).to_owned();
                let lines = cache.shared_lines(fp);
                (rel, src, lines)
            })
            .collect();
        let per_file: Vec<LayerFacts> = inputs
            .par_iter()
            .map(|(rel, src, lines)| {
                extract_single_html_facts(
                    rel,
                    src,
                    lines,
                    &prefixes,
                    &api_patterns,
                    need_full,
                    need_find_or_check,
                    collect_js_defs,
                )
            })
            .collect();
        for part in per_file {
            facts.merge(part);
        }
        return facts;
    }
    for fp in html_files {
        let rel = rel_path(fp, root);
        let lines = cache.shared_lines(fp);
        if fp.ends_with(".vue") {
            let src = cache.read_text(fp);
            let mut line_facts = extract_single_html_facts(
                &rel,
                &src,
                &lines,
                &prefixes,
                &api_patterns,
                need_full,
                need_find_or_check,
                collect_js_defs,
            );
            if need_find_or_check {
                let script_lines = vue_script_lines(&src);
                for (key, locs) in extract_js_env_reads(&script_lines.join("\n"), &rel, false) {
                    let entry = line_facts.env_reads.entry(key).or_default();
                    for loc in locs {
                        if !entry.contains(&loc) {
                            entry.push(loc);
                        }
                    }
                }
                let script_calls = extract_api_calls_with_patterns(
                    &script_lines,
                    &rel,
                    fp,
                    cache,
                    &api_patterns,
                    ApiScanOptions { is_js_file: true, ..Default::default() },
                );
                let mut seen_calls: HashSet<(String, usize, String, Option<String>)> = line_facts
                    .api_calls
                    .iter()
                    .map(|c| (c.file.clone(), c.line, c.norm.clone(), c.method.clone()))
                    .collect();
                for call in script_calls {
                    let key = (call.file.clone(), call.line, call.norm.clone(), call.method.clone());
                    if seen_calls.insert(key) {
                        line_facts.api_calls.push(call);
                    }
                }
            }
            facts.merge(line_facts);
        } else {
            let src = cache.text_ref(fp);
            let part = extract_single_html_facts(
                &rel,
                src,
                &lines,
                &prefixes,
                &api_patterns,
                need_full,
                need_find_or_check,
                collect_js_defs,
            );
            facts.merge(part);
        }
    }
    facts
}
