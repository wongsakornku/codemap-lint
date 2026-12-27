use super::*;

fn axios_base(js: &JsSource, fields: &HashMap<String, (usize, usize)>, literals: &mut LiteralPositions) -> Option<String> {
    let span = *fields.get("baseURL")?;
    if let Some(base) = js.literal(span, true) {
        literals.entry(base.line).or_default().insert(base.column);
        return base.literal(true);
    }
    None
}

fn axios_clients(js: &JsSource) -> (AxiosClients, AxiosClients, LiteralPositions) {
    let bindings = js.bindings(false);
    let mut libraries: HashSet<String> = bindings
        .iter()
        .filter(|b| b.module == "axios" && (b.member == "default" || b.member == "*"))
        .map(|b| b.local.clone())
        .collect();
    let mut declared: HashSet<String> = bindings.iter().map(|b| b.local.clone()).collect();
    for (i, token) in js.tokens.iter().enumerate() {
        if matches!(token.text.as_str(), "const" | "let" | "var" | "function") {
            declared.insert(js.text(i + 1).to_string());
        }
    }
    if !declared.contains("axios") {
        libraries.insert("axios".into());
    }
    let mut clients: AxiosClients = libraries.iter().map(|name| (name.clone(), Some(String::new()))).collect();
    let mut literals = LiteralPositions::new();
    let mut configs: HashMap<String, usize> = HashMap::new();
    let mut exports: HashMap<String, String> = HashMap::new();
    for (i, token) in js.tokens.iter().enumerate() {
        if token.text == "export" && js.text(i + 1) == "{" {
            for (start, end) in js.parts(i + 1) {
                if end > 0 {
                    exports.insert(js.text(end - 1).to_string(), js.text(start).to_string());
                }
            }
        }
        let direct = token.text == "export" && js.text(i + 1) == "default";
        let (mut name, rhs) = if direct {
            let name = js.text(i + 2).to_string();
            exports.insert("default".into(), name.clone());
            (name, i + 2)
        } else if matches!(token.text.as_str(), "const" | "let" | "var") && is_identifier(js.text(i + 1)) {
            let name = js.text(i + 1).to_string();
            let mut assign = i + 2;
            if js.text(assign) == ":" {
                while !matches!(js.text(assign), "=" | ";" | "{" | "") {
                    assign += 1;
                }
            }
            if js.text(assign) != "=" {
                continue;
            }
            let rhs = assign + 1;
            if js.text(rhs) == "{" {
                configs.insert(name.clone(), rhs);
            }
            if js.text_at(i as isize - 1) == "export" {
                exports.insert(name.clone(), name.clone());
            }
            (name, rhs)
        } else {
            continue;
        };
        if !libraries.contains(js.text(rhs)) || !js.words_are(rhs + 1, rhs + 4, &[".", "create", "("]) {
            continue;
        }
        let options = js.parts(rhs + 3);
        let mut base: Option<String> = Some(String::new());
        if let Some(&(start, end)) = options.first() {
            let obj = if end == start + 1 {
                *configs.get(js.text(start)).unwrap_or(&start)
            } else {
                start
            };
            let fields = js.properties(obj);
            if fields.contains_key("baseURL") {
                base = axios_base(js, &fields, &mut literals);
            } else if js.text(obj) != "{" {
                base = None;
            }
        }
        if direct {
            name = "default".into();
            exports.insert("default".into(), "default".into());
        }
        clients.insert(name, base);
    }
    let exported = exports
        .into_iter()
        .filter_map(|(key, name)| clients.get(&name).cloned().map(|base| (key, base)))
        .collect();
    (clients, exported, literals)
}

