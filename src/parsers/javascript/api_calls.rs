use super::*;

fn prefixes_or_default(prefixes: &[String]) -> Vec<String> {
    if prefixes.is_empty() {
        DEFAULT_API_PREFIXES.iter().map(|s| s.to_string()).collect()
    } else {
        prefixes.to_vec()
    }
}

pub(crate) struct ApiRequestPatterns {
    prefixes: Vec<String>,
    call: Regex,
    literal: Regex,
}

impl ApiRequestPatterns {
    pub(crate) fn new(prefixes: &[String]) -> Self {
        let prefs = prefixes_or_default(prefixes);
        let escaped = prefs.iter().map(|p| regex::escape(p)).collect::<Vec<_>>().join("|");
        let call = Regex::new(&format!(
            r#"\b[A-Za-z_$][\w$.]*\(\s*(?:[A-Za-z0-9_.$]+\s*\+\s*)?[`"']([^`"'\n]*(?:{escaped})[^`"'\n]*)[`"']"#
        )).unwrap();
        let literal = Regex::new(&format!(r#"[`"']([^`"'\n]*(?:{escaped})[^`"'\n]*)[`"']"#)).unwrap();
        Self { prefixes: prefs, call, literal }
    }

    pub(crate) fn for_outline(api_prefixes: &[String]) -> Self {
        let mut prefixes = api_prefixes.to_vec();
        if !prefixes.iter().any(|prefix| prefix == "/") {
            prefixes.push("/".into());
        }
        Self::new(&prefixes)
    }

    pub(crate) fn outline_requests(
        &self, lines: &[String], rel: &str, fp: &str, cache: &mut FileCache,
        route_literals: Option<&LiteralPositions>,
    ) -> Vec<ApiCall> {
        extract_api_calls(
            lines, rel, fp, cache, self,
            ApiScanOptions { is_js_file: true, route_literals, ..ApiScanOptions::default() },
        )
    }
}

pub(super) fn find_prefix_idx(raw: &str, prefixes: &[String]) -> isize {
    let mut best: isize = -1;
    let check_pref = |pref: &str, best: &mut isize| {
        let mut start = 0usize;
        while let Some(rel) = raw[start..].find(pref) {
            let idx = start + rel;
            let before = &raw[..idx];
            let candidate = if !pref.starts_with('/') && before.ends_with('/') {
                &before[..before.len() - 1]
            } else {
                before
            };
            if before.is_empty()
                || valid_prefix_before()
                    .find(candidate)
                    .is_some_and(|m| m.start() == 0 && m.end() == candidate.len())
            {
                if *best < 0 || (idx as isize) < *best {
                    *best = idx as isize;
                }
                break;
            }
            start = idx + raw[idx..].chars().next().map_or(1, char::len_utf8);
        }
    };
    if prefixes.is_empty() {
        for &pref in DEFAULT_API_PREFIXES {
            check_pref(pref, &mut best);
        }
    } else {
        for pref in prefixes {
            check_pref(pref, &mut best);
        }
    }
    best
}

pub(super) fn is_absolute_url(url: &str) -> bool {
    absolute_url().is_match(url)
}

pub(super) fn api_host(url: &str) -> String {
    if !is_absolute_url(url) {
        return String::new();
    }
    let rest = match url.find("//") {
        Some(i) => &url[i + 2..],
        None => return String::new(),
    };
    let hostport = rest.split(['/', '?', '#']).next().unwrap_or("");
    let hostport = hostport.rsplit('@').next().unwrap_or(hostport);
    if let Some(stripped) = hostport.strip_prefix('[')
        && let Some(end) = stripped.find(']') {
            return stripped[..end].to_ascii_lowercase();
        }
    hostport.split(':').next().unwrap_or("").to_ascii_lowercase()
}

pub(super) fn url_path(url: &str) -> String {
    if !is_absolute_url(url) {
        return url.to_string();
    }
    let rest = match url.find("//") {
        Some(i) => &url[i + 2..],
        None => return "/".into(),
    };
    if let Some(slash) = rest.find('/') {
        rest[slash..].to_string()
    } else {
        "/".into()
    }
}

fn concat_url(line: &str, start: usize) -> Option<String> {
    let s = line.get(start..)?;
    let bytes = s.as_bytes();
    let q = *bytes.first()?;
    if q != b'\'' && q != b'"' {
        return None;
    }
    let mut end = 1;
    while end < bytes.len() {
        if bytes[end] == b'\\' && end + 1 < bytes.len() {
            end += 2;
            continue;
        }
        if bytes[end] == q {
            break;
        }
        end += 1;
    }
    if end >= bytes.len() || bytes[end] != q {
        return None;
    }
    let mut pos = end + 1;
    let skip_space = |start: usize| {
        s.len() - s[start..].trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}').len()
    };
    if bytes.get(skip_space(pos)) != Some(&b'+') {
        return None;
    }
    let mut url = s[1..end].to_string();
    while !url.contains('?') {
        let plus = skip_space(pos);
        if bytes.get(plus) != Some(&b'+') {
            break;
        }
        let p = skip_space(plus + 1);
        if p >= bytes.len() {
            break;
        }
        if bytes[p] == b'\'' || bytes[p] == b'"' {
            let q2 = bytes[p];
            let mut e = p + 1;
            let mut closed = false;
            while e < bytes.len() {
                if bytes[e] == b'\\' && e + 1 < bytes.len() {
                    e += 2;
                    continue;
                }
                if bytes[e] == q2 {
                    closed = true;
                    break;
                }
                e += 1;
            }
            if !closed {
                break;
            }
            url.push_str(&s[p + 1..e]);
            pos = e + 1;
        } else {
            let rest = &s[p..];
            let Some(m) = concat_expr().find(rest) else { break };
            if url.ends_with('/') || url.ends_with('=') {
                url.push_str("{}");
            } else {
                break;
            }
            pos = p + m.as_str().len();
        }
    }
    Some(url)
}

pub(super) fn infer_fetch_method(lines: &[String], idx: usize, col: usize) -> Option<String> {
    let first = lines.get(idx)?.get(col..)?;
    let paren = first.find('(')?;
    let max_idx = lines.len().min(idx + 8);
    let mut end_line_idx = max_idx.saturating_sub(1);
    let mut end_byte = first.len();
    let mut depth = 0i32;
    let mut in_str: Option<u8> = None;
    let mut in_block = false;
    let mut found_end = false;
    let mut prev_tok = String::new();
    'outer: for (offset, line_slice) in lines[idx..max_idx].iter().enumerate() {
        let slice = if offset == 0 { &first[paren..] } else { line_slice.as_str() };
        let bytes = slice.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            if in_block {
                if b == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    in_block = false;
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }
            if let Some(q) = in_str {
                if b == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                if b == q {
                    in_str = None;
                    prev_tok.clear();
                    prev_tok.push(q as char);
                }
            } else if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
                break;
            } else if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
                in_block = true;
                i += 2;
                continue;
            } else if b == b'/' {
                let re_end = crate::parsers::js_source::regex_literal_end(slice, i, &prev_tok);
                if re_end > i {
                    i = re_end;
                    prev_tok.clear();
                    prev_tok.push(')');
                    continue;
                }
                prev_tok.clear();
                prev_tok.push('/');
            } else if b == b'\'' || b == b'"' || b == b'`' {
                in_str = Some(b);
            } else if b == b'(' {
                depth += 1;
                prev_tok.clear();
                prev_tok.push('(');
            } else if b == b')' {
                depth -= 1;
                if depth == 0 {
                    end_line_idx = idx + offset;
                    end_byte = if offset == 0 { paren + i + 1 } else { i + 1 };
                    found_end = true;
                    break 'outer;
                }
                prev_tok.clear();
                prev_tok.push(')');
            } else if !b.is_ascii_whitespace() {
                i += crate::parsers::js_source::update_prev_tok(bytes, i, &mut prev_tok);
                continue;
            }
            i += 1;
        }
    }
    let has_method = if end_line_idx == idx {
        let slice = if found_end { &first[..end_byte] } else { first };
        slice.contains("method")
    } else {
        (idx..=end_line_idx).any(|li| {
            let s = if li == idx {
                first
            } else if li == end_line_idx && found_end {
                &lines[li][..end_byte]
            } else {
                lines[li].as_str()
            };
            s.contains("method")
        })
    };
    if has_method {
        let call_src = if end_line_idx == idx {
            std::borrow::Cow::Borrowed(if found_end { &first[..end_byte] } else { first })
        } else {
            let mut buf = String::with_capacity(128);
            for (li, line_val) in lines.iter().enumerate().take(end_line_idx + 1).skip(idx) {
                let s = if li == idx {
                    first
                } else if li == end_line_idx && found_end {
                    &line_val[..end_byte]
                } else {
                    line_val.as_str()
                };
                if li > idx {
                    buf.push('\n');
                }
                buf.push_str(s);
            }
            std::borrow::Cow::Owned(buf)
        };
        if let Some(opts) = top_level_fetch_options_method(&call_src) {
            return opts;
        }
    }
    let callee = first[..paren].trim_end();
    let name = callee.rsplit(['.', ' ', '\t']).next().unwrap_or("");
    let verb = name.to_ascii_lowercase();
    if name == "fetch" || name == "EventSource" || matches!(verb.as_str(), "get" | "head" | "options") {
        return Some("GET".into());
    }
    if matches!(verb.as_str(), "post" | "put" | "patch" | "delete") {
        return Some(verb.to_ascii_uppercase());
    }
    None
}

