use regex::Regex;
use std::collections::HashSet;
use std::sync::OnceLock;

use crate::models::OutlineItem;

const MAX_LABEL_LEN: usize = 80;
const SMALL_CSS_RULE_LIMIT: usize = 25;

fn css_id_sel_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"#([a-zA-Z_][a-zA-Z0-9_-]*)").unwrap())
}

fn css_str_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#""(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'"#).unwrap())
}

fn css_container_at_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^@(?:media|supports|layer|container|scope|document)\b").unwrap())
}

fn css_outline_at_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^@(?:media|keyframes|layer|supports|container|font-face)\b").unwrap())
}

fn css_comment_noise_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)(?:stylelint-|eslint-|@license|\bcopyright\b)").unwrap())
}

fn cap_label(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let keep = limit.saturating_sub(3);
    let mut out: String = text.chars().take(keep).collect();
    out.push_str("...");
    out
}

fn normalize_header(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn clean_section_comment(raw: &str) -> String {
    let mut inner = raw.trim();
    if let Some(rest) = inner.strip_prefix("/*") {
        inner = rest;
    }
    if let Some(rest) = inner.strip_suffix("*/") {
        inner = rest;
    }
    let first = inner
        .lines()
        .map(|part| part.trim().trim_matches(|c| matches!(c, '*' | '=' | '-')).trim())
        .find(|cleaned| !cleaned.is_empty())
        .unwrap_or("");
    if first.is_empty() {
        return String::new();
    }
    let text = normalize_header(first);
    if text.is_empty() || css_comment_noise_re().is_match(&text) {
        return String::new();
    }
    cap_label(&text, MAX_LABEL_LEN)
}

fn is_root_selector(header: &str) -> bool {
    let is_ident_like = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    for (idx, _) in header.match_indices(":root") {
        let prev_ok = header[..idx].chars().next_back().is_none_or(|c| !is_ident_like(c));
        let next_ok = header[idx + ":root".len()..].chars().next().is_none_or(|c| !is_ident_like(c));
        if prev_ok && next_ok {
            return true;
        }
    }
    false
}

fn extract_ids_from_unquoted(seg: &str) -> Vec<String> {
    let unquoted = if seg.contains('\'') || seg.contains('"') {
        css_str_re().replace_all(seg, " ")
    } else {
        std::borrow::Cow::Borrowed(seg)
    };
    let mut out = Vec::new();
    for caps in css_id_sel_re().captures_iter(&unquoted) {
        let m = caps.get(0).unwrap();
        let prev = unquoted[..m.start()].chars().next_back();
        if prev.is_some_and(|c| c.is_alphanumeric() || c == '_') {
            continue;
        }
        out.push(caps[1].to_string());
    }
    out
}

type CssScanResult = (
    Vec<(String, usize)>,
    Vec<(String, usize, usize)>,
    Vec<(String, usize, usize)>,
    Vec<(String, usize, usize)>,
);

fn scan_css(lines: &[String]) -> CssScanResult {
    let mut id_selectors: Vec<(String, usize)> = Vec::new();
    let mut seen_id_locs: HashSet<(String, usize)> = HashSet::new();
    let mut sections: Vec<(String, usize, usize)> = Vec::new();
    let mut at_rules: Vec<(String, usize, usize)> = Vec::new();
    let mut rules: Vec<(String, usize, usize)> = Vec::new();

    let mut block_stack: Vec<&'static str> = Vec::new();
    let mut open_blocks: Vec<Option<(&'static str, String, usize)>> = Vec::new();
    let mut header_segs: Vec<(String, usize)> = Vec::new();

    let mut in_comment = false;
    let mut comment_start = 0usize;
    let mut comment_buf: Vec<String> = Vec::new();
    let mut comment_standalone = false;
    let mut in_quote: Option<char> = None;

    for (idx, raw_line) in lines.iter().enumerate() {
        let lineno = idx + 1;
        let n = raw_line.len();
        let mut i = 0usize;
        let mut seg_chars = String::new();
        let mut line_had_code = false;

        while i < n {
            if in_comment {
                if let Some(rel) = raw_line[i..].find("*/") {
                    let end_idx = i + rel;
                    if comment_standalone {
                        comment_buf.push(raw_line[i..end_idx + 2].to_string());
                        let rest = &raw_line[end_idx + 2..];
                        if rest.trim().is_empty() || rest.trim_start().starts_with("/*") {
                            let label = clean_section_comment(&comment_buf.join("\n"));
                            if !label.is_empty() {
                                sections.push((label, comment_start, lineno));
                            }
                        }
                        comment_buf.clear();
                        comment_standalone = false;
                    }
                    in_comment = false;
                    i = end_idx + 2;
                    continue;
                }
                if comment_standalone {
                    comment_buf.push(raw_line[i..].to_string());
                }
                break;
            }

            let ch = raw_line[i..].chars().next().unwrap();
            let ch_len = ch.len_utf8();
            let in_selector_ctx = block_stack.is_empty() || block_stack.last() == Some(&"container");

            if let Some(q) = in_quote {
                if ch == '\\' && i + 1 < n {
                    let nxt = raw_line[i + 1..].chars().next().unwrap();
                    let step = 1 + nxt.len_utf8();
                    if in_selector_ctx {
                        seg_chars.push_str(&raw_line[i..i + step]);
                    }
                    i += step;
                    continue;
                }
                if in_selector_ctx {
                    seg_chars.push(ch);
                }
                if ch == q {
                    in_quote = None;
                }
                i += ch_len;
                continue;
            }

            if ch == '/' && raw_line[i + 1..].starts_with('*') {
                let is_standalone = block_stack.is_empty()
                    && header_segs.is_empty()
                    && !line_had_code
                    && seg_chars.trim().is_empty();
                if let Some(rel) = raw_line[i + 2..].find("*/") {
                    let end_idx = i + 2 + rel;
                    if is_standalone && raw_line[end_idx + 2..].trim().is_empty() {
                        let label = clean_section_comment(&raw_line[i..end_idx + 2]);
                        if !label.is_empty() {
                            sections.push((label, lineno, lineno));
                        }
                    }
                    i = end_idx + 2;
                    continue;
                }
                in_comment = true;
                comment_start = lineno;
                comment_standalone = is_standalone;
                if is_standalone {
                    comment_buf = vec![raw_line[i..].to_string()];
                }
                break;
            }

            if ch == '\'' || ch == '"' {
                line_had_code = true;
                in_quote = Some(ch);
                if in_selector_ctx {
                    seg_chars.push(ch);
                }
                i += ch_len;
                continue;
            }

            if ch == '{' {
                line_had_code = true;
                if !seg_chars.is_empty() {
                    header_segs.push((std::mem::take(&mut seg_chars), lineno));
                }
                let header = normalize_header(
                    &header_segs.iter().map(|(seg, _)| seg.as_str()).collect::<Vec<_>>().join(" "),
                );
                let start_line = header_segs
                    .iter()
                    .find(|(seg, _)| !seg.trim().is_empty())
                    .map(|(_, sl)| *sl)
                    .unwrap_or(lineno);
                if in_selector_ctx && !header.is_empty() {
                    if header.starts_with('@') {
                        let kind = if css_container_at_re().is_match(&header) { "container" } else { "decl" };
                        block_stack.push(kind);
                        if css_outline_at_re().is_match(&header) {
                            open_blocks.push(Some(("at-rule", header, start_line)));
                        } else {
                            open_blocks.push(None);
                        }
                    } else {
                        for (seg, seg_line) in &header_segs {
                            for el_id in extract_ids_from_unquoted(seg) {
                                let sig = (el_id.clone(), *seg_line);
                                if seen_id_locs.insert(sig.clone()) {
                                    id_selectors.push(sig);
                                }
                            }
                        }
                        block_stack.push("decl");
                        open_blocks.push(Some(("rule", header, start_line)));
                    }
                } else {
                    block_stack.push("decl");
                    open_blocks.push(None);
                }
                header_segs.clear();
                i += ch_len;
                continue;
            }

            if ch == '}' {
                line_had_code = true;
                header_segs.clear();
                seg_chars.clear();
                block_stack.pop();
                if let Some(Some((bkind, bheader, bstart))) = open_blocks.pop() {
                    if bkind == "at-rule" {
                        at_rules.push((bheader, bstart, lineno));
                    } else {
                        rules.push((bheader, bstart, lineno));
                    }
                }
                i += ch_len;
                continue;
            }

            if ch == ';' {
                line_had_code = true;
                if in_selector_ctx {
                    header_segs.clear();
                    seg_chars.clear();
                }
                i += ch_len;
                continue;
            }

            if !ch.is_whitespace() {
                line_had_code = true;
            }
            if in_selector_ctx {
                seg_chars.push(ch);
            }
            i += ch_len;
        }

        let in_selector_ctx = block_stack.is_empty() || block_stack.last() == Some(&"container");
        if in_selector_ctx && !seg_chars.is_empty() {
            header_segs.push((seg_chars, lineno));
        }
    }

    (id_selectors, sections, at_rules, rules)
}

/// Return deduplicated (id, lineno) pairs for CSS `#id` selectors, ignoring hex colors.
pub fn extract_css_id_selectors(lines: &[String]) -> Vec<(String, usize)> {
    let (id_selectors, _, _, _) = scan_css(lines);
    id_selectors
}

/// Extract section comments, block at-rules, and selectors with line ranges from CSS.
pub fn outline_css(lines: &[String], detail: &str) -> Vec<OutlineItem> {
    outline_css_views(lines, &[detail]).pop().unwrap()
}

pub(crate) fn outline_css_views(lines: &[String], details: &[&str]) -> Vec<Vec<OutlineItem>> {
    let (_, sections, at_rules, rules) = scan_css(lines);
    details.iter().map(|detail| outline_rules(&sections, &at_rules, &rules, detail)).collect()
}

fn outline_rules(
    sections: &[(String, usize, usize)], at_rules: &[(String, usize, usize)],
    rules: &[(String, usize, usize)], detail: &str,
) -> Vec<OutlineItem> {
    let mut items = Vec::new();

    if detail == "structure" || detail == "docs" {
        for (label, start_line, end_line) in sections {
            items.push(OutlineItem::new("section", label.as_str(), *start_line, *end_line));
        }
    }

    for (header, start_line, end_line) in at_rules {
        items.push(OutlineItem::new("at-rule", cap_label(header, MAX_LABEL_LEN), *start_line, *end_line));
    }

    if detail == "docs" || rules.len() <= SMALL_CSS_RULE_LIMIT {
        for (header, start_line, end_line) in rules {
            items.push(OutlineItem::new("selector", cap_label(header, MAX_LABEL_LEN), *start_line, *end_line));
        }
    } else {
        let mut seen_ids: HashSet<String> = HashSet::new();
        let mut matched_rules: Vec<OutlineItem> = Vec::new();
        for (header, start_line, end_line) in rules {
            if is_root_selector(header) {
                matched_rules.push(OutlineItem::new("selector", cap_label(header, MAX_LABEL_LEN), *start_line, *end_line));
                continue;
            }
            let ids = extract_ids_from_unquoted(header);
            if ids.is_empty() {
                continue;
            }
            if ids.iter().any(|el_id| !seen_ids.contains(el_id)) {
                for el_id in ids {
                    seen_ids.insert(el_id);
                }
                matched_rules.push(OutlineItem::new("selector", cap_label(header, MAX_LABEL_LEN), *start_line, *end_line));
            }
        }
        if !matched_rules.is_empty() {
            items.extend(matched_rules);
        } else if items.is_empty() {
            for (header, start_line, end_line) in rules {
                items.push(OutlineItem::new("selector", cap_label(header, MAX_LABEL_LEN), *start_line, *end_line));
            }
        }
    }

    items.sort_by_key(|item| (item.start_line, item.end_line));
    items
}
