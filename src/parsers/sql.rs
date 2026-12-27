use regex::Regex;
use rustpython_parser::ast::{self, Constant, Expr, Stmt};
use serde_json::{json, Value};
use std::sync::OnceLock;

use crate::models::OutlineItem;
use crate::parsers::go_lang::GoSource;
use crate::parsers::js_source::JsSource;
use crate::parsers::py_ast::PyModule;
use crate::parsers::rust_lang::RustSource;

#[derive(Clone, Debug)]
pub struct SqlSnippet {
    pub file: String,
    pub line: usize,
    pub end_line: usize,
    pub lang: String,
    pub source: String,
    pub kind: String,
    pub dynamic: bool,
    pub sql: String,
}

impl SqlSnippet {
    pub fn to_value(&self) -> Value {
        json!({
            "file": self.file,
            "line": self.line,
            "end_line": self.end_line,
            "lang": self.lang,
            "source": self.source,
            "kind": self.kind,
            "dynamic": self.dynamic,
            "sql": self.sql,
        })
    }
}

#[derive(Debug)]
struct SqlToken {
    text: String,
    line: usize,
}

fn tokenize_sql(lines: &[String]) -> Vec<SqlToken> {
    let mut tokens: Vec<SqlToken> = Vec::new();
    let mut in_block_comment = false;
    let mut in_single_quote = false;
    let mut in_double_quote = false;
    let mut in_backtick = false;

    for (line_idx, raw_line) in lines.iter().enumerate() {
        let lineno = line_idx + 1;
        let chars: Vec<char> = raw_line.chars().collect();
        let len = chars.len();
        let mut i = 0;

        while i < len {
            let ch = chars[i];
            let next = chars.get(i + 1).copied();

            if in_block_comment {
                if ch == '*' && next == Some('/') {
                    in_block_comment = false;
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }
            if in_single_quote {
                if ch == '\'' {
                    if next == Some('\'') {
                        i += 2;
                    } else {
                        in_single_quote = false;
                        i += 1;
                    }
                } else {
                    i += 1;
                }
                continue;
            }
            if in_double_quote {
                let start = i;
                while i < len {
                    if chars[i] == '"' {
                        if chars.get(i + 1) == Some(&'"') {
                            i += 2;
                        } else {
                            in_double_quote = false;
                            i += 1;
                            break;
                        }
                    } else {
                        i += 1;
                    }
                }
                let raw: String = chars[start..i].iter().collect();
                let inner = raw.strip_suffix('"').unwrap_or(&raw).replace("\"\"", "\"");
                if let Some(last) = tokens.last_mut()
                    && last.line == lineno
                    && last.text.ends_with('.')
                {
                    last.text.push_str(&inner);
                    continue;
                }
                tokens.push(SqlToken { text: inner, line: lineno });
                continue;
            }
            if in_backtick {
                let start = i;
                while i < len {
                    if chars[i] == '`' {
                        if chars.get(i + 1) == Some(&'`') {
                            i += 2;
                        } else {
                            in_backtick = false;
                            i += 1;
                            break;
                        }
                    } else {
                        i += 1;
                    }
                }
                let raw: String = chars[start..i].iter().collect();
                let inner = raw.strip_suffix('`').unwrap_or(&raw).replace("``", "`");
                if let Some(last) = tokens.last_mut()
                    && last.line == lineno
                    && last.text.ends_with('.')
                {
                    last.text.push_str(&inner);
                    continue;
                }
                tokens.push(SqlToken { text: inner, line: lineno });
                continue;
            }

            if ch == '-' && next == Some('-') {
                break;
            }
            if ch == '/' && next == Some('*') {
                in_block_comment = true;
                i += 2;
                continue;
            }
            if ch == '\'' {
                in_single_quote = true;
                i += 1;
                continue;
            }
            if ch == '"' {
                in_double_quote = true;
                i += 1;
                let start = i;
                while i < len {
                    if chars[i] == '"' {
                        if chars.get(i + 1) == Some(&'"') {
                            i += 2;
                        } else {
                            in_double_quote = false;
                            i += 1;
                            break;
                        }
                    } else {
                        i += 1;
                    }
                }
                let raw: String = chars[start..i].iter().collect();
                let inner = raw.strip_suffix('"').unwrap_or(&raw).replace("\"\"", "\"");
                tokens.push(SqlToken { text: inner, line: lineno });
                continue;
            }
            if ch == '`' {
                in_backtick = true;
                i += 1;
                let start = i;
                while i < len {
                    if chars[i] == '`' {
                        if chars.get(i + 1) == Some(&'`') {
                            i += 2;
                        } else {
                            in_backtick = false;
                            i += 1;
                            break;
                        }
                    } else {
                        i += 1;
                    }
                }
                let raw: String = chars[start..i].iter().collect();
                let inner = raw.strip_suffix('`').unwrap_or(&raw).replace("``", "`");
                tokens.push(SqlToken { text: inner, line: lineno });
                continue;
            }
            if ch.is_whitespace() {
                i += 1;
                continue;
            }
            if ch == ';' || ch == '.' || ch == '(' || ch == ')' || ch == ',' {
                tokens.push(SqlToken { text: ch.to_string(), line: lineno });
                i += 1;
                continue;
            }
            let start = i;
            while i < len
                && !chars[i].is_whitespace()
                && !matches!(chars[i], ';' | '.' | '(' | ')' | ',' | '\'' | '"' | '`')
                && (chars[i] != '-' || chars.get(i + 1) != Some(&'-'))
                && (chars[i] != '/' || chars.get(i + 1) != Some(&'*'))
            {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            tokens.push(SqlToken { text: word, line: lineno });
        }
    }
    tokens
}

fn read_sql_name(tokens: &[SqlToken], mut idx: usize) -> Option<String> {
    let first = tokens.get(idx)?.text.as_str();
    if matches!(first, ";" | "(" | ")" | ",") {
        return None;
    }
    let mut name = first.to_string();
    idx += 1;
    while tokens.get(idx).is_some_and(|t| t.text == ".") {
        if let Some(next) = tokens.get(idx + 1) {
            name.push('.');
            name.push_str(&next.text);
            idx += 2;
        } else {
            break;
        }
    }
    Some(name)
}

fn skip_if_not_exists(tokens: &[SqlToken], idx: usize) -> usize {
    if tokens.get(idx).is_some_and(|t| t.text.eq_ignore_ascii_case("IF"))
        && tokens.get(idx + 1).is_some_and(|t| t.text.eq_ignore_ascii_case("NOT"))
        && tokens.get(idx + 2).is_some_and(|t| t.text.eq_ignore_ascii_case("EXISTS"))
    {
        idx + 3
    } else {
        idx
    }
}

fn parse_ddl_header(stmt: &[SqlToken]) -> Option<(&'static str, String)> {
    let first = stmt.first()?.text.to_ascii_uppercase();
    if first == "ALTER" {
        if stmt.get(1)?.text.eq_ignore_ascii_case("TABLE") {
            let name = read_sql_name(stmt, 2)?;
            return Some(("alter", name));
        }
        return None;
    }
    if first != "CREATE" {
        return None;
    }
    let mut idx = 1usize;
    if stmt.get(idx).is_some_and(|t| t.text.eq_ignore_ascii_case("OR"))
        && stmt.get(idx + 1).is_some_and(|t| t.text.eq_ignore_ascii_case("REPLACE"))
    {
        idx += 2;
    }
    let kw = stmt.get(idx)?.text.to_ascii_uppercase();
    let kind = match kw.as_str() {
        "TEMP" | "TEMPORARY" => {
            idx += 1;
            let next = stmt.get(idx)?.text.to_ascii_uppercase();
            match next.as_str() {
                "TABLE" => "table",
                "VIEW" => "view",
                "TRIGGER" => "trigger",
                _ => return None,
            }
        }
        "UNIQUE" => {
            idx += 1;
            if stmt.get(idx)?.text.eq_ignore_ascii_case("INDEX") {
                "index"
            } else {
                return None;
            }
        }
        "TABLE" => "table",
        "INDEX" => "index",
        "VIEW" => "view",
        "TRIGGER" => "trigger",
        _ => return None,
    };
    idx = skip_if_not_exists(stmt, idx + 1);
    let name = read_sql_name(stmt, idx)?;
    Some((kind, name))
}

pub fn outline_sql(lines: &[String]) -> Vec<OutlineItem> {
    let tokens = tokenize_sql(lines);
    let mut items = Vec::new();
    let mut stmt_start = 0usize;
    let mut begin_depth = 0usize;
    let mut is_trigger = false;

    for (i, tok) in tokens.iter().enumerate() {
        if i == stmt_start {
            is_trigger = parse_ddl_header(&tokens[stmt_start..])
                .is_some_and(|(kind, _)| kind == "trigger");
        }
        if is_trigger {
            if tok.text.eq_ignore_ascii_case("BEGIN")
                || (tok.text.eq_ignore_ascii_case("CASE") && begin_depth > 0)
            {
                begin_depth += 1;
            } else if tok.text.eq_ignore_ascii_case("END") && begin_depth > 0 {
                begin_depth -= 1;
            }
        }
        if tok.text == ";" && begin_depth == 0 {
            let stmt = &tokens[stmt_start..i];
            if let Some((kind, name)) = parse_ddl_header(stmt) {
                let start_line = stmt[0].line;
                let end_line = tok.line;
                items.push(OutlineItem::new(kind, name, start_line, end_line));
            }
            stmt_start = i + 1;
            is_trigger = false;
        }
    }

    if stmt_start < tokens.len() {
        let stmt = &tokens[stmt_start..];
        if let Some((kind, name)) = parse_ddl_header(stmt) {
            let start_line = stmt[0].line;
            let end_line = stmt.last().map(|t| t.line).unwrap_or(start_line);
            items.push(OutlineItem::new(kind, name, start_line, end_line));
        }
    }

    items
}

fn strip_leading_sql_comments(raw: &str) -> &str {
    let mut s = raw;
    loop {
        s = s.trim_start();
        if let Some(rest) = s.strip_prefix("--").or_else(|| s.strip_prefix('#')) {
            s = rest.find('\n').map(|i| &rest[i + 1..]).unwrap_or("");
        } else if let Some(rest) = s.strip_prefix("/*") {
            s = rest.find("*/").map(|i| &rest[i + 2..]).unwrap_or("");
        } else {
            return s;
        }
    }
}

pub fn has_sql_signal(src: &str) -> bool {
    static AC: OnceLock<aho_corasick::AhoCorasick> = OnceLock::new();
    let ac = AC.get_or_init(|| {
        aho_corasick::AhoCorasick::builder()
            .ascii_case_insensitive(true)
            .build([
                "select", "insert", "update", "delete", "create", "alter", "drop", "truncate",
                "explain", "with", "analyze", "kill", "start", "replace", "\\x", "\\u", "\\0",
                "\\1", "\\2", "\\3", "\\4", "\\5", "\\6", "\\7",
            ])
            .unwrap()
    });
    if !ac.is_match(src) {
        return false;
    }
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)(?:^|[^A-Za-z0-9_]|\\[nrt])(?:SELECT|INSERT|UPDATE|DELETE|CREATE|ALTER|DROP|TRUNCATE|EXPLAIN|WITH|ANALYZE|KILL|START\s+TRANSACTION|REPLACE)\b|\\(?:x[0-9a-fA-F]{2}|u[0-9a-fA-F]{4}|U[0-9a-fA-F]{8}|[0-7]{3})",
        )
        .unwrap()
    })
    .is_match(src)
}

