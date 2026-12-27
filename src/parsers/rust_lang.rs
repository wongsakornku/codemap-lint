use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::cache::FileCache;
use crate::discovery::rel_path;
use crate::models::{LayerFacts, Location, OutlineItem};

pub const RUST_NON_CALLS: &[&str] = &[
    "if", "while", "for", "match", "loop", "return", "fn", "let", "mut", "pub", "struct", "enum",
    "trait", "impl", "mod", "use", "where", "async", "await", "move", "unsafe", "extern", "type",
    "const", "static", "ref", "in", "as", "else", "break", "continue", "crate", "super", "self",
    "Self", "macro_rules", "gen",
];

const ITEM_QUALIFIERS: &[&str] = &["async", "unsafe", "default", "gen"];
const ENV_FN_NAMES: &[&str] = &["var", "var_os"];
const ENV_MACROS: &[&str] = &["env", "option_env"];

fn is_ident_start(ch: char) -> bool {
    ch == '_' || ch.is_ascii_alphabetic()
}

fn is_ident_part(ch: char) -> bool {
    is_ident_start(ch) || ch.is_ascii_digit()
}

pub fn is_rust_identifier(word: &str) -> bool {
    let body = word.strip_prefix("r#").unwrap_or(word);
    let mut chars = body.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    is_ident_start(first) && chars.all(is_ident_part)
}

fn decode_rust_escapes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('\\') => out.push('\\'),
            Some('"') => out.push('"'),
            Some('\'') => out.push('\''),
            Some('0') => out.push('\0'),
            Some('x') => {
                let h1 = chars.next();
                let h2 = chars.next();
                if let (Some(a), Some(b)) = (h1, h2) {
                    let buf: String = [a, b].into_iter().collect();
                    if let Ok(code) = u8::from_str_radix(&buf, 16) {
                        out.push(code as char);
                        continue;
                    }
                    out.push_str("\\x");
                    out.push_str(&buf);
                } else {
                    out.push_str("\\x");
                    if let Some(a) = h1 {
                        out.push(a);
                    }
                }
            }
            Some('u') if chars.peek() == Some(&'{') => {
                chars.next();
                let mut hex = String::new();
                while let Some(&c) = chars.peek() {
                    chars.next();
                    if c == '}' {
                        break;
                    }
                    if c != '_' {
                        hex.push(c);
                    }
                }
                if let Ok(code) = u32::from_str_radix(&hex, 16)
                    && let Some(decoded) = char::from_u32(code)
                {
                    out.push(decoded);
                } else {
                    out.push_str("\\u{");
                    out.push_str(&hex);
                    out.push('}');
                }
            }
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

fn strip_raw_string(text: &str) -> Option<&str> {
    let rest = text
        .strip_prefix("br")
        .or_else(|| text.strip_prefix("cr"))
        .or_else(|| text.strip_prefix('r'))?;
    let hashes = rest.bytes().take_while(|&b| b == b'#').count();
    let after_hashes = &rest[hashes..];
    let inner_and_close = after_hashes.strip_prefix('"')?;
    let suffix = format!("\"{}", "#".repeat(hashes));
    inner_and_close.strip_suffix(&suffix)
}

#[derive(Clone, Debug)]
pub struct RustToken {
    pub text: String,
    pub line: usize,
}

impl RustToken {
    pub fn string(&self) -> Option<String> {
        let text = self.text.as_str();
        if text.len() < 2 {
            return None;
        }
        if let Some(raw) = strip_raw_string(text) {
            return Some(raw.to_string());
        }
        if let Some(inner) = text.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
            return Some(decode_rust_escapes(inner));
        }
        if let Some(inner) = text
            .strip_prefix("b\"")
            .or_else(|| text.strip_prefix("c\""))
            .and_then(|s| s.strip_suffix('"'))
        {
            return Some(decode_rust_escapes(inner));
        }
        None
    }
}

#[derive(Clone, Debug)]
pub struct RustDeclaration {
    pub kind: String,
    pub name: String,
    pub start: usize,
    pub end: usize,
    pub name_index: usize,
}

#[derive(Clone, Debug)]
pub struct RustUse {
    pub path: String,
    pub alias: String,
    pub line: usize,
}

fn scan_raw_string_end(bytes: &[u8], i: usize, prefix_len: usize) -> Option<usize> {
    let n = bytes.len();
    let mut j = i + prefix_len;
    let mut hashes = 0usize;
    while j < n && bytes[j] == b'#' {
        hashes += 1;
        j += 1;
    }
    if j >= n || bytes[j] != b'"' {
        return None;
    }
    j += 1;
    while j < n {
        let Some(rel) = memchr::memchr(b'"', &bytes[j..]) else {
            return Some(n);
        };
        j += rel;
        let mut k = 0usize;
        while k < hashes && j + 1 + k < n && bytes[j + 1 + k] == b'#' {
            k += 1;
        }
        if k == hashes {
            return Some(j + 1 + hashes);
        }
        j += 1;
    }
    Some(n)
}

fn scan_normal_string_end(bytes: &[u8], start_quote: usize) -> usize {
    let n = bytes.len();
    let mut j = start_quote + 1;
    while j < n {
        if bytes[j] == b'\\' && j + 1 < n {
            // Advance past the escaped UTF-8 char safely.
            j += 1;
            j += char_len_at(bytes, j);
            continue;
        }
        if bytes[j] == b'"' {
            return j + 1;
        }
        j += 1;
    }
    n
}