fn top_level_fetch_options_method(call_src: &str) -> Option<Option<String>> {
    let mut masked = String::with_capacity(call_src.len());
    let mut block = false;
    for (i, line) in call_src.lines().enumerate() {
        if i > 0 {
            masked.push('\n');
        }
        let (clean, next_block) = strip_js_comments(line, block);
        masked.push_str(&clean);
        block = next_block;
    }
    let open_paren = masked.find('(')?;
    let rest = &masked[open_paren + 1..];
    let bytes = rest.as_bytes();
    let mut i = 0;
    let mut paren_depth = 0i32;
    let mut brace_depth = 0i32;
    let mut bracket_depth = 0i32;
    let mut in_str: Option<u8> = None;
    let mut prev_tok = String::new();
    let mut arg_index = 0usize;
    let mut opts0_start: Option<usize> = None;
    let mut opts0: Option<(usize, usize)> = None;
    let mut opts1_start: Option<usize> = None;
    let mut opts1: Option<(usize, usize)> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_str {
            if b == b'\\' && i + 1 < bytes.len() {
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
        if b == b'/' {
            let re_end = crate::parsers::js_source::regex_literal_end(rest, i, &prev_tok);
            if re_end > i {
                i = re_end;
                prev_tok.clear();
                prev_tok.push(')');
                continue;
            }
        }
        match b {
            b'\'' | b'"' | b'`' => {
                in_str = Some(b);
                i += 1;
                continue;
            }
            b'(' => paren_depth += 1,
            b')' => {
                if paren_depth == 0 {
                    break;
                }
                paren_depth -= 1;
            }
            b'[' => bracket_depth += 1,
            b']' => bracket_depth -= 1,
            b'{' => {
                if paren_depth == 0 && brace_depth == 0 && bracket_depth == 0 {
                    if arg_index == 0 && opts0_start.is_none() {
                        opts0_start = Some(i + 1);
                    } else if arg_index == 1 && opts1_start.is_none() {
                        opts1_start = Some(i + 1);
                    }
                }
                brace_depth += 1;
            }
            b'}' => {
                brace_depth -= 1;
                if brace_depth == 0 && paren_depth == 0 && bracket_depth == 0 {
                    if let Some(s) = opts0_start && opts0.is_none() {
                        opts0 = Some((s, i));
                    } else if let Some(s) = opts1_start && opts1.is_none() {
                        opts1 = Some((s, i));
                        break;
                    }
                }
            }
            b',' if paren_depth == 0 && brace_depth == 0 && bracket_depth == 0 => arg_index += 1,
            _ => {}
        }
        i += crate::parsers::js_source::update_prev_tok(bytes, i, &mut prev_tok);
    }
    let (start, end) = match (opts1, opts1_start, opts0, opts0_start) {
        (Some(span), _, _, _) => span,
        (None, Some(s), _, _) => (s, rest.len()),
        (None, None, Some(span), _) => span,
        (None, None, None, Some(s)) => (s, rest.len()),
        _ => return None,
    };
    let body = &rest[start..end];
    let bb = body.as_bytes();
    let mut j = 0;
    let mut d_paren = 0i32;
    let mut d_brace = 0i32;
    let mut d_bracket = 0i32;
    let mut in_s: Option<u8> = None;
    let mut p_tok = String::new();
    let mut seg_start = 0usize;
    while j <= bb.len() {
        let at_end = j == bb.len();
        let b = if at_end { b',' } else { bb[j] };
        if !at_end {
            if let Some(q) = in_s {
                if b == b'\\' && j + 1 < bb.len() {
                    j += 2;
                    continue;
                }
                if b == q {
                    in_s = None;
                    p_tok.clear();
                    p_tok.push(q as char);
                }
                j += 1;
                continue;
            }
            if b == b'/' {
                let re_end = crate::parsers::js_source::regex_literal_end(body, j, &p_tok);
                if re_end > j {
                    j = re_end;
                    p_tok.clear();
                    p_tok.push(')');
                    continue;
                }
            }
            match b {
                b'\'' | b'"' | b'`' => {
                    in_s = Some(b);
                    j += 1;
                    continue;
                }
                b'(' => d_paren += 1,
                b')' => d_paren -= 1,
                b'{' => d_brace += 1,
                b'}' => d_brace -= 1,
                b'[' => d_bracket += 1,
                b']' => d_bracket -= 1,
                _ => {}
            }
            if !(b == b',' && d_paren == 0 && d_brace == 0 && d_bracket == 0) {
                j += crate::parsers::js_source::update_prev_tok(bb, j, &mut p_tok);
                continue;
            }
        }
        if b == b',' && d_paren == 0 && d_brace == 0 && d_bracket == 0 {
            let prop = body[seg_start..j].trim();
            if let Some(m) = fetch_method_val().captures(prop) {
                return Some(Some(m[1].to_ascii_uppercase()));
            }
            if fetch_method_key().is_match(prop) {
                return Some(None);
            }
            seg_start = j + 1;
            p_tok.clear();
        }
        j += 1;
    }
    None
}

fn module_literals(js: &JsSource) -> LiteralPositions {
    let mut out = LiteralPositions::new();
    for (i, token) in js.tokens.iter().enumerate() {
        if !(token.text.starts_with("'./")
            || token.text.starts_with("\"./")
            || token.text.starts_with("'../")
            || token.text.starts_with("\"../"))
        {
            continue;
        }
        if matches!(js.text_at(i as isize - 1), "from" | "import")
            || js.words_are(i.saturating_sub(2), i, &["require", "("])
            || js.words_are(i.saturating_sub(2), i, &["import", "("])
        {
            out.entry(token.line).or_default().insert(token.column);
        }
    }
    out
}

pub fn has_js_api_signal(src: &str, api_prefixes: &[String]) -> bool {
    let prefs = prefixes_or_default(api_prefixes);
    prefs.iter().any(|p| src.contains(p))
        || src.contains("axios")
        || (src.contains("class ") && src.contains("fetch") && src.contains("${this."))
}

pub(crate) fn extract_api_calls_pure(
    lines: &[String],
    rel: &str,
    patterns: &ApiRequestPatterns,
) -> Vec<ApiCall> {
    let ApiRequestPatterns { prefixes: api_prefixes, call: call_pat, literal: str_pat } = patterns;
    let mut out = Vec::new();
    let mut in_block = false;
    for (idx, raw_line) in lines.iter().enumerate() {
        let lineno = idx + 1;
        let line: std::borrow::Cow<'_, str> =
            if !in_block && !raw_line.contains("//") && !raw_line.contains("/*") {
                std::borrow::Cow::Borrowed(raw_line.as_str())
            } else {
                let (stripped, next) = strip_js_comments(raw_line, in_block);
                in_block = next;
                std::borrow::Cow::Owned(stripped)
            };
        if !api_prefixes.iter().any(|p| line.contains(p)) {
            continue;
        }
        let mut call_matches: HashMap<usize, regex::Captures> = HashMap::new();
        let mut raw_refs: Vec<(String, usize, &str)> = Vec::new();
        let mut spans: Vec<(usize, usize)> = Vec::new();
        for m in call_pat.captures_iter(&line) {
            let start = m.get(0).unwrap().start();
            let g1 = m.get(1).unwrap();
            spans.push((g1.start(), g1.end()));
            raw_refs.push((g1.as_str().to_string(), start, "call"));
            call_matches.insert(start, m);
        }
        for m in str_pat.captures_iter(&line) {
            let g1 = m.get(1).unwrap();
            if spans.iter().any(|(a, b)| *a <= g1.start() && g1.start() < *b) {
                continue;
            }
            raw_refs.push((g1.as_str().to_string(), m.get(0).unwrap().start(), "ref"));
        }
        for (raw_cand, start, via) in raw_refs {
            let pref = find_prefix_idx(&raw_cand, api_prefixes);
            if pref < 0 {
                continue;
            }
            let mut path = raw_cand[pref as usize..].to_string();
            let lit_start = if via == "call" {
                call_matches.get(&start).and_then(|m| m.get(1)).map(|g| g.start().saturating_sub(1)).unwrap_or(usize::MAX)
            } else if via == "ref" {
                start
            } else {
                usize::MAX
            };
            let dyn_url = if lit_start != usize::MAX { concat_url(&line, lit_start) } else { None };
            let mut method = if via == "call" { infer_fetch_method(lines, idx, start) } else { None };
            if lit_start != usize::MAX
                && let Some(vm) = verb_prefix().captures(&line[..lit_start.min(line.len())]) {
                    method = Some(vm[1].to_string());
                }
            if let Some(dyn_url) = &dyn_url {
                let idxp = find_prefix_idx(dyn_url, api_prefixes);
                if idxp < 0 {
                    continue;
                }
                path = dyn_url[idxp as usize..].to_string();
            }
            let mut shown = path.clone();
            let mut is_rel = true;
            let mut host = String::new();
            let mut origin_dynamic = false;
            let mut via = via.to_string();
            if via == "ref" {
                if lit_start != usize::MAX {
                    let prefix = &line[..lit_start.min(line.len())];
                    if non_request_ref_prefix().is_match(prefix)
                        || ((rel.contains(".vitepress/") || line.contains("activeMatch"))
                            && prefix.trim_end().ends_with("link:"))
                    {
                        via = "path_ref".into();
                    }
                }
                if (line.contains("//") || line.contains("${")) && lit_start != usize::MAX
                    && let Some(literal) = str_pat.captures(&line[lit_start..]) {
                        let raw_ref = literal.get(1).unwrap().as_str();
                        host = api_host(raw_ref);
                        origin_dynamic = raw_ref.starts_with("${");
                        is_rel = host.is_empty() && !origin_dynamic;
                        if is_absolute_url(raw_ref) {
                            shown = raw_ref.to_string();
                        }
                    }
            }
            if via == "call"
                && let Some(m) = call_matches.get(&start) {
                    let raw_full = m.get(1).unwrap().as_str();
                    host = api_host(raw_full);
                    let before = &line[start..m.get(1).unwrap().start()];
                    let callee = before.split('(').next().unwrap_or("").rsplit('.').next().unwrap_or("");
                    if PATH_PREDICATES.contains(&callee) {
                        via = "path_ref".into();
                        method = None;
                    }
                    let full_call = m.get(0).unwrap().as_str();
                    let prefix_part = full_call.find(raw_full).map(|i| &full_call[..i]).unwrap_or("");
                    origin_dynamic = raw_full.starts_with("${") || prefix_part.contains('+');
                    is_rel = host.is_empty() && !origin_dynamic;
                    if is_absolute_url(raw_full) {
                        shown = raw_full.to_string();
                    }
                }
            if dyn_url.as_ref().is_some_and(|d| is_absolute_url(d)) {
                shown = dyn_url.clone().unwrap();
            }
            let mut call = ApiCall::new(shown, normalize_api_path(&path), rel, lineno, via);
            call.method = method;
            call.is_relative = is_rel;
            call.dynamic = dyn_url.is_some();
            call.host = host;
            call.origin_dynamic = origin_dynamic;
            out.push(call);
        }
    }
    out
}

pub(crate) fn extract_api_calls_with_patterns(
    lines: &[String],
    rel: &str,
    fp: &str,
    cache: &mut FileCache,
    patterns: &ApiRequestPatterns,
    options: ApiScanOptions<'_>,
) -> Vec<ApiCall> {
    extract_api_calls(lines, rel, fp, cache, patterns, options)
}

pub fn extract_api_calls_from_lines(
    lines: &[String],
    rel: &str,
    fp: &str,
    cache: &mut FileCache,
    api_prefixes: &[String],
    options: ApiScanOptions<'_>,
) -> Vec<ApiCall> {
    extract_api_calls_with_patterns(lines, rel, fp, cache, &ApiRequestPatterns::new(api_prefixes), options)
}

pub(super) fn extract_api_calls(
    lines: &[String],
    rel: &str,
    fp: &str,
    cache: &mut FileCache,
    patterns: &ApiRequestPatterns,
    options: ApiScanOptions<'_>,
) -> Vec<ApiCall> {
    let ApiRequestPatterns { prefixes: api_prefixes, call: call_pat, literal: str_pat } = patterns;
    let ApiScanOptions { is_js_file, include_enclosing_fn, route_literals, imported, http_wrappers } = options;
    let mut out = Vec::new();
    let mut client_literals = LiteralPositions::new();
    let mut module_literals_map = LiteralPositions::new();
    if is_js_file {
        let is_vue = rel.ends_with(".vue");
        let vue_src = if is_vue { lines.join("\n") } else { String::new() };
        let (has_prefix, has_axios, has_wrappers, has_modules, has_http) = {
            let src: &str = if is_vue { &vue_src } else { cache.text_ref(fp) };
            let has_prefix = api_prefixes.iter().any(|p| src.contains(p));
            let has_axios = imported.is_some_and(|m| !m.is_empty()) || src.contains("axios");
            let has_wrappers = src.contains("class ") && src.contains("fetch") && src.contains("${this.");
            let has_modules = has_prefix && src.contains("./") && ["import", "export", "require"].iter().any(|w| src.contains(w));
            let has_http = http_wrappers.is_some_and(|w| !w.is_empty());
            (has_prefix, has_axios, has_wrappers, has_modules, has_http)
        };
        if !(has_prefix || has_axios || has_wrappers || has_http) {
            return out;
        }
        if has_axios || has_modules || has_wrappers || has_http {
            let js = if is_vue { JsSource::new(&vue_src).into() } else { cache.shared_js(fp) };
            if has_modules {
                module_literals_map = module_literals(&js);
            }
            let mut calls = Vec::new();
            if has_axios {
                let (axios, lits) = axios_calls(&js, route_literals, imported);
                client_literals = lits;
                calls = axios;
            }
            if has_wrappers {
                for (token, url, path, method) in class_request_calls(&js) {
                    client_literals.entry(url.line).or_default().insert(url.column);
                    calls.push((token, path, method));
                }
            }
            for (token, raw, method) in calls {
                let idx = find_prefix_idx(&raw, api_prefixes);
                if idx < 0 {
                    continue;
                }
                let path = raw[idx as usize..].to_string();
                let mut call = ApiCall::new(
                    if is_absolute_url(&raw) { raw.clone() } else { path.clone() },
                    normalize_api_path(&path),
                    rel,
                    token.line,
                    "call",
                );
                call.method = method;
                call.enclosing_fn = if include_enclosing_fn { js_fn_at(fp, token.line, cache) } else { String::new() };
                call.is_relative = !is_absolute_url(&raw) && !raw.starts_with("${");
                call.dynamic = raw.contains("${");
                call.host = api_host(&raw);
                call.origin_dynamic = raw.starts_with("${");
                out.push(call);
            }
            if let Some(wrappers) = http_wrappers {
                out.extend(configured_http_calls(
                    &js, wrappers, rel, fp, cache, &mut client_literals, include_enclosing_fn,
                ));
            }
        }
        if !has_prefix {
            if has_http {
                out.sort_by_key(|c| c.line);
            }
            return out;
        }
    }
    let mut in_block = false;
    for (idx, raw_line) in lines.iter().enumerate() {
        let lineno = idx + 1;
        let line: std::borrow::Cow<'_, str> =
            if !in_block && !raw_line.contains("//") && !raw_line.contains("/*") {
                std::borrow::Cow::Borrowed(raw_line.as_str())
            } else {
                let (stripped, next) = strip_js_comments(raw_line, in_block);
                in_block = next;
                std::borrow::Cow::Owned(stripped)
            };
        if !api_prefixes.iter().any(|p| line.contains(p)) {
            continue;
        }
        let mut call_matches: HashMap<usize, regex::Captures> = HashMap::new();
        let mut raw_refs: Vec<(String, usize, &str)> = Vec::new();
        let mut spans: Vec<(usize, usize)> = Vec::new();
        for m in call_pat.captures_iter(&line) {
            let start = m.get(0).unwrap().start();
            let g1 = m.get(1).unwrap();
            spans.push((g1.start(), g1.end()));
            raw_refs.push((g1.as_str().to_string(), start, "call"));
            call_matches.insert(start, m);
        }
        for m in str_pat.captures_iter(&line) {
            let g1 = m.get(1).unwrap();
            if spans.iter().any(|(a, b)| *a <= g1.start() && g1.start() < *b) {
                continue;
            }
            raw_refs.push((g1.as_str().to_string(), m.get(0).unwrap().start(), "ref"));
        }
        for (raw_cand, start, via) in raw_refs {
            let pref = find_prefix_idx(&raw_cand, api_prefixes);
            if pref < 0 {
                continue;
            }
            let mut path = raw_cand[pref as usize..].to_string();
            let lit_start = if via == "call" {
                call_matches.get(&start).and_then(|m| m.get(1)).map(|g| g.start().saturating_sub(1)).unwrap_or(usize::MAX)
            } else if via == "ref" {
                start
            } else {
                usize::MAX
            };
            if client_literals.get(&lineno).is_some_and(|c| c.contains(&lit_start))
                || module_literals_map.get(&lineno).is_some_and(|c| c.contains(&lit_start))
                || route_literals.is_some_and(|r| r.get(&lineno).is_some_and(|c| c.contains(&lit_start)))
            {
                continue;
            }
            let dyn_url = if lit_start != usize::MAX { concat_url(&line, lit_start) } else { None };
            let mut method = if via == "call" { infer_fetch_method(lines, idx, start) } else { None };
            if lit_start != usize::MAX
                && let Some(vm) = verb_prefix().captures(&line[..lit_start.min(line.len())]) {
                    method = Some(vm[1].to_string());
                }
            if let Some(dyn_url) = &dyn_url {
                let idxp = find_prefix_idx(dyn_url, api_prefixes);
                if idxp < 0 {
                    continue;
                }
                path = dyn_url[idxp as usize..].to_string();
            }
            let mut shown = path.clone();
            let mut is_rel = true;
            let mut host = String::new();
            let mut origin_dynamic = false;
            let mut via = via.to_string();
            if via == "ref" {
                if lit_start != usize::MAX {
                    let prefix = &line[..lit_start.min(line.len())];
                    if non_request_ref_prefix().is_match(prefix)
                        || ((rel.contains(".vitepress/") || line.contains("activeMatch"))
                            && prefix.trim_end().ends_with("link:"))
                    {
                        via = "path_ref".into();
                    }
                }
                if (line.contains("//") || line.contains("${")) && lit_start != usize::MAX
                    && let Some(literal) = str_pat.captures(&line[lit_start..]) {
                        let raw_ref = literal.get(1).unwrap().as_str();
                        host = api_host(raw_ref);
                        origin_dynamic = raw_ref.starts_with("${");
                        is_rel = host.is_empty() && !origin_dynamic;
                        if is_absolute_url(raw_ref) {
                            shown = raw_ref.to_string();
                        }
                    }
            }
            if via == "call"
                && let Some(m) = call_matches.get(&start) {
                    let raw_full = m.get(1).unwrap().as_str();
                    host = api_host(raw_full);
                    let before = &line[start..m.get(1).unwrap().start()];
                    let callee = before.split('(').next().unwrap_or("").rsplit('.').next().unwrap_or("");
                    if PATH_PREDICATES.contains(&callee) {
                        via = "path_ref".into();
                        method = None;
                    }
                    let full_call = m.get(0).unwrap().as_str();
                    let prefix_part = full_call.find(raw_full).map(|i| &full_call[..i]).unwrap_or("");
                    origin_dynamic = raw_full.starts_with("${") || prefix_part.contains('+');
                    is_rel = host.is_empty() && !origin_dynamic;
                    if is_absolute_url(raw_full) {
                        shown = raw_full.to_string();
                    }
                }
            if dyn_url.as_ref().is_some_and(|d| is_absolute_url(d)) {
                shown = dyn_url.clone().unwrap();
            }
            let mut call = ApiCall::new(shown, normalize_api_path(&path), rel, lineno, via);
            call.method = method;
            call.enclosing_fn = if is_js_file && include_enclosing_fn { js_fn_at(fp, lineno, cache) } else { String::new() };
            call.is_relative = is_rel;
            call.dynamic = dyn_url.is_some();
            call.host = host;
            call.origin_dynamic = origin_dynamic;
            out.push(call);
        }
    }
    if !client_literals.is_empty() || http_wrappers.is_some_and(|w| !w.is_empty()) {
        out.sort_by_key(|c| c.line);
    }
    out
}
