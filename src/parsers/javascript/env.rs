use super::*;

fn env_token_pat() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"(?s)//[^\n]*|/\*.*?(?:\*/|\z)|"(?:\\[\s\S]|[^"\\\n])*"|'(?:\\[\s\S]|[^'\\\n])*'|(?P<decl>const|let|var)|(?:process\.env|import\.meta\.env)(?:\.(?P<dot>_*[A-Z][A-Z0-9_]*)|\[\s*(?P<quote>['"])(?P<bracket>_*[A-Z][A-Z0-9_]*)['"]\s*\])|c\.env\.(?P<hono>_*[A-Z][A-Z0-9_]*)|(?P<delimiter>[`{}])"#,
        )
        .unwrap()
    })
}
fn env_binding_pat() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?:^|,)\s*(_*[A-Z][A-Z0-9_]*)").unwrap())
}
fn env_binding_noncode() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?s)//[^\n]*|/\*.*?(?:\*/|\z)|"(?:\\[\s\S]|[^"\\\n])*"|'(?:\\[\s\S]|[^'\\\n])*'"#).unwrap())
}
fn template_text_pat() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?s)(?:\\[\s\S]|[^`\\$]|\$(?:[^\{]|$))*(\`|\$\{|\z)").unwrap())
}

pub fn extract_js_env_reads_cached(
    fp: &str,
    rel: &str,
    include_hono_c_env: bool,
    cache: &mut FileCache,
) -> HashMap<String, Vec<Location>> {
    {
        let src = cache.text_ref(fp);
        if !src.contains(".env") && !src.contains("?.env") {
            return HashMap::new();
        }
    }
    if let Some(oxc) = cache.shared_oxc(fp) {
        let mut reads: HashMap<String, Vec<Location>> = HashMap::new();
        for hit in &oxc.env_hits {
            if hit.is_hono && !include_hono_c_env {
                continue;
            }
            let loc = Location::new(rel, hit.line);
            let entry = reads.entry(hit.key.clone()).or_default();
            if entry.last() != Some(&loc) {
                entry.push(loc);
            }
        }
        return reads;
    }
    extract_js_env_reads(cache.text_ref(fp), rel, include_hono_c_env)
}

pub fn extract_js_env_reads(src: &str, rel: &str, include_hono_c_env: bool) -> HashMap<String, Vec<Location>> {
    if !src.contains("process.env") && !src.contains("import.meta.env") && (!include_hono_c_env || !src.contains("c.env.")) {
        return HashMap::new();
    }
    let mut hits: Vec<(usize, String)> = Vec::new();
    let mut interpolation_depths: Vec<i32> = Vec::new();
    let mut offset = 0usize;
    while let Some(mat) = env_token_pat().captures_at(src, offset) {
        let m = mat.get(0).unwrap();
        offset = m.end();
        let prev = src[..m.start()].chars().last();
        let next = src[m.end()..].chars().next();
        let ident_char = |ch: Option<char>| ch.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$');
        if let Some(delimiter) = mat.name("delimiter") {
            let d = delimiter.as_str();
            if d == "`" || (d == "}" && interpolation_depths.last() == Some(&0)) {
                if d == "}" {
                    interpolation_depths.pop();
                }
                if let Some(template) = template_text_pat().captures_at(src, offset) {
                    offset = template.get(0).unwrap().end();
                    if template.get(1).map(|g| g.as_str()) == Some("${") {
                        interpolation_depths.push(0);
                    }
                }
            } else if !interpolation_depths.is_empty() {
                let last = interpolation_depths.len() - 1;
                interpolation_depths[last] += if d == "{" { 1 } else { -1 };
            }
        }
        let key = mat.name("dot").or(mat.name("bracket")).or(if include_hono_c_env { mat.name("hono") } else { None });
        if let Some(key) = key {
            let hono = mat.name("hono").is_some();
            let bad_prev = if hono {
                prev.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$' || c == '.')
            } else {
                ident_char(prev)
            };
            if !bad_prev && !ident_char(next) {
                hits.push((m.start(), key.as_str().to_string()));
            }
        } else if mat.name("decl").is_some() {
            if ident_char(prev) || ident_char(next) {
                continue;
            }
            let rest = &src[m.end()..];
            let Some(open) = rest.find('{') else { continue };
            if !rest[..open].chars().all(|c| c.is_whitespace()) {
                continue;
            }
            let after_open = &rest[open + 1..];
            let Some(close) = after_open.find('}') else { continue };
            if after_open[..close].contains('{') {
                continue;
            }
            let tail = after_open[close + 1..].trim_start();
            if !tail.starts_with('=') {
                continue;
            }
            let tail = tail[1..].trim_start();
            if !tail.starts_with("process.env") {
                continue;
            }
            let after_env = tail["process.env".len()..].chars().next();
            if ident_char(after_env) || after_env == Some('.') || tail["process.env".len()..].trim_start().starts_with('[') {
                continue;
            }
            let bindings = &after_open[..close];
            let cleaned = env_binding_noncode().replace_all(bindings, |caps: &regex::Captures| " ".repeat(caps[0].len()));
            let bind_start = m.end() + open + 1;
            let mut pos = 0usize;
            while let Some(binding) = env_binding_pat().captures_at(&cleaned, pos) {
                let key = binding.get(1).unwrap();
                let after = cleaned[key.end()..].trim_start();
                if after.is_empty() || after.starts_with([',', '=', ':']) {
                    hits.push((bind_start + key.start(), key.as_str().to_string()));
                }
                pos = key.end();
            }
        }
    }
    hits.sort_by_key(|(off, _)| *off);
    let mut reads: HashMap<String, Vec<Location>> = HashMap::new();
    let mut lineno = 1usize;
    let mut line_offset = 0usize;
    for (key_offset, key) in hits {
        lineno += src[line_offset..key_offset].bytes().filter(|b| *b == b'\n').count();
        line_offset = key_offset;
        let loc = Location::new(rel, lineno);
        let entry = reads.entry(key).or_default();
        if entry.last() != Some(&loc) {
            entry.push(loc);
        }
    }
    reads
}