fn char_len_at(bytes: &[u8], idx: usize) -> usize {
    if idx >= bytes.len() {
        return 0;
    }
    let b = bytes[idx];
    if b < 0x80 {
        1
    } else if b < 0xE0 {
        2.min(bytes.len() - idx)
    } else if b < 0xF0 {
        3.min(bytes.len() - idx)
    } else {
        4.min(bytes.len() - idx)
    }
}

fn scan_char_literal_end(source: &str, start_quote: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let n = bytes.len();
    let j = start_quote + 1;
    if j >= n || bytes[j] == b'\n' {
        return None;
    }
    if bytes[j] == b'\\' {
        let mut k = j;
        while k < n && bytes[k] != b'\n' && bytes[k] != b'\'' {
            if bytes[k] == b'\\' && k + 1 < n {
                k += 1;
                k += char_len_at(bytes, k);
                continue;
            }
            k += char_len_at(bytes, k);
        }
        if k < n && bytes[k] == b'\'' {
            return Some(k + 1);
        }
        return None;
    }
    let clen = char_len_at(bytes, j);
    if j + clen < n && bytes[j + clen] == b'\'' {
        return Some(j + clen + 1);
    }
    None
}

fn count_newlines(slice: &str) -> usize {
    memchr::memchr_iter(b'\n', slice.as_bytes()).count()
}

fn matching_close(ch: char) -> Option<char> {
    match ch {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        _ => None,
    }
}

pub struct RustSource {
    pub tokens: Vec<RustToken>,
    pub closes: HashMap<usize, usize>,
}

impl RustSource {
    pub fn from_parts(tokens: Vec<RustToken>, closes: HashMap<usize, usize>) -> Self {
        Self { tokens, closes }
    }

    pub fn new(source: &str) -> Self {
        let bytes = source.as_bytes();
        let n = bytes.len();
        let mut tokens: Vec<RustToken> = Vec::with_capacity(n / 6);
        let mut closes: HashMap<usize, usize> = HashMap::with_capacity(n / 32);
        let mut stack: Vec<(char, usize)> = Vec::with_capacity(64);
        let mut i = 0usize;
        let mut line = 1usize;

        while i < n {
            let b = bytes[i];
            if b == b' ' || b == b'\t' || b == b'\r' {
                i += 1;
                continue;
            }
            if b == b'\n' {
                line += 1;
                i += 1;
                continue;
            }

            // Comments (including nested block comments)
            if b == b'/' && i + 1 < n {
                let nxt = bytes[i + 1];
                if nxt == b'/' {
                    i += 2;
                    if let Some(rel) = memchr::memchr(b'\n', &bytes[i..]) {
                        i += rel;
                    } else {
                        i = n;
                    }
                    continue;
                }
                if nxt == b'*' {
                    let mut depth = 1usize;
                    let mut j = i + 2;
                    while j < n && depth > 0 {
                        if bytes[j] == b'\n' {
                            line += 1;
                            j += 1;
                        } else if bytes[j] == b'/' && j + 1 < n && bytes[j + 1] == b'*' {
                            depth += 1;
                            j += 2;
                        } else if bytes[j] == b'*' && j + 1 < n && bytes[j + 1] == b'/' {
                            depth -= 1;
                            j += 2;
                        } else {
                            j += 1;
                        }
                    }
                    i = j;
                    continue;
                }
            }

            // Raw / byte / c-string literals
            if (b == b'b' || b == b'c') && i + 1 < n && bytes[i + 1] == b'r'
                && let Some(end) = scan_raw_string_end(bytes, i, 2)
            {
                let tok = &source[i..end];
                tokens.push(RustToken { text: tok.to_string(), line });
                line += count_newlines(tok);
                i = end;
                continue;
            }
            if (b == b'b' || b == b'c') && i + 1 < n && bytes[i + 1] == b'"' {
                let end = scan_normal_string_end(bytes, i + 1);
                let tok = &source[i..end];
                tokens.push(RustToken { text: tok.to_string(), line });
                line += count_newlines(tok);
                i = end;
                continue;
            }
            if b == b'b' && i + 1 < n && bytes[i + 1] == b'\''
                && let Some(end) = scan_char_literal_end(source, i + 1)
            {
                tokens.push(RustToken { text: source[i..end].to_string(), line });
                i = end;
                continue;
            }
            if b == b'r' {
                if let Some(end) = scan_raw_string_end(bytes, i, 1) {
                    let tok = &source[i..end];
                    tokens.push(RustToken { text: tok.to_string(), line });
                    line += count_newlines(tok);
                    i = end;
                    continue;
                }
                if i + 2 < n && bytes[i + 1] == b'#' && is_ident_start(bytes[i + 2] as char) {
                    let mut j = i + 3;
                    while j < n && bytes[j].is_ascii() && is_ident_part(bytes[j] as char) {
                        j += 1;
                    }
                    tokens.push(RustToken { text: source[i..j].to_string(), line });
                    i = j;
                    continue;
                }
            }

            // Normal string literal
            if b == b'"' {
                let end = scan_normal_string_end(bytes, i);
                let tok = &source[i..end];
                tokens.push(RustToken { text: tok.to_string(), line });
                line += count_newlines(tok);
                i = end;
                continue;
            }

            // Char literal vs lifetime
            if b == b'\'' {
                if let Some(end) = scan_char_literal_end(source, i) {
                    tokens.push(RustToken { text: source[i..end].to_string(), line });
                    i = end;
                    continue;
                }
                if i + 1 < n && bytes[i + 1].is_ascii() && is_ident_start(bytes[i + 1] as char) {
                    let mut j = i + 2;
                    while j < n && bytes[j].is_ascii() && is_ident_part(bytes[j] as char) {
                        j += 1;
                    }
                    tokens.push(RustToken { text: source[i..j].to_string(), line });
                    i = j;
                    continue;
                }
                tokens.push(RustToken { text: "'".to_string(), line });
                i += 1;
                continue;
            }

            // Identifiers / keywords
            if b.is_ascii() && is_ident_start(b as char) {
                let mut j = i + 1;
                while j < n && bytes[j].is_ascii() && is_ident_part(bytes[j] as char) {
                    j += 1;
                }
                tokens.push(RustToken { text: source[i..j].to_string(), line });
                i = j;
                continue;
            }

            // Numbers
            if b.is_ascii_digit() {
                let mut j = i + 1;
                while j < n && bytes[j].is_ascii() && (is_ident_part(bytes[j] as char) || bytes[j] == b'.') {
                    if bytes[j] == b'.' && j + 1 < n && bytes[j + 1] == b'.' {
                        break;
                    }
                    j += 1;
                }
                tokens.push(RustToken { text: source[i..j].to_string(), line });
                i = j;
                continue;
            }

            // Multi-character operators
            if i + 1 < n {
                let pair = &bytes[i..i + 2];
                if pair == b"::" || pair == b"->" || pair == b"=>" {
                    tokens.push(RustToken { text: source[i..i + 2].to_string(), line });
                    i += 2;
                    continue;
                }
            }

            // UTF-8 safe single-char token
            let clen = char_len_at(bytes, i);
            let ch_str = &source[i..i + clen];
            if let Some(ch) = ch_str.chars().next() {
                if let Some(close_ch) = matching_close(ch) {
                    stack.push((close_ch, tokens.len()));
                } else if stack.last().is_some_and(|&(expected, _)| expected == ch) {
                    let (_, open_idx) = stack.pop().unwrap();
                    closes.insert(open_idx, tokens.len());
                }
            }
            tokens.push(RustToken { text: ch_str.to_string(), line });
            i += clen;
        }

        Self { tokens, closes }
    }