pub fn imported_axios_clients(files: &[String], root: &Path, cache: &mut FileCache) -> HashMap<String, AxiosClients> {
    let sources: HashMap<String, String> = files.iter().map(|fp| (rel_path(fp, root), fp.clone())).collect();
    let source_set: HashSet<String> = sources.keys().cloned().collect();
    let mut exports = HashMap::new();
    for (rel, fp) in &sources {
        let src = cache.read_text(fp);
        if src.contains("axios") && src.contains("create") && src.contains("export") {
            let js = cache.shared_js(fp);
            let (_, exported, _) = axios_clients(&js);
            if !exported.is_empty() {
                exports.insert(rel.clone(), exported);
            }
        }
    }
    let mut imports = HashMap::new();
    if !exports.is_empty() {
        for (rel, fp) in &sources {
            let src = cache.read_text(fp);
            if !src.contains("./") || (!src.contains("import") && !src.contains("require")) {
                continue;
            }
            let js = cache.shared_js(fp);
            for binding in js.bindings(false) {
                let target = resolve_module(rel, &binding.module, &source_set);
                if let Some(exported) = exports.get(&target)
                    && let Some(base) = exported.get(&binding.member) {
                        imports.entry(rel.clone()).or_insert_with(HashMap::new).insert(binding.local, base.clone());
                    }
            }
        }
    }
    imports
}

fn shadowed_wrapper_names(js: &JsSource, names: &HashSet<String>) -> HashSet<String> {
    let mut rebound = HashSet::new();
    for (i, token) in js.tokens.iter().enumerate() {
        if matches!(token.text.as_str(), "const" | "let" | "var" | "function" | "class") {
            let start = i + 1;
            let end = js.closes.get(&start).copied().unwrap_or(start);
            for word in js.words(start, end + 1) {
                if names.contains(word) {
                    rebound.insert(word.to_string());
                }
            }
        }
        if names.contains(&token.text) && js.text(i + 1) == "=>" {
            rebound.insert(token.text.clone());
        }
        if token.text != "(" || !js.closes.contains_key(&i) || !matches!(js.text(js.closes[&i] + 1), "=>" | "{" | ":") {
            continue;
        }
        if matches!(js.text_at(i as isize - 1), "if" | "while" | "for" | "switch" | "with") {
            continue;
        }
        for (mut start, _) in js.parts(i) {
            if js.words_are(start, start + 3, &[".", ".", "."]) {
                start += 3;
            }
            let end = if matches!(js.text(start), "{" | "[") {
                js.closes.get(&start).copied().unwrap_or(start)
            } else {
                start
            };
            if !matches!(js.text(start + 1), "(" | ".") {
                for word in js.words(start, end + 1) {
                    if names.contains(word) {
                        rebound.insert(word.to_string());
                    }
                }
            }
        }
    }
    rebound
}

pub fn imported_http_wrappers(
    files: &[String],
    root: &Path,
    cache: &mut FileCache,
    rules: &[HttpWrapper],
) -> ImportedHttpWrappers {
    if rules.is_empty() {
        return HashMap::new();
    }
    let sources: HashMap<String, String> = files.iter().map(|fp| (rel_path(fp, root), fp.clone())).collect();
    let source_set: HashSet<String> = sources.keys().cloned().collect();
    let configured: HashMap<(String, String), HttpWrapper> = rules
        .iter()
        .map(|rule| ((rule.module.clone(), rule.symbol.clone()), rule.clone()))
        .collect();
    let mut imports = HashMap::new();
    for (rel, fp) in &sources {
        let source = cache.read_text(fp);
        if !source.contains("import") || !source.contains("./") {
            continue;
        }
        let js = cache.shared_js(fp);
        let mut bindings: HashMap<String, HttpWrapper> = HashMap::new();
        for binding in js.bindings(true) {
            let target = resolve_module(rel, &binding.module, &source_set);
            if let Some(rule) = configured.get(&(target, binding.member.clone())) {
                bindings.insert(binding.local, rule.clone());
            }
        }
        if !bindings.is_empty() {
            let names: HashSet<String> = bindings.keys().cloned().collect();
            for name in shadowed_wrapper_names(&js, &names) {
                bindings.remove(&name);
            }
            if !bindings.is_empty() {
                imports.insert(rel.clone(), bindings);
            }
        }
    }
    imports
}

