use regex::Regex;
use std::sync::OnceLock;

fn script_block() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?is)<script\b(?P<attrs>[^>]*)>(?P<body>.*?)</script\s*>").unwrap())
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
    let masked = html_comment().replace_all(src, |caps: &regex::Captures| {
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
    for script in script_block().captures_iter(src) {
        let attrs = script.name("attrs").map(|m| m.as_str()).unwrap_or("");
        if external_script().is_match(attrs) {
            continue;
        }
        let body = script.name("body").unwrap();
        let start = body.start();
        line_index += src[offset..start].bytes().filter(|b| *b == b'\n').count();
        offset = start;
        let line_start = src[..start].rfind('\n').map(|i| i + 1).unwrap_or(0);
        let column = src[line_start..start].chars().count();
        for (i, part) in body.as_str().split('\n').enumerate() {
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