    pub fn text(&self, index: usize) -> &str {
        self.tokens.get(index).map_or("", |t| t.text.as_str())
    }

    pub fn line(&self, index: usize) -> usize {
        self.tokens.get(index).map_or(0, |t| t.line)
    }

    pub fn string(&self, start: usize, end: usize) -> Option<String> {
        if end == start + 1 {
            return self.tokens.get(start).and_then(RustToken::string);
        }
        None
    }

    pub fn parts(&self, open_index: usize) -> Vec<(usize, usize)> {
        let Some(&end) = self.closes.get(&open_index) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut start = open_index + 1;
        let mut i = start;
        let mut angle_depth = 0usize;
        while i < end {
            let tok = self.text(i);
            if matches!(tok, "(" | "[" | "{")
                && let Some(&close_idx) = self.closes.get(&i)
            {
                i = close_idx + 1;
                continue;
            }
            if tok == "<" {
                angle_depth += 1;
            } else if tok == ">" && angle_depth > 0 {
                angle_depth -= 1;
            } else if tok == "," && angle_depth == 0 {
                if i > start {
                    out.push((start, i));
                }
                start = i + 1;
            }
            i += 1;
        }
        if end > start {
            out.push((start, end));
        }
        out
    }

    pub fn skip_generics(&self, idx: usize, stop: usize) -> usize {
        if idx >= stop || self.text(idx) != "<" {
            return idx;
        }
        let mut depth = 0usize;
        let mut i = idx;
        while i < stop {
            let t = self.text(i);
            if t == "<" {
                depth += 1;
            } else if t == ">" {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            } else if t == "{" || t == ";" {
                return idx;
            } else if matches!(t, "(" | "[")
                && let Some(&close_idx) = self.closes.get(&i)
            {
                i = close_idx + 1;
                continue;
            }
            i += 1;
        }
        idx
    }

    fn find_block_or_semi(&self, idx: usize, stop: usize) -> (Option<usize>, usize) {
        let mut i = idx;
        while i < stop {
            let t = self.text(i);
            if t == "{" {
                return (Some(i), self.closes.get(&i).copied().unwrap_or(i));
            }
            if t == ";" {
                return (None, i);
            }
            if matches!(t, "(" | "[")
                && let Some(&close_idx) = self.closes.get(&i)
            {
                i = close_idx + 1;
                continue;
            }
            i += 1;
        }
        let fallback = if stop > 0 {
            (stop - 1).min(self.tokens.len().saturating_sub(1))
        } else {
            0
        };
        (None, fallback)
    }

    fn parse_type_name(&self, idx: usize, stop: usize) -> (String, usize, usize) {
        let mut i = idx;
        let mut last_name = String::new();
        let mut last_name_idx = idx;
        while i < stop {
            let t = self.text(i);
            if t == "&" {
                i += 1;
                if i < stop && self.text(i).starts_with('\'') {
                    i += 1;
                }
                if i < stop && self.text(i) == "mut" {
                    i += 1;
                }
                continue;
            }
            if matches!(t, "crate" | "super" | "self") || is_rust_identifier(t) {
                last_name = t.to_string();
                last_name_idx = i;
                i += 1;
                if i < stop && self.text(i) == "::" {
                    i += 1;
                    continue;
                }
                if i < stop && self.text(i) == "<" {
                    i = self.skip_generics(i, stop);
                }
                break;
            }
            break;
        }
        (last_name, last_name_idx, i)
    }