pub(super) fn axios_calls(
    js: &JsSource,
    route_literals: Option<&LiteralPositions>,
    imported: Option<&AxiosClients>,
) -> (Vec<(Token, String, Option<String>)>, LiteralPositions) {
    let (mut clients, _, mut literals) = axios_clients(js);
    if let Some(imported) = imported {
        for (k, v) in imported {
            clients.insert(k.clone(), v.clone());
        }
    }
    let mut calls = Vec::new();
    for (i, token) in js.tokens.iter().enumerate() {
        if !clients.contains_key(&token.text) || js.text_at(i as isize - 1) == "." {
            continue;
        }
        let member = if js.text(i + 1) == "." { js.text(i + 2) } else { "" };
        if !member.is_empty() && !AXIOS_METHODS.contains(&member) && member != "request" {
            continue;
        }
        let opening = js.call_opening(i + if member.is_empty() { 1 } else { 3 });
        if opening < 0 {
            continue;
        }
        let args = js.parts(opening as usize);
        if args.is_empty() {
            continue;
        }
        let mut fields = js.properties(args[0].0);
        let mut method = if AXIOS_METHODS.contains(&member) {
            Some(member.to_ascii_uppercase())
        } else {
            Some("GET".into())
        };
        let mut base = clients.get(&token.text).cloned().unwrap_or(Some(String::new()));
        let url = if AXIOS_METHODS.contains(&member) || (member.is_empty() && js.text(args[0].0) != "{") {
            let options_index = if matches!(member, "post" | "put" | "patch") { 2 } else { 1 };
            fields = if args.len() > options_index {
                js.properties(args[options_index].0)
            } else {
                HashMap::new()
            };
            js.literal(args[0], true).cloned()
        } else {
            js.literal(*fields.get("url").unwrap_or(&(0, 0)), true).cloned()
        };
        if fields.contains_key("baseURL") {
            base = axios_base(js, &fields, &mut literals);
        }
        if !AXIOS_METHODS.contains(&member) && fields.contains_key("method") {
            let value = fields.get("method").and_then(|span| js.literal(*span, false));
            method = value.and_then(|v| v.literal(false)).map(|s| s.to_ascii_uppercase());
        }
        let Some(url) = url else { continue };
        if route_literals.is_some_and(|lits| lits.get(&url.line).is_some_and(|cols| cols.contains(&url.column))) {
            continue;
        }
        let mut path = url.literal(true).unwrap_or_default();
        literals.entry(url.line).or_default().insert(url.column);
        if !path.is_empty() && !is_absolute_url(&path) && !path.starts_with("${") {
            match &base {
                None => path = format!("${{baseURL}}/{}", path.trim_start_matches('/')),
                Some(base) if !base.is_empty() => {
                    path = join_url_prefix(base, &format!("/{}", path.trim_start_matches('/')));
                }
                _ => {}
            }
        }
        if !path.is_empty() {
            calls.push((token.clone(), path, method));
        }
    }
    (calls, literals)
}

