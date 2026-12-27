use regex::Regex;
use std::sync::OnceLock;

fn find_script_close_raw(src: &str, start: usize) -> Option<(usize, usize)> {
    let bytes = src.as_bytes();
    let n = bytes.len();
    let mut i = start;
    while i + 8 < n {
        if bytes[i] == b'<'
            && bytes[i + 1] == b'/'
            && bytes[i + 2..i + 8].eq_ignore_ascii_case(b"script")
        {
            let mut j = i + 8;
            while j < n && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if bytes.get(j) == Some(&b'>') {
                return Some((i, j + 1));
            }
        }
        i += 1;
    }
    None
}

pub(crate) fn find_script_close(src: &str, start: usize) -> Option<(usize, usize)> {
    let bytes = src.as_bytes();
    let n = bytes.len();
    let mut i = start;
    let mut in_str: Option<u8> = None;
    let mut in_line_comment = false;
    let mut in_block_comment = false;
    let mut prev_tok = String::new();
    while i < n {
        let b = bytes[i];
        if in_line_comment {
            if b == b'\n' {
                in_line_comment = false;
            }
            i += 1;
            continue;
        }
        if in_block_comment {
            if b == b'*' && bytes.get(i + 1) == Some(&b'/') {
                in_block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if let Some(q) = in_str {
            if b == b'\\' && i + 1 < n {
                i += 2;
                continue;
            }
            if b == q {
                in_str = None;
                prev_tok.clear();
                prev_tok.push(q as char);
            }
            i += 1;
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            in_line_comment = true;
            i += 2;
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            in_block_comment = true;
            i += 2;
            continue;
        }
        if b == b'/' {
            let regex_end = crate::parsers::js_source::regex_literal_end(src, i, &prev_tok);
            if regex_end > i {
                i = regex_end;
                prev_tok.clear();
                prev_tok.push(')');
                continue;
            }
        }
        if matches!(b, b'\'' | b'"' | b'`') {
            in_str = Some(b);
            i += 1;
            continue;
        }
        if b == b'<'
            && bytes.get(i + 1) == Some(&b'/')
            && n >= i + 8
            && bytes[i + 2..i + 8].eq_ignore_ascii_case(b"script")
        {
            let mut j = i + 8;
            while j < n && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if bytes.get(j) == Some(&b'>') {
                return Some((i, j + 1));
            }
        }
        i += crate::parsers::js_source::update_prev_tok(bytes, i, &mut prev_tok);
    }
    find_script_close_raw(src, start)
}

pub(crate) fn script_open() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?is)<script\b(?P<attrs>(?:"[^"]*"|'[^']*'|[^'">])*)>"#).unwrap())
}
fn html_comment() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?s)<!--.*?-->").unwrap())
}
fn external_script() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\bsrc\s*=").unwrap())
}

pub fn vue_script_lines(src: &str) -> Vec<String> {
    let normalized = if src.contains('\r') {
        std::borrow::Cow::Owned(src.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        std::borrow::Cow::Borrowed(src)
    };
    let masked = html_comment().replace_all(normalized.as_ref(), |caps: &regex::Captures| {
        caps[0].chars().map(|c| if c == '\n' { '\n' } else { ' ' }).collect::<String>()
    });
    let src = masked.as_ref();
    let mut lines: Vec<Vec<char>> = if src.is_empty() {
        Vec::new()
    } else {
        src.strip_suffix('\n')
            .unwrap_or(src)
            .split('\n')
            .map(|line| vec![' '; line.chars().count()])
            .collect()
    };
    let mut offset = 0usize;
    let mut line_index = 0usize;
    let mut cursor = 0usize;
    while let Some(open) = script_open().captures_at(src, cursor) {
        let full = open.get(0).unwrap();
        let attrs = open.name("attrs").map(|m| m.as_str()).unwrap_or("");
        let body_start = full.end();
        let Some((body_end, close_end)) = find_script_close(src, body_start) else {
            break;
        };
        cursor = close_end;
        if external_script().is_match(attrs) {
            continue;
        }
        line_index += src[offset..body_start].bytes().filter(|b| *b == b'\n').count();
        offset = body_start;
        let line_start = src[..body_start].rfind('\n').map(|i| i + 1).unwrap_or(0);
        let column = src[line_start..body_start].chars().count();
        for (i, part) in src[body_start..body_end].split('\n').enumerate() {
            let index = line_index + i;
            if !part.is_empty() && index < lines.len() {
                let col = if i == 0 { column } else { 0 };
                let part_chars: Vec<char> = part.chars().collect();
                let target = &mut lines[index];
                if col + part_chars.len() > target.len() {
                    target.resize(col + part_chars.len(), ' ');
                }
                for (j, ch) in part_chars.into_iter().enumerate() {
                    target[col + j] = ch;
                }
            }
        }
    }
    lines.into_iter().map(|chars| chars.into_iter().collect()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vue_script_ignores_script_close_inside_string_and_normalizes_crlf() {
        let sfc = "<script setup>\r\nconst tag = \"</script>\";\r\nfetch(\"/api/real\");\r\n</script>\r\n";
        let lines = vue_script_lines(sfc);
        assert!(lines.iter().any(|l| l.contains("/api/real")), "{lines:?}");
        assert!(lines.iter().all(|l| !l.contains('\r')), "{lines:?}");
    }

    #[test]
    fn vue_script_handles_regex_with_quotes_and_script_close() {
        let sfc = "<script setup>\nconst hasQ = /'/.test(s);\nconst arrowQ = (x) => /'/.test(x);\nconst closeRe = /<\\/script>/;\nconst escaped = /\\/a/;\nfetch(\"/api/after-regex\");\n</script>\n<script>\nfetch(\"/api/second\");\n</script>\n";
        let lines = vue_script_lines(sfc);
        assert!(lines.iter().any(|l| l.contains("/api/after-regex")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("/api/second")), "{lines:?}");
    }

    #[test]
    fn vue_script_falls_back_to_raw_close_on_unclosed_quote() {
        let sfc = "<script>\nconst broken = 'unterminated\nfetch(\"/api/first\");\n</script>\n<script>\nfetch(\"/api/next\");\n</script>\n";
        let lines = vue_script_lines(sfc);
        assert!(lines.iter().any(|l| l.contains("/api/first")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("/api/next")), "{lines:?}");
    }
}