    fn skip_attributes(&self, idx: usize, stop: usize) -> usize {
        let mut i = idx;
        while i < stop && self.text(i) == "#" {
            if i + 1 < stop && self.text(i + 1) == "["
                && let Some(&close_idx) = self.closes.get(&(i + 1))
            {
                i = close_idx + 1;
                continue;
            }
            if i + 2 < stop
                && self.text(i + 1) == "!"
                && self.text(i + 2) == "["
                && let Some(&close_idx) = self.closes.get(&(i + 2))
            {
                i = close_idx + 1;
                continue;
            }
            break;
        }
        i
    }

    fn skip_prefixes(&self, idx: usize, stop: usize) -> usize {
        let mut i = idx;
        while i < stop {
            let t = self.text(i);
            if t == "#" {
                let next = self.skip_attributes(i, stop);
                if next > i {
                    i = next;
                    continue;
                }
            }
            if t == "pub" {
                i += 1;
                if i < stop && self.text(i) == "("
                    && let Some(&close_idx) = self.closes.get(&i)
                {
                    i = close_idx + 1;
                }
                continue;
            }
            if t == "const" {
                if i + 1 < stop && matches!(self.text(i + 1), "fn" | "unsafe") {
                    i += 1;
                    continue;
                }
                break;
            }
            if ITEM_QUALIFIERS.contains(&t) {
                i += 1;
                continue;
            }
            if t == "extern" {
                i += 1;
                if i < stop && self.tokens.get(i).and_then(RustToken::string).is_some() {
                    i += 1;
                }
                continue;
            }
            break;
        }
        i
    }

    pub fn declarations(&self) -> Vec<RustDeclaration> {
        let mut out = Vec::new();
        self.scan_decls(0, self.tokens.len(), None, &mut out);
        out
    }

    fn scan_decls(&self, start: usize, stop: usize, owner: Option<&str>, out: &mut Vec<RustDeclaration>) {
        let mut i = start;
        while i < stop {
            let decl_start = i;
            let j = self.skip_prefixes(i, stop);
            if j >= stop {
                break;
            }
            let tok = self.text(j);
            let item_start = self.skip_attributes(i, stop);
            if item_start >= stop {
                break;
            }

            if tok == "fn" && j + 1 < stop && is_rust_identifier(self.text(j + 1)) {
                let name_idx = j + 1;
                let fn_name = self.text(name_idx);
                let (_, end_idx) = self.find_block_or_semi(name_idx + 1, stop);
                let (kind, full_name) = match owner {
                    Some(own) => ("method", format!("{own}::{fn_name}")),
                    None => ("fn", fn_name.to_string()),
                };
                out.push(RustDeclaration {
                    kind: kind.to_string(),
                    name: full_name,
                    start: item_start,
                    end: end_idx,
                    name_index: name_idx,
                });
                i = end_idx + 1;
                continue;
            }

            if matches!(tok, "struct" | "enum" | "union") && j + 1 < stop && is_rust_identifier(self.text(j + 1)) {
                let name_idx = j + 1;
                let (_, end_idx) = self.find_block_or_semi(name_idx + 1, stop);
                out.push(RustDeclaration {
                    kind: tok.to_string(),
                    name: self.text(name_idx).to_string(),
                    start: item_start,
                    end: end_idx,
                    name_index: name_idx,
                });
                i = end_idx + 1;
                continue;
            }

            if tok == "trait" && j + 1 < stop && is_rust_identifier(self.text(j + 1)) {
                let name_idx = j + 1;
                let trait_name = self.text(name_idx).to_string();
                let (brace_idx, end_idx) = self.find_block_or_semi(name_idx + 1, stop);
                out.push(RustDeclaration {
                    kind: "trait".to_string(),
                    name: trait_name.clone(),
                    start: item_start,
                    end: end_idx,
                    name_index: name_idx,
                });
                if let Some(b_idx) = brace_idx
                    && end_idx > b_idx
                {
                    self.scan_decls(b_idx + 1, end_idx, Some(&trait_name), out);
                }
                i = end_idx + 1;
                continue;
            }

            if tok == "impl" {
                let k = self.skip_generics(j + 1, stop);
                let (first_name, first_idx, after_first) = self.parse_type_name(k, stop);
                let (impl_name, owner_name, name_idx, scan_from) =
                    if after_first < stop && self.text(after_first) == "for" {
                        let target_start = after_first + 1;
                        let (second_name, second_idx, after_second) = self.parse_type_name(target_start, stop);
                        let label = if !first_name.is_empty() && !second_name.is_empty() {
                            format!("{first_name} for {second_name}")
                        } else if !second_name.is_empty() {
                            second_name.clone()
                        } else {
                            first_name.clone()
                        };
                        let idx = if !second_name.is_empty() { second_idx } else { first_idx };
                        let own = if !second_name.is_empty() { second_name } else { first_name };
                        (label, own, idx, after_second)
                    } else {
                        (first_name.clone(), first_name, first_idx, after_first)
                    };
                let (brace_idx, end_idx) = self.find_block_or_semi(scan_from, stop);
                if !owner_name.is_empty()
                    && let Some(b_idx) = brace_idx
                {
                    out.push(RustDeclaration {
                        kind: "impl".to_string(),
                        name: impl_name,
                        start: item_start,
                        end: end_idx,
                        name_index: name_idx,
                    });
                    if end_idx > b_idx {
                        self.scan_decls(b_idx + 1, end_idx, Some(&owner_name), out);
                    }
                }
                i = end_idx.max(decl_start) + 1;
                continue;
            }

            if tok == "mod" && j + 1 < stop && is_rust_identifier(self.text(j + 1)) {
                let name_idx = j + 1;
                let mod_name = self.text(name_idx).to_string();
                let (brace_idx, end_idx) = self.find_block_or_semi(name_idx + 1, stop);
                out.push(RustDeclaration {
                    kind: "mod".to_string(),
                    name: mod_name,
                    start: item_start,
                    end: end_idx,
                    name_index: name_idx,
                });
                if let Some(b_idx) = brace_idx
                    && end_idx > b_idx
                {
                    self.scan_decls(b_idx + 1, end_idx, None, out);
                }
                i = end_idx + 1;
                continue;
            }

            if tok == "type" && j + 1 < stop && is_rust_identifier(self.text(j + 1)) {
                let name_idx = j + 1;
                let (_, end_idx) = self.find_block_or_semi(name_idx + 1, stop);
                out.push(RustDeclaration {
                    kind: "type".to_string(),
                    name: self.text(name_idx).to_string(),
                    start: item_start,
                    end: end_idx,
                    name_index: name_idx,
                });
                i = end_idx + 1;
                continue;
            }

            if matches!(tok, "const" | "static") && owner.is_none() {
                let mut k = j + 1;
                if tok == "static" && k < stop && self.text(k) == "mut" {
                    k += 1;
                }
                if k < stop && is_rust_identifier(self.text(k)) {
                    let (_, end_idx) = self.find_block_or_semi(k + 1, stop);
                    out.push(RustDeclaration {
                        kind: tok.to_string(),
                        name: self.text(k).to_string(),
                        start: item_start,
                        end: end_idx,
                        name_index: k,
                    });
                    i = end_idx + 1;
                    continue;
                }
            }

            if tok == "macro_rules"
                && j + 2 < stop
                && self.text(j + 1) == "!"
                && is_rust_identifier(self.text(j + 2))
            {
                let name_idx = j + 2;
                let mut end_idx = name_idx + 1;
                if end_idx < stop
                    && let Some(&close_idx) = self.closes.get(&end_idx)
                {
                    end_idx = close_idx;
                }
                out.push(RustDeclaration {
                    kind: "macro".to_string(),
                    name: self.text(name_idx).to_string(),
                    start: item_start,
                    end: end_idx,
                    name_index: name_idx,
                });
                i = end_idx + 1;
                continue;
            }

            if let Some(&close_idx) = self.closes.get(&j) {
                i = close_idx + 1;
            } else {
                i = j.max(decl_start) + 1;
            }
        }
    }