pub(super) fn class_request_calls(js: &JsSource) -> Vec<(Token, Token, String, Option<String>)> {
    static CLASS_FETCH_RE: OnceLock<Regex> = OnceLock::new();
    static QUERY_TAIL_RE: OnceLock<Regex> = OnceLock::new();
    let class_fetch = CLASS_FETCH_RE.get_or_init(|| Regex::new(r"^\$\{this\.([\w$]+)\}\$\{(.+)\}$").unwrap());
    let query_tail = QUERY_TAIL_RE.get_or_init(|| Regex::new(r"\$\{([\w$]+)\}$").unwrap());
    let mut calls = Vec::new();
    for (i, token) in js.tokens.iter().enumerate() {
        if token.text != "class" || !is_identifier(js.text(i + 1)) || js.text(i + 2) != "{" {
            continue;
        }
        let start = i + 2;
        let end = js.closes.get(&start).copied().unwrap_or(start);
        let mut base_fields: HashMap<String, String> = HashMap::new();
        let mut methods: HashMap<String, String> = HashMap::new();
        let mut query_vars: HashMap<usize, HashSet<String>> = HashMap::new();
        let mut j = start + 1;
        while j < end {
            let name = js.text(j).to_string();
            if is_identifier(&name) && js.text(j + 1) == "="
                && let Some(value) = js.literal((j + 2, j + 3), false) {
                    base_fields.insert(name.clone(), value.literal(false).unwrap_or_default());
                }
            let opening = if is_identifier(&name) { js.call_opening(j + 1) } else { -1 };
            if opening >= 0 {
                let args = js.parts(opening as usize);
                let mut body = js.closes.get(&(opening as usize)).copied().unwrap_or(opening as usize) + 1;
                while !matches!(js.text(body), "{" | ";" | "=" | "" | "}") {
                    body += 1;
                }
                let body_end = js.closes.get(&body).copied().unwrap_or(body);
                if !args.is_empty() && body_end > body {
                    let endpoint = js.text(args[0].0).to_string();
                    let options = if args.len() > 1 { js.text(args[1].0).to_string() } else { String::new() };
                    for k in body + 1..body_end {
                        if !js.words_are(k, k + 2, &["fetch", "("]) {
                            continue;
                        }
                        let fetch_args = js.parts(k + 1);
                        let url = fetch_args.first().and_then(|span| js.literal(*span, true));
                        let Some(url) = url else { continue };
                        let lit = url.literal(true).unwrap_or_default();
                        if let Some(caps) = class_fetch.captures(&lit)
                            && caps.get(2).map(|m| m.as_str()) == Some(endpoint.as_str())
                                && fetch_args.len() > 1
                                && (js.words(fetch_args[1].0, fetch_args[1].1) == [options.as_str()]
                                    || js.words_are(fetch_args[1].0, fetch_args[1].0 + 5, &["{", ".", ".", ".", options.as_str()]))
                            {
                                methods.insert(name.clone(), caps[1].to_string());
                            }
                    }
                    let mut names = HashSet::new();
                    for k in body + 1..body_end {
                        if js.text(k) != "const" || js.text(k + 2) != "=" || js.text(k + 4) != "?" {
                            continue;
                        }
                        let query = js.literal((k + 5, k + 6), true);
                        let empty = js.literal((k + 7, k + 8), false);
                        if query.is_some_and(|q| q.literal(true).unwrap_or_default().starts_with('?'))
                            && js.text(k + 6) == ":"
                            && empty.is_some_and(|e| e.literal(false).as_deref() == Some(""))
                        {
                            names.insert(js.text(k + 1).to_string());
                        }
                    }
                    if !names.is_empty() {
                        for k in body + 1..body_end {
                            if js.words_are(k, k + 2, &["this", "."]) {
                                query_vars.insert(k, names.clone());
                            }
                        }
                    }
                    j = body_end;
                }
            }
            j = js.closes.get(&j).copied().unwrap_or(j) + 1;
        }
        if methods.is_empty() {
            continue;
        }
        for j in start + 1..end {
            if !js.words_are(j, j + 2, &["this", "."]) {
                continue;
            }
            let name = js.text(j + 2);
            let Some(field) = methods.get(name) else { continue };
            let base = base_fields.get(field).cloned().unwrap_or_default();
            let opening = js.call_opening(j + 3);
            if opening < 0 {
                continue;
            }
            let args = js.parts(opening as usize);
            let url = args.first().and_then(|span| js.literal(*span, true)).cloned();
            let Some(url) = url else { continue };
            let mut path = url.literal(true).unwrap_or_default();
            if !base.starts_with('/') || !path.starts_with('/') {
                continue;
            }
            let mut method = Some("GET".into());
            if args.len() > 1 {
                let fields = js.properties(args[1].0);
                if let Some(verb) = fields.get("method").and_then(|span| js.literal(*span, false)) {
                    method = Some(verb.literal(false).unwrap_or_default().to_ascii_uppercase());
                } else if fields.contains_key("method") || js.text(args[1].0) != "{" {
                    method = None;
                }
            }
            if let Some(names) = query_vars.get(&j)
                && let Some(caps) = query_tail.captures(&path)
                    && names.contains(&caps[1]) {
                        path = path[..caps.get(0).unwrap().start()].to_string();
                    }
            calls.push((js.tokens[j].clone(), url, join_url_prefix(&base, &path), method));
        }
    }
    calls
}