fn contains_html_tag(s: &str) -> bool {
    if !s.contains('<') {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    lower.contains("<div")
        || lower.contains("<span")
        || lower.contains("<html")
        || lower.contains("<p>")
}

pub fn classify_sql(raw: &str) -> Option<&'static str> {
    static EXPLAIN_RE: OnceLock<Regex> = OnceLock::new();
    static DDL_RE: OnceLock<Regex> = OnceLock::new();
    static SELECT_PROSE_RE: OnceLock<Regex> = OnceLock::new();
    static SELECT_FROM_RE: OnceLock<Regex> = OnceLock::new();
    static SELECT_FN_RE: OnceLock<Regex> = OnceLock::new();
    static WITH_HEAD_RE: OnceLock<Regex> = OnceLock::new();
    static SELECT_ANY_RE: OnceLock<Regex> = OnceLock::new();
    static INSERT_RE: OnceLock<Regex> = OnceLock::new();
    static UPDATE_RE: OnceLock<Regex> = OnceLock::new();
    static DELETE_RE: OnceLock<Regex> = OnceLock::new();
    static ANALYZE_RE: OnceLock<Regex> = OnceLock::new();
    static TRANSACTION_RE: OnceLock<Regex> = OnceLock::new();
    static KILL_RE: OnceLock<Regex> = OnceLock::new();

    let s = strip_leading_sql_comments(raw);
    let first_end = s.bytes().take_while(|b| b.is_ascii_alphabetic()).count();
    if first_end == 0 {
        return None;
    }
    let first = &s[..first_end];

    if first.eq_ignore_ascii_case("EXPLAIN") {
        if contains_html_tag(s) {
            return None;
        }
        let explain_re = EXPLAIN_RE.get_or_init(|| {
            Regex::new(r"(?is)^EXPLAIN\s+(?:\(|(?:ANALYZE|FORMAT|SELECT|WITH|INSERT|UPDATE|DELETE|TABLE|QUERY)\b)").unwrap()
        });
        return explain_re.is_match(s).then_some("explain");
    }

    if first.eq_ignore_ascii_case("CREATE")
        || first.eq_ignore_ascii_case("ALTER")
        || first.eq_ignore_ascii_case("DROP")
        || first.eq_ignore_ascii_case("TRUNCATE")
    {
        if contains_html_tag(s) {
            return None;
        }
        let ddl_re = DDL_RE.get_or_init(|| {
            Regex::new(
                r"(?is)^(?:(?:CREATE|ALTER|DROP)\s+(?:TEMP(?:ORARY)?\s+|UNIQUE\s+|OR\s+REPLACE\s+)?(?:TABLE|INDEX|VIEW|TRIGGER|SCHEMA|DATABASE|PROCEDURE|FUNCTION|EVENT)\b|TRUNCATE\s+TABLE\b)",
            )
            .unwrap()
        });
        return ddl_re.is_match(s).then_some("ddl");
    }

    if first.eq_ignore_ascii_case("SELECT") {
        if contains_html_tag(s) {
            return None;
        }
        let select_prose_re = SELECT_PROSE_RE.get_or_init(|| {
            Regex::new(r"(?is)^SELECT\s+(?:a|an|the|your|this|that|any|one)\s+").unwrap()
        });
        let select_from_re = SELECT_FROM_RE.get_or_init(|| Regex::new(r"(?is)\bFROM\b").unwrap());
        let select_fn_re = SELECT_FN_RE.get_or_init(|| {
            Regex::new(r"(?is)^SELECT\s+(?:@@|VERSION\(|DATABASE\(|CURRENT_|COUNT\()").unwrap()
        });
        if select_prose_re.find(s).is_none_or(|m| {
            select_from_re.find(&s[m.end()..]).is_some_and(|from| from.start() == 0)
        }) && (select_from_re.is_match(s) || select_fn_re.is_match(s))
        {
            return Some("select");
        }
        return None;
    }

    if first.eq_ignore_ascii_case("WITH") {
        if contains_html_tag(s) {
            return None;
        }
        let with_head_re = WITH_HEAD_RE.get_or_init(|| {
            Regex::new(r#"(?is)^WITH\s+(?:RECURSIVE\s+)?[A-Za-z_"`][^\n;]*\bAS\s*\("#).unwrap()
        });
        let select_any_re = SELECT_ANY_RE.get_or_init(|| Regex::new(r"(?is)\bSELECT\b").unwrap());
        return (with_head_re.is_match(s) && select_any_re.is_match(s)).then_some("select");
    }

    if first.eq_ignore_ascii_case("INSERT") || first.eq_ignore_ascii_case("REPLACE") {
        if contains_html_tag(s) {
            return None;
        }
        let insert_re = INSERT_RE.get_or_init(|| {
            Regex::new(r"(?is)^(?:INSERT\s+(?:OR\s+\w+\s+|IGNORE\s+)?|REPLACE\s+)INTO\b").unwrap()
        });
        return insert_re.is_match(s).then_some("insert");
    }

    if first.eq_ignore_ascii_case("UPDATE") {
        if contains_html_tag(s) {
            return None;
        }
        let update_re = UPDATE_RE.get_or_init(|| {
            Regex::new(r#"(?is)^UPDATE\s+(?:OR\s+\w+\s+|IGNORE\s+)?[A-Za-z_"`][\w."`]*\s+SET\b"#).unwrap()
        });
        return update_re.is_match(s).then_some("update");
    }

    if first.eq_ignore_ascii_case("DELETE") {
        if contains_html_tag(s) {
            return None;
        }
        let delete_re = DELETE_RE.get_or_init(|| Regex::new(r"(?is)^DELETE\s+FROM\b").unwrap());
        return delete_re.is_match(s).then_some("delete");
    }

    if first.eq_ignore_ascii_case("ANALYZE") {
        if contains_html_tag(s) {
            return None;
        }
        let analyze_re = ANALYZE_RE.get_or_init(|| {
            Regex::new(r"(?i)^ANALYZE\s+(?:(?:LOCAL|NO_WRITE_TO_BINLOG)\s+)?(?:TABLE\s+\S|FORMAT\s*=\s*JSON\b)").unwrap()
        });
        return analyze_re.is_match(s).then_some("analyze");
    }

    if first.eq_ignore_ascii_case("KILL") {
        if contains_html_tag(s) {
            return None;
        }
        let kill_re = KILL_RE.get_or_init(|| {
            Regex::new(r"(?i)^KILL\s+(?:QUERY|CONNECTION)\s+(?:\d|[%?:$]|\{)").unwrap()
        });
        return kill_re.is_match(s).then_some("kill");
    }

    if first.eq_ignore_ascii_case("START") {
        if contains_html_tag(s) {
            return None;
        }
        let transaction_re = TRANSACTION_RE.get_or_init(|| {
            let mode = r"(?:READ\s+(?:ONLY|WRITE)|WITH\s+CONSISTENT\s+SNAPSHOT)";
            Regex::new(&format!(r"(?i)^START\s+TRANSACTION(?:\s+{mode}(?:\s*,\s*{mode})*)?\s*(?:;|$)")).unwrap()
        });
        return transaction_re.is_match(s).then_some("transaction");
    }

    None
}

fn trim_span_lines(src: &str, start: usize, end: usize) -> Option<(usize, usize, String)> {
    let slice = src.get(start..end)?;
    let stripped = strip_leading_sql_comments(slice);
    let trimmed_start = end - stripped.len();
    let trimmed = stripped.trim_end();
    if trimmed.is_empty() {
        return None;
    }
    let trimmed_end = trimmed_start + trimmed.len();
    let start_line = 1 + src[..trimmed_start].bytes().filter(|&b| b == b'\n').count();
    let end_line = 1 + src[..trimmed_end].bytes().filter(|&b| b == b'\n').count();
    Some((start_line, end_line, trimmed.to_string()))
}

fn compound_head_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?is)^CREATE\s+(?:TEMP(?:ORARY)?\s+|OR\s+REPLACE\s+)?(?:TRIGGER|PROCEDURE|FUNCTION|EVENT)\b").unwrap()
    })
}