    pub fn uses(&self) -> Vec<RustUse> {
        let mut out = Vec::new();
        let n = self.tokens.len();
        let mut i = 0usize;
        while i < n {
            if self.text(i) == "use" && self.text(i + 1) != "<" {
                let use_line = self.line(i);
                let mut semi = i + 1;
                let mut aborted = false;
                while semi < n && self.text(semi) != ";" {
                    if self.text(semi) == "{" && (semi == 0 || self.text(semi - 1) != "::") {
                        aborted = true;
                        break;
                    }
                    if self.text(semi) != "{"
                        && let Some(&close_idx) = self.closes.get(&semi)
                    {
                        semi = close_idx + 1;
                        continue;
                    }
                    semi += 1;
                }
                if !aborted && semi < n {
                    self.expand_use(i + 1, semi, "", use_line, &mut out);
                    i = semi + 1;
                    continue;
                }
            }
            i += 1;
        }
        out
    }

    fn expand_use(&self, start: usize, stop: usize, prefix: &str, line: usize, out: &mut Vec<RustUse>) {
        let mut i = start;
        let mut parts: Vec<&str> = Vec::new();
        while i < stop {
            let tok = self.text(i);
            if tok == "::" {
                i += 1;
                continue;
            }
            if tok == "{" && self.closes.contains_key(&i) {
                let mut sub = Vec::new();
                if !prefix.is_empty() {
                    sub.push(prefix);
                }
                sub.extend(parts.iter().copied());
                let sub_prefix = sub.join("::");
                for (seg_start, seg_end) in self.parts(i) {
                    self.expand_use(seg_start, seg_end, &sub_prefix, line, out);
                }
                return;
            }
            if tok == "as" && i + 1 < stop {
                let mut sub = Vec::new();
                if !prefix.is_empty() {
                    sub.push(prefix);
                }
                sub.extend(parts.iter().copied());
                let full = sub.join("::");
                if !full.is_empty() {
                    out.push(RustUse {
                        path: full,
                        alias: self.text(i + 1).to_string(),
                        line,
                    });
                }
                return;
            }
            if tok == "*" {
                let mut sub = Vec::new();
                if !prefix.is_empty() {
                    sub.push(prefix);
                }
                sub.extend(parts.iter().copied());
                sub.push("*");
                let full = sub.join("::");
                if !full.is_empty() {
                    out.push(RustUse {
                        path: full,
                        alias: "*".to_string(),
                        line,
                    });
                }
                return;
            }
            if is_rust_identifier(tok) {
                parts.push(tok);
            }
            i += 1;
        }
        if !parts.is_empty() {
            if parts.len() == 1 && parts[0] == "self" {
                if !prefix.is_empty() {
                    let alias = prefix.rsplit("::").next().unwrap_or(prefix).to_string();
                    out.push(RustUse {
                        path: prefix.to_string(),
                        alias,
                        line,
                    });
                }
            } else {
                let mut sub = Vec::new();
                if !prefix.is_empty() {
                    sub.push(prefix);
                }
                sub.extend(parts.iter().copied());
                let full = sub.join("::");
                let alias = full.rsplit("::").next().unwrap_or(&full).to_string();
                out.push(RustUse { path: full, alias, line });
            }
        }
    }
}