pub(super) fn configured_http_calls(
    js: &JsSource,
    wrappers: &HashMap<String, HttpWrapper>,
    rel: &str,
    fp: &str,
    cache: &mut FileCache,
    literals: &mut LiteralPositions,
    include_enclosing_fn: bool,
) -> Vec<ApiCall> {
    let mut calls = Vec::new();
    for (i, token) in js.tokens.iter().enumerate() {
        let Some(rule) = wrappers.get(&token.text) else { continue };
        if matches!(js.text_at(i as isize - 1), "." | "new" | "function") {
            continue;
        }
        let start = if js.words_are(i + 1, i + 3, &["?", "."]) { i + 3 } else { i + 1 };
        let opening = js.call_opening(start);
        if opening < 0 {
            continue;
        }
        let close = js.closes.get(&(opening as usize)).copied().unwrap_or(opening as usize);
        if js.text(close + 1) == "{" {
            continue;
        }
        let args = js.parts(opening as usize);
        let spread = args
            .iter()
            .position(|(s, _)| js.words_are(*s, *s + 3, &[".", ".", "."]))
            .unwrap_or(args.len());
        let mut values: HashMap<&str, String> = HashMap::new();
        for (kind, index) in [("method", rule.method_arg), ("path", rule.path_arg)] {
            let spans = if index < spread {
                args.get(index).copied().into_iter().collect::<Vec<_>>()
            } else {
                args.get(spread..).unwrap_or(&[]).to_vec()
            };
            for (s, e) in &spans {
                for arg in js.tokens.get(*s..*e).unwrap_or(&[]) {
                    if arg.literal(true).is_some() {
                        literals.entry(arg.line).or_default().insert(arg.column);
                    }
                }
            }
            if index < spread
                && let Some(value) = args.get(index).and_then(|span| js.literal(*span, false))
                    && let Some(lit) = value.literal(false) {
                        values.insert(kind, lit);
                    }
        }
        let verb = values.get("method").cloned().unwrap_or_default();
        let method = if ident_verb().is_match(&verb) { Some(verb.to_ascii_uppercase()) } else { None };
        let raw = values.get("path").cloned().unwrap_or_default();
        let mut norm = String::new();
        let mut host = String::new();
        if !raw.contains('\\') && !raw.chars().any(|c| c.is_whitespace()) {
            if raw.starts_with('/') && !raw.starts_with("//") {
                norm = normalize_api_path(&raw);
            } else if raw.starts_with("http://") || raw.starts_with("https://") || raw.starts_with("//") {
                host = api_host(&raw);
                if !host.is_empty() {
                    norm = normalize_api_path(&url_path(&raw));
                }
            }
        }
        let mut unresolved = Vec::new();
        if method.is_none() {
            unresolved.push("method".into());
        }
        if norm.is_empty() {
            unresolved.push("path".into());
        }
        let mut call = ApiCall::new(if norm.is_empty() { String::new() } else { raw }, norm, rel, token.line, "call");
        call.method = method;
        call.enclosing_fn = if include_enclosing_fn { js_fn_at(fp, token.line, cache) } else { String::new() };
        call.is_relative = host.is_empty();
        call.host = host;
        call.wrapper = token.text.clone();
        call.unresolved_arguments = unresolved;
        calls.push(call);
    }
    calls
}