pub fn extract_sql_from_sql_file(rel: &str, lines: &[String]) -> Vec<SqlSnippet> {
    let src = lines.join("\n");
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut out = Vec::new();
    let mut i = 0usize;
    let mut stmt_start = 0usize;
    let mut in_block_comment = false;
    let mut in_single = false;
    let mut in_double = false;
    let mut in_backtick = false;
    let mut compound = false;
    let mut delimiter = b";".as_slice();
    let mut header_checked = false;
    let mut begin_depth = 0usize;

    let emit = |out: &mut Vec<SqlSnippet>, start: usize, end: usize| {
        if let Some((line, end_line, sql)) = trim_span_lines(&src, start, end)
            && let Some(kind) = classify_sql(&sql)
        {
            out.push(SqlSnippet {
                file: rel.to_string(),
                line,
                end_line,
                lang: "sql".into(),
                source: "file".into(),
                kind: kind.into(),
                dynamic: false,
                sql,
            });
        }
    };

    while i < len {
        let b = bytes[i];
        let next = bytes.get(i + 1).copied();

        if in_block_comment {
            if b == b'*' && next == Some(b'/') {
                in_block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if in_single {
            if b == b'\\' && next.is_some() {
                i += 2;
            } else if b == b'\'' {
                if next == Some(b'\'') {
                    i += 2;
                } else {
                    in_single = false;
                    i += 1;
                }
            } else {
                i += 1;
            }
            continue;
        }
        if in_double {
            if b == b'\\' && next.is_some() {
                i += 2;
            } else if b == b'"' {
                if next == Some(b'"') {
                    i += 2;
                } else {
                    in_double = false;
                    i += 1;
                }
            } else {
                i += 1;
            }
            continue;
        }
        if in_backtick {
            if b == b'`' {
                if next == Some(b'`') {
                    i += 2;
                } else {
                    in_backtick = false;
                    i += 1;
                }
            } else {
                i += 1;
            }
            continue;
        }

        if (b == b'D' || b == b'd') && !header_checked {
            let line_start = bytes[..i].iter().rposition(|&c| c == b'\n').map_or(0, |p| p + 1);
            let line_end = bytes[i..].iter().position(|&c| c == b'\n').map_or(len, |p| i + p);
            if bytes[line_start..i].iter().all(|&c| matches!(c, b' ' | b'\t'))
                && strip_leading_sql_comments(&src[stmt_start..i]).is_empty()
            {
                let mut parts = src[i..line_end].split_whitespace();
                if let (Some(keyword), Some(value), None) = (parts.next(), parts.next(), parts.next())
                    && keyword.eq_ignore_ascii_case("delimiter")
                {
                    delimiter = value.as_bytes();
                    i = line_end;
                    stmt_start = i;
                    continue;
                }
            }
        }

        if begin_depth == 0 && bytes[i..].starts_with(delimiter) {
            let end = i + delimiter.len();
            emit(&mut out, stmt_start, if delimiter == b";" { end } else { i });
            stmt_start = end;
            header_checked = false;
            compound = false;
            i = end;
            continue;
        }

        if (b == b'#' && next != Some(b'>')) || (b == b'-' && next == Some(b'-')) {
            i += 1;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && next == Some(b'*') {
            in_block_comment = true;
            i += 2;
            continue;
        }
        if b == b'\'' {
            in_single = true;
            i += 1;
            continue;
        }
        if b == b'"' {
            in_double = true;
            i += 1;
            continue;
        }
        if b == b'`' {
            in_backtick = true;
            i += 1;
            continue;
        }

        if b.is_ascii_alphabetic() || b == b'_' {
            let word_start = i;
            i += 1;
            while i < len
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_')
                && !bytes[i..].starts_with(delimiter)
            {
                i += 1;
            }
            let word = &src[word_start..i];
            if !header_checked {
                header_checked = true;
                if word.eq_ignore_ascii_case("CREATE") {
                    let head = strip_leading_sql_comments(&src[word_start..]);
                    compound = delimiter == b";" && compound_head_re().is_match(head);
                }
            }
            if compound {
                if word.eq_ignore_ascii_case("BEGIN")
                    || (word.eq_ignore_ascii_case("CASE") && begin_depth > 0)
                {
                    begin_depth += 1;
                } else if word.eq_ignore_ascii_case("END") && begin_depth > 0 {
                    let qualifier = src[i..].trim_start().split(|c: char| !c.is_ascii_alphabetic()).next();
                    if !qualifier.is_some_and(|q| ["IF", "LOOP", "REPEAT", "WHILE"].iter().any(|w| q.eq_ignore_ascii_case(w))) {
                        begin_depth -= 1;
                    }
                }
            }
            continue;
        }

        i += 1;
    }

    if stmt_start < len {
        emit(&mut out, stmt_start, len);
    }

    out
}


pub fn extract_sql_from_go(rel: &str, go: &GoSource) -> Vec<SqlSnippet> {
    let mut out = Vec::new();
    for (i, tok) in go.tokens.iter().enumerate() {
        let Some(val) = tok.string_value() else {
            continue;
        };
        let Some(kind) = classify_sql(&val) else {
            continue;
        };
        let line = tok.line;
        let end_line = line + tok.text.matches('\n').count();
        let dynamic = val.contains("%s")
            || val.contains("%d")
            || val.contains("%v")
            || val.contains("%q")
            || (i > 0 && go.text(i - 1) == "+")
            || go.text(i + 1) == "+";
        out.push(SqlSnippet {
            file: rel.to_string(),
            line,
            end_line,
            lang: "go".into(),
            source: "inline".into(),
            kind: kind.into(),
            dynamic,
            sql: val.trim().to_string(),
        });
    }
    out
}


pub fn extract_sql_from_rust(rel: &str, rs: &RustSource) -> Vec<SqlSnippet> {
    let mut out = Vec::new();
    for (i, tok) in rs.tokens.iter().enumerate() {
        let Some(first_ch) = tok.text.chars().next() else {
            continue;
        };
        let is_str_prefix = matches!(first_ch, '"' | '\'')
            || {
                let s = tok.text.as_str();
                let rest = s.strip_prefix('b').or_else(|| s.strip_prefix('c')).unwrap_or(s);
                rest.strip_prefix('r')
                    .is_some_and(|after_r| after_r.trim_start_matches('#').starts_with('"'))
                    || (rest != s && rest.starts_with('"'))
            };
        if !is_str_prefix {
            continue;
        }
        let Some(val) = tok.string() else {
            continue;
        };
        let Some(kind) = classify_sql(&val) else {
            continue;
        };
        let line = tok.line;
        let end_line = line + tok.text.matches('\n').count();
        let dynamic = (val.contains('{') && val.contains('}'))
            || (i > 0 && rs.text(i - 1) == "+")
            || rs.text(i + 1) == "+";
        out.push(SqlSnippet {
            file: rel.to_string(),
            line,
            end_line,
            lang: "rust".into(),
            source: "inline".into(),
            kind: kind.into(),
            dynamic,
            sql: val.trim().to_string(),
        });
    }
    out
}


pub fn extract_sql_from_js(rel: &str, lang: &str, js: &JsSource) -> Vec<SqlSnippet> {
    let mut out = Vec::new();
    for (i, tok) in js.tokens.iter().enumerate() {
        let Some(val) = tok.literal_ref(true) else {
            continue;
        };
        let Some(kind) = classify_sql(val) else {
            continue;
        };
        let line = tok.line;
        let end_line = line + tok.text.matches('\n').count();
        let dynamic = (tok.text.starts_with('`') && val.contains("${"))
            || (i > 0 && js.text(i - 1) == "+")
            || js.text(i + 1) == "+";
        out.push(SqlSnippet {
            file: rel.to_string(),
            line,
            end_line,
            lang: lang.to_string(),
            source: "inline".into(),
            kind: kind.into(),
            dynamic,
            sql: val.trim().to_string(),
        });
    }
    out
}


fn strip_py_fstring_delims(raw: &str) -> &str {
    let s = raw.trim_start_matches(['f', 'F', 'r', 'R', 'u', 'U']);
    for q in ["\"\"\"", "'''", "\"", "'"] {
        if let Some(inner) = s.strip_prefix(q).and_then(|t| t.strip_suffix(q)) {
            return inner;
        }
    }
    raw
}

fn walk_py_stmts(rel: &str, module: &PyModule, stmts: &[Stmt], out: &mut Vec<SqlSnippet>) {
    for (idx, stmt) in stmts.iter().enumerate() {
        if idx == 0
            && let Stmt::Expr(e) = stmt
            && matches!(e.value.as_ref(), Expr::Constant(c) if matches!(c.value, Constant::Str(_)))
        {
            continue;
        }
        match stmt {
            Stmt::FunctionDef(f) => {
                for dec in &f.decorator_list {
                    walk_py_expr(rel, module, dec, false, out);
                }
                walk_py_stmts(rel, module, &f.body, out);
            }
            Stmt::AsyncFunctionDef(f) => {
                for dec in &f.decorator_list {
                    walk_py_expr(rel, module, dec, false, out);
                }
                walk_py_stmts(rel, module, &f.body, out);
            }
            Stmt::ClassDef(c) => {
                for dec in &c.decorator_list {
                    walk_py_expr(rel, module, dec, false, out);
                }
                walk_py_stmts(rel, module, &c.body, out);
            }
            Stmt::Assign(a) => walk_py_expr(rel, module, &a.value, false, out),
            Stmt::AnnAssign(a) => {
                if let Some(val) = &a.value {
                    walk_py_expr(rel, module, val, false, out);
                }
            }
            Stmt::AugAssign(a) => walk_py_expr(rel, module, &a.value, true, out),
            Stmt::Return(r) => {
                if let Some(val) = &r.value {
                    walk_py_expr(rel, module, val, false, out);
                }
            }
            Stmt::Expr(e) => walk_py_expr(rel, module, &e.value, false, out),
            Stmt::If(s) => {
                walk_py_expr(rel, module, &s.test, false, out);
                walk_py_stmts(rel, module, &s.body, out);
                walk_py_stmts(rel, module, &s.orelse, out);
            }
            Stmt::For(s) => {
                walk_py_expr(rel, module, &s.iter, false, out);
                walk_py_stmts(rel, module, &s.body, out);
                walk_py_stmts(rel, module, &s.orelse, out);
            }
            Stmt::AsyncFor(s) => {
                walk_py_expr(rel, module, &s.iter, false, out);
                walk_py_stmts(rel, module, &s.body, out);
                walk_py_stmts(rel, module, &s.orelse, out);
            }
            Stmt::While(s) => {
                walk_py_expr(rel, module, &s.test, false, out);
                walk_py_stmts(rel, module, &s.body, out);
                walk_py_stmts(rel, module, &s.orelse, out);
            }
            Stmt::With(s) => {
                for item in &s.items {
                    walk_py_expr(rel, module, &item.context_expr, false, out);
                }
                walk_py_stmts(rel, module, &s.body, out);
            }
            Stmt::AsyncWith(s) => {
                for item in &s.items {
                    walk_py_expr(rel, module, &item.context_expr, false, out);
                }
                walk_py_stmts(rel, module, &s.body, out);
            }
            Stmt::Try(s) => {
                walk_py_stmts(rel, module, &s.body, out);
                for h in &s.handlers {
                    let ast::ExceptHandler::ExceptHandler(eh) = h;
                    walk_py_stmts(rel, module, &eh.body, out);
                }
                walk_py_stmts(rel, module, &s.orelse, out);
                walk_py_stmts(rel, module, &s.finalbody, out);
            }
            Stmt::TryStar(s) => {
                walk_py_stmts(rel, module, &s.body, out);
                for h in &s.handlers {
                    let ast::ExceptHandler::ExceptHandler(eh) = h;
                    walk_py_stmts(rel, module, &eh.body, out);
                }
                walk_py_stmts(rel, module, &s.orelse, out);
                walk_py_stmts(rel, module, &s.finalbody, out);
            }
            Stmt::Match(s) => {
                walk_py_expr(rel, module, &s.subject, false, out);
                for case in &s.cases {
                    if let Some(g) = &case.guard {
                        walk_py_expr(rel, module, g, false, out);
                    }
                    walk_py_stmts(rel, module, &case.body, out);
                }
            }
            _ => {}
        }
    }
}

fn walk_py_expr(
    rel: &str,
    module: &PyModule,
    expr: &Expr,
    in_dynamic_expr: bool,
    out: &mut Vec<SqlSnippet>,
) {
    match expr {
        Expr::Constant(c) => {
            if let Constant::Str(s) = &c.value
                && let Some(kind) = classify_sql(s)
            {
                let dynamic = in_dynamic_expr || s.contains("{}");
                out.push(SqlSnippet {
                    file: rel.to_string(),
                    line: module.line_of(c.range),
                    end_line: module.end_line_of(c.range),
                    lang: "python".into(),
                    source: "inline".into(),
                    kind: kind.into(),
                    dynamic,
                    sql: s.trim().to_string(),
                });
            }
        }
        Expr::JoinedStr(j) => {
            let start = usize::from(j.range.start());
            let end = usize::from(j.range.end());
            let text = module
                .source
                .get(start..end)
                .map(|raw| strip_py_fstring_delims(raw).to_string())
                .unwrap_or_else(|| {
                    let mut buf = String::new();
                    for v in &j.values {
                        match v {
                            Expr::Constant(c) => {
                                if let Constant::Str(s) = &c.value {
                                    buf.push_str(s);
                                }
                            }
                            Expr::FormattedValue(_) => buf.push_str("{expr}"),
                            _ => {}
                        }
                    }
                    buf
                });
            if let Some(kind) = classify_sql(&text) {
                out.push(SqlSnippet {
                    file: rel.to_string(),
                    line: module.line_of(j.range),
                    end_line: module.end_line_of(j.range),
                    lang: "python".into(),
                    source: "inline".into(),
                    kind: kind.into(),
                    dynamic: true,
                    sql: text.trim().to_string(),
                });
            }
        }
        Expr::BinOp(b) => {
            let is_dyn = matches!(b.op, ast::Operator::Add | ast::Operator::Mod);
            walk_py_expr(rel, module, &b.left, in_dynamic_expr || is_dyn, out);
            walk_py_expr(rel, module, &b.right, in_dynamic_expr || is_dyn, out);
        }
        Expr::Call(c) => {
            let is_format = matches!(c.func.as_ref(), Expr::Attribute(a) if a.attr.as_str() == "format");
            walk_py_expr(rel, module, &c.func, in_dynamic_expr || is_format, out);
            for arg in &c.args {
                walk_py_expr(rel, module, arg, false, out);
            }
            for kw in &c.keywords {
                walk_py_expr(rel, module, &kw.value, false, out);
            }
        }
        Expr::List(l) => {
            for e in &l.elts {
                walk_py_expr(rel, module, e, false, out);
            }
        }
        Expr::Tuple(t) => {
            for e in &t.elts {
                walk_py_expr(rel, module, e, false, out);
            }
        }
        Expr::Set(s) => {
            for e in &s.elts {
                walk_py_expr(rel, module, e, false, out);
            }
        }
        Expr::Dict(d) => {
            for k in d.keys.iter().flatten() {
                walk_py_expr(rel, module, k, false, out);
            }
            for v in &d.values {
                walk_py_expr(rel, module, v, false, out);
            }
        }
        Expr::IfExp(ie) => {
            walk_py_expr(rel, module, &ie.test, false, out);
            walk_py_expr(rel, module, &ie.body, false, out);
            walk_py_expr(rel, module, &ie.orelse, false, out);
        }
        Expr::Await(a) => walk_py_expr(rel, module, &a.value, false, out),
        Expr::Yield(y) => {
            if let Some(v) = &y.value {
                walk_py_expr(rel, module, v, false, out);
            }
        }
        Expr::Subscript(s) => {
            walk_py_expr(rel, module, &s.value, false, out);
            walk_py_expr(rel, module, &s.slice, false, out);
        }
        Expr::Attribute(a) => walk_py_expr(rel, module, &a.value, in_dynamic_expr, out),
        Expr::NamedExpr(n) => walk_py_expr(rel, module, &n.value, false, out),
        Expr::Lambda(l) => walk_py_expr(rel, module, &l.body, false, out),
        _ => {}
    }
}

pub fn extract_sql_from_python(rel: &str, module: &PyModule) -> Vec<SqlSnippet> {
    let mut out = Vec::new();
    walk_py_stmts(rel, module, &module.suite, &mut out);
    out
}


fn has_kotlin_interpolation(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.windows(2).any(|w| {
        w[0] == b'$' && (w[1].is_ascii_alphabetic() || w[1] == b'_' || w[1] == b'{')
    })
}

pub fn extract_sql_from_jvm(rel: &str, lang: &str, src: &str) -> Vec<SqlSnippet> {
    let chars: Vec<char> = src.chars().collect();
    let len = chars.len();
    let mut out = Vec::new();
    let mut i = 0usize;
    let mut line = 1usize;
    let mut last_non_ws = '\0';

    while i < len {
        let ch = chars[i];
        let next = chars.get(i + 1).copied();

        if ch == '/' && next == Some('/') {
            i += 2;
            while i < len && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if ch == '/' && next == Some('*') {
            i += 2;
            while i < len {
                if chars[i] == '\n' {
                    line += 1;
                }
                if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    i += 2;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if ch == '\'' {
            i += 1;
            while i < len {
                if chars[i] == '\\' {
                    if chars.get(i + 1) == Some(&'\n') {
                        line += 1;
                    }
                    i += 2;
                    continue;
                }
                if chars[i] == '\n' {
                    line += 1;
                }
                if chars[i] == '\'' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            last_non_ws = '\'';
            continue;
        }
        if ch == '"' {
            let prev_plus = last_non_ws == '+';
            let start_line = line;
            let is_triple = next == Some('"') && chars.get(i + 2) == Some(&'"');
            let mut val = String::new();
            if is_triple {
                i += 3;
                while i < len {
                    if chars[i] == '"' && chars.get(i + 1) == Some(&'"') && chars.get(i + 2) == Some(&'"') {
                        i += 3;
                        break;
                    }
                    if chars[i] == '\n' {
                        line += 1;
                    }
                    val.push(chars[i]);
                    i += 1;
                }
            } else {
                i += 1;
                while i < len {
                    if chars[i] == '\\' && i + 1 < len {
                        match chars[i + 1] {
                            'n' => val.push('\n'),
                            'r' => val.push('\r'),
                            't' => val.push('\t'),
                            c => val.push(c),
                        }
                        if chars[i + 1] == '\n' {
                            line += 1;
                        }
                        i += 2;
                        continue;
                    }
                    if chars[i] == '"' {
                        i += 1;
                        break;
                    }
                    if chars[i] == '\n' {
                        line += 1;
                        i += 1;
                        break;
                    }
                    val.push(chars[i]);
                    i += 1;
                }
            }
            let end_line = line;
            let mut look = i;
            while look < len && chars[look].is_whitespace() {
                look += 1;
            }
            let next_plus = look < len && chars[look] == '+';
            if let Some(kind) = classify_sql(&val) {
                let dynamic = prev_plus
                    || next_plus
                    || val.contains("%s")
                    || (lang == "kotlin" && has_kotlin_interpolation(&val));
                out.push(SqlSnippet {
                    file: rel.to_string(),
                    line: start_line,
                    end_line,
                    lang: lang.to_string(),
                    source: "inline".into(),
                    kind: kind.into(),
                    dynamic,
                    sql: val.trim().to_string(),
                });
            }
            last_non_ws = '"';
            continue;
        }

        if ch == '\n' {
            line += 1;
        } else if !ch.is_whitespace() {
            last_non_ws = ch;
        }
        i += 1;
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sql_signal_and_classify_edge_cases() {
        assert!(has_sql_signal("SELECT id FROM users"));
        assert!(has_sql_signal("query = \"\\nSELECT id FROM users\""));
        assert!(has_sql_signal("raw = \"\\x53\\x45\\x4c\\x45\\x43\\x54\""));
        assert!(has_sql_signal("raw = \"\\u0053ELECT\""));
        assert!(has_sql_signal("raw = \"\\123ELECT\""));
        assert!(!has_sql_signal("fn hello() { println!(\"world\"); }"));

        assert_eq!(classify_sql("SELECT id FROM users"), Some("select"));
        assert_eq!(classify_sql("/* lead */\n-- c\nSELECT count(*) FROM t"), Some("select"));
        assert_eq!(classify_sql("select a user from the list"), None);
        assert_eq!(classify_sql("SELECT * FROM t <div>x</div>"), None);
        assert_eq!(classify_sql("WITH cte AS (SELECT 1) SELECT * FROM cte"), Some("select"));
        assert_eq!(classify_sql("INSERT INTO users VALUES (1)"), Some("insert"));
        assert_eq!(classify_sql("UPDATE users SET a = 1"), Some("update"));
        assert_eq!(classify_sql("DELETE FROM users WHERE id = 1"), Some("delete"));
        assert_eq!(classify_sql("CREATE TABLE users (id INT)"), Some("ddl"));
        assert_eq!(classify_sql("EXPLAIN SELECT * FROM users"), Some("explain"));
        assert_eq!(classify_sql("ANALYZE TABLE users"), Some("analyze"));
        assert_eq!(classify_sql("KILL QUERY 12"), Some("kill"));
        assert_eq!(classify_sql("START TRANSACTION READ ONLY;"), Some("transaction"));
        assert_eq!(classify_sql("hello world"), None);
    }
}