pub fn turbofish_call_after(rs: &RustSource, ident_idx: usize) -> bool {
    let after = ident_idx + 1;
    let nxt = rs.text(after);
    if nxt == "(" {
        return true;
    }
    if nxt == "!" && matches!(rs.text(after + 1), "(" | "[" | "{") {
        return true;
    }
    if nxt == "::" && rs.text(after + 1) == "<" {
        let end = rs.skip_generics(after + 1, rs.tokens.len());
        if end > after + 1 && rs.text(end) == "(" {
            return true;
        }
    }
    false
}

pub fn outline_rust_source(rs: &RustSource) -> Vec<OutlineItem> {
    rs.declarations()
        .into_iter()
        .map(|decl| OutlineItem {
            kind: decl.kind,
            name: decl.name,
            start_line: rs.line(decl.start),
            end_line: rs.line(decl.end),
            extra: String::new(),
            suspend: false,
            operators: Vec::new(),
            signature: String::new(),
            doc: String::new(),
            emits: Vec::new(),
        })
        .collect()
}

fn first_non_attr_line(vis: &syn::Visibility, fallback: proc_macro2::Span) -> usize {
    use syn::spanned::Spanned;
    match vis {
        syn::Visibility::Inherited => fallback.start().line,
        _ => vis.span().start().line,
    }
}

fn syn_path_short_name(path: &syn::Path) -> String {
    path.segments
        .last()
        .map(|s| s.ident.to_string())
        .unwrap_or_default()
}

fn syn_type_short_name(ty: &syn::Type) -> String {
    match ty {
        syn::Type::Path(tp) => syn_path_short_name(&tp.path),
        syn::Type::Reference(tr) => syn_type_short_name(&tr.elem),
        syn::Type::Group(tg) => syn_type_short_name(&tg.elem),
        syn::Type::Paren(tp) => syn_type_short_name(&tp.elem),
        _ => String::new(),
    }
}

fn push_syn_item(
    out: &mut Vec<OutlineItem>,
    kind: &str,
    name: String,
    start_line: usize,
    end_line: usize,
) {
    if start_line == 0 || name.is_empty() {
        return;
    }
    out.push(OutlineItem::new(
        kind,
        name,
        start_line,
        end_line.max(start_line),
    ));
}

fn collect_syn_items(items: &[syn::Item], out: &mut Vec<OutlineItem>) {
    use syn::spanned::Spanned;
    for item in items {
        match item {
            syn::Item::Fn(f) => {
                push_syn_item(
                    out,
                    "fn",
                    f.sig.ident.to_string(),
                    first_non_attr_line(&f.vis, f.sig.span()),
                    f.span().end().line,
                );
            }
            syn::Item::Struct(s) => {
                push_syn_item(
                    out,
                    "struct",
                    s.ident.to_string(),
                    first_non_attr_line(&s.vis, s.struct_token.span),
                    s.span().end().line,
                );
            }
            syn::Item::Enum(e) => {
                push_syn_item(
                    out,
                    "enum",
                    e.ident.to_string(),
                    first_non_attr_line(&e.vis, e.enum_token.span),
                    e.span().end().line,
                );
            }
            syn::Item::Union(u) => {
                push_syn_item(
                    out,
                    "union",
                    u.ident.to_string(),
                    first_non_attr_line(&u.vis, u.union_token.span),
                    u.span().end().line,
                );
            }
            syn::Item::Trait(t) => {
                let fallback = t
                    .unsafety
                    .map(|u| u.span)
                    .or_else(|| t.auto_token.map(|a| a.span))
                    .unwrap_or(t.trait_token.span);
                push_syn_item(
                    out,
                    "trait",
                    t.ident.to_string(),
                    first_non_attr_line(&t.vis, fallback),
                    t.span().end().line,
                );
                for ti in &t.items {
                    match ti {
                        syn::TraitItem::Fn(m) => {
                            push_syn_item(
                                out,
                                "method",
                                format!("{}::{}", t.ident, m.sig.ident),
                                m.sig.span().start().line,
                                m.span().end().line,
                            );
                        }
                        syn::TraitItem::Type(ty) => {
                            push_syn_item(
                                out,
                                "type",
                                ty.ident.to_string(),
                                ty.type_token.span.start().line,
                                ty.span().end().line,
                            );
                        }
                        _ => {}
                    }
                }
            }
            syn::Item::Impl(imp) => {
                let self_name = syn_type_short_name(&imp.self_ty);
                let (label, owner) = if let Some((_, trait_path, _)) = &imp.trait_ {
                    let trait_name = syn_path_short_name(trait_path);
                    let label = if !trait_name.is_empty() && !self_name.is_empty() {
                        format!("{trait_name} for {self_name}")
                    } else if !self_name.is_empty() {
                        self_name.clone()
                    } else {
                        trait_name.clone()
                    };
                    let owner = if !self_name.is_empty() {
                        self_name
                    } else {
                        trait_name
                    };
                    (label, owner)
                } else {
                    (self_name.clone(), self_name)
                };
                if !owner.is_empty() {
                    let start = imp
                        .defaultness
                        .map(|d| d.span)
                        .or_else(|| imp.unsafety.map(|u| u.span))
                        .unwrap_or(imp.impl_token.span)
                        .start()
                        .line;
                    push_syn_item(out, "impl", label, start, imp.span().end().line);
                    for ii in &imp.items {
                        match ii {
                            syn::ImplItem::Fn(m) => {
                                let fallback = m
                                    .defaultness
                                    .map(|d| d.span)
                                    .unwrap_or_else(|| m.sig.span());
                                push_syn_item(
                                    out,
                                    "method",
                                    format!("{owner}::{}", m.sig.ident),
                                    first_non_attr_line(&m.vis, fallback),
                                    m.span().end().line,
                                );
                            }
                            syn::ImplItem::Type(ty) => {
                                let fallback = m_default_or(ty.defaultness, ty.type_token.span);
                                push_syn_item(
                                    out,
                                    "type",
                                    ty.ident.to_string(),
                                    first_non_attr_line(&ty.vis, fallback),
                                    ty.span().end().line,
                                );
                            }
                            _ => {}
                        }
                    }
                }
            }
            syn::Item::Mod(m) => {
                let fallback = m.unsafety.map(|u| u.span).unwrap_or(m.mod_token.span);
                push_syn_item(
                    out,
                    "mod",
                    m.ident.to_string(),
                    first_non_attr_line(&m.vis, fallback),
                    m.span().end().line,
                );
                if let Some((_, nested)) = &m.content {
                    collect_syn_items(nested, out);
                }
            }
            syn::Item::Type(t) => {
                push_syn_item(
                    out,
                    "type",
                    t.ident.to_string(),
                    first_non_attr_line(&t.vis, t.type_token.span),
                    t.span().end().line,
                );
            }
            syn::Item::Const(c) => {
                push_syn_item(
                    out,
                    "const",
                    c.ident.to_string(),
                    first_non_attr_line(&c.vis, c.const_token.span),
                    c.span().end().line,
                );
            }
            syn::Item::Static(s) => {
                push_syn_item(
                    out,
                    "static",
                    s.ident.to_string(),
                    first_non_attr_line(&s.vis, s.static_token.span),
                    s.span().end().line,
                );
            }
            syn::Item::Macro(m) => {
                if m.mac.path.is_ident("macro_rules")
                    && let Some(ident) = &m.ident
                {
                    push_syn_item(
                        out,
                        "macro",
                        ident.to_string(),
                        m.mac.path.span().start().line,
                        m.span().end().line,
                    );
                }
            }
            _ => {}
        }
    }
}

fn m_default_or(defaultness: Option<syn::token::Default>, fallback: proc_macro2::Span) -> proc_macro2::Span {
    defaultness.map(|d| d.span).unwrap_or(fallback)
}

/// AST-backed Rust outline using `syn` (pure Rust). Returns `None` on syntax errors so
/// callers can fall back to the tolerant `RustSource` scanner.
pub fn outline_rust_ast(source: &str) -> Option<Vec<OutlineItem>> {
    let file = syn::parse_file(source).ok()?;
    let mut out = Vec::new();
    collect_syn_items(&file.items, &mut out);
    Some(out)
}

pub fn outline_rust(lines: &[String]) -> Vec<OutlineItem> {
    let source = lines.join("\n");
    if let Some(items) = outline_rust_ast(&source) {
        return items;
    }
    let rs = RustSource::new(&source);
    outline_rust_source(&rs)
}

#[allow(clippy::too_many_arguments)]
pub fn find_rust_symbols(
    query: &str,
    files: &[String],
    root: &Path,
    cache: &mut FileCache,
    limit: usize,
    exact: bool,
    case_sensitive: bool,
    covered_locs: &mut HashSet<(String, usize)>,
) -> Value {
    let needle = if case_sensitive {
        query.to_string()
    } else {
        query.to_lowercase()
    };
    let matches = |names: &[&str]| -> bool {
        if exact {
            names.iter().any(|name| {
                if case_sensitive {
                    *name == needle
                } else {
                    name.to_lowercase() == needle
                }
            })
        } else {
            names.iter().any(|name| {
                if case_sensitive {
                    name.contains(&needle)
                } else {
                    name.to_lowercase().contains(&needle)
                }
            })
        }
    };

    let mut definitions: Vec<Value> = Vec::new();
    let mut calls: Vec<Value> = Vec::new();
    let mut imports: Vec<Value> = Vec::new();
    let mut seen: HashSet<(&'static str, String, usize, String)> = HashSet::new();

    for fp in files {
        let rel = rel_path(fp, root);
        let rs = cache.shared_rust(fp);
        let mut decl_names: HashSet<usize> = HashSet::new();

        for decl in rs.declarations() {
            decl_names.insert(decl.name_index);
            let short = decl.name.rsplit("::").next().unwrap_or(&decl.name);
            let raw_name = rs.text(decl.name_index);
            if matches(&[decl.name.as_str(), short, raw_name]) {
                let line = rs.line(decl.start);
                covered_locs.insert((rel.clone(), rs.line(decl.name_index)));
                if seen.insert(("definitions", rel.clone(), line, decl.name.clone())) {
                    covered_locs.insert((rel.clone(), line));
                    definitions.push(json!({
                        "name": decl.name,
                        "file": rel,
                        "line": line,
                        "kind": decl.kind,
                    }));
                }
            }
        }

        for item in rs.uses() {
            let tail = item.path.rsplit("::").next().unwrap_or(&item.path);
            if matches(&[item.path.as_str(), item.alias.as_str(), tail])
                && seen.insert(("imports", rel.clone(), item.line, item.path.clone()))
            {
                covered_locs.insert((rel.clone(), item.line));
                let mut obj = json!({
                    "name": item.path,
                    "file": rel,
                    "line": item.line,
                });
                if !item.alias.is_empty() && item.alias != tail {
                    obj["alias"] = json!(item.alias);
                }
                imports.push(obj);
            }
        }

        let n = rs.tokens.len();
        for (i, tok) in rs.tokens.iter().enumerate() {
            if i + 1 >= n {
                continue;
            }
            if decl_names.contains(&i)
                || RUST_NON_CALLS.contains(&tok.text.as_str())
                || !is_rust_identifier(&tok.text)
                || !turbofish_call_after(&rs, i)
            {
                continue;
            }
            let mut start = i;
            while start >= 2
                && matches!(rs.text(start - 1), "::" | ".")
                && is_rust_identifier(rs.text(start - 2))
            {
                start -= 2;
            }
            let qualified: String = rs.tokens[start..=i].iter().map(|t| t.text.as_str()).collect();
            if rs.text(i + 1) == "!" {
                let bang = format!("{}!", tok.text);
                if matches(&[qualified.as_str(), bang.as_str(), tok.text.as_str()])
                    && seen.insert(("calls", rel.clone(), tok.line, bang.clone()))
                {
                    covered_locs.insert((rel.clone(), tok.line));
                    calls.push(json!({"name": bang, "file": rel, "line": tok.line}));
                }
            } else if matches(&[qualified.as_str(), tok.text.as_str()])
                && seen.insert(("calls", rel.clone(), tok.line, qualified.clone()))
            {
                covered_locs.insert((rel.clone(), tok.line));
                calls.push(json!({"name": qualified, "file": rel, "line": tok.line}));
            }
        }
    }

    let mut truncated = serde_json::Map::new();
    for (key, list) in [
        ("rust_definitions", &mut definitions),
        ("rust_calls", &mut calls),
        ("rust_imports", &mut imports),
    ] {
        if limit > 0 && list.len() > limit {
            truncated.insert(key.to_string(), json!(list.len() - limit));
            list.truncate(limit);
        }
    }
    json!({
        "definitions": definitions,
        "calls": calls,
        "imports": imports,
        "truncated": truncated,
    })
}

pub fn extract_rust_facts(rust_files: &[String], root: &Path, cache: &mut FileCache) -> LayerFacts {
    let mut facts = LayerFacts::default();
    let mut seen: HashMap<String, HashSet<(String, usize)>> = HashMap::new();

    let mut record = |key: String, file: &str, line: usize| {
        if seen.entry(key.clone()).or_default().insert((file.to_string(), line)) {
            facts.env_reads.entry(key).or_default().push(Location {
                file: file.to_string(),
                line,
                enclosing_fn: String::new(),
            });
        }
    };

    cache.prepare_texts(rust_files);
    let candidates: Vec<String> = rust_files
        .iter()
        .filter(|fp| {
            let src = cache.text_ref(fp);
            src.contains("var") || src.contains("env!")
        })
        .cloned()
        .collect();
    cache.prepare_rust(&candidates);

    for fp in &candidates {
        let rs = cache.shared_rust(fp);
        let rel = rel_path(fp, root);
        let n = rs.tokens.len();
        for (i, tok) in rs.tokens.iter().enumerate() {
            if ENV_MACROS.contains(&tok.text.as_str())
                && i + 2 < n
                && rs.text(i + 1) == "!"
                && rs.text(i + 2) == "("
            {
                let args = rs.parts(i + 2);
                if let Some(&(a_start, a_end)) = args.first()
                    && let Some(key) = rs.string(a_start, a_end)
                    && !key.is_empty()
                {
                    record(key, &rel, tok.line);
                }
                continue;
            }
            if ENV_FN_NAMES.contains(&tok.text.as_str())
                && i >= 2
                && rs.text(i - 1) == "::"
                && matches!(rs.text(i - 2), "env" | "dotenv" | "dotenvy")
                && i + 1 < n
                && rs.text(i + 1) == "("
            {
                let args = rs.parts(i + 1);
                if let Some(&(a_start, a_end)) = args.first()
                    && let Some(key) = rs.string(a_start, a_end)
                    && !key.is_empty()
                {
                    record(key, &rel, tok.line);
                }
            }
        }
    }
    facts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_char_literal_handles_escaped_single_quote() {
        let src = "let t = ('\\'', 'a'); let b = b'\\''; fn after() {}";
        let q1 = src.find('\'').unwrap();
        assert_eq!(&src[q1..scan_char_literal_end(src, q1).unwrap()], "'\\''");
        let qb = src.find("b'").unwrap() + 1;
        assert_eq!(&src[qb..scan_char_literal_end(src, qb).unwrap()], "'\\''");
        let tokens: Vec<String> = RustSource::new(src).tokens.into_iter().map(|t| t.text).collect();
        assert!(tokens.contains(&"after".to_string()), "{tokens:?}");
    }
}
