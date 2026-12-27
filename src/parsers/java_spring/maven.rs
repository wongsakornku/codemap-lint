use super::*;

#[derive(Clone, Debug)]
struct XmlElem {
    tag: String,
    text: String,
    children: Vec<XmlElem>,
}

impl XmlElem {
    fn find<'a>(&'a self, tag: &str) -> Option<&'a XmlElem> {
        self.children.iter().find(|c| c.tag == tag)
    }
    fn findall<'a>(&'a self, path: &str) -> Vec<&'a XmlElem> {
        let mut nodes = vec![self];
        for part in path.split('/') {
            let mut next = Vec::new();
            for node in nodes {
                if part == "*" {
                    next.extend(node.children.iter());
                } else {
                    next.extend(node.children.iter().filter(|c| c.tag == part));
                }
            }
            nodes = next;
        }
        nodes
    }
    fn findtext(&self, tag: &str) -> String {
        self.find(tag).map(|n| n.text.clone()).unwrap_or_default()
    }
    fn iter_tag<'a>(&'a self, tag: &str, out: &mut Vec<&'a XmlElem>) {
        if self.tag == tag {
            out.push(self);
        }
        for child in &self.children {
            child.iter_tag(tag, out);
        }
    }
}

fn local_tag(name: &str) -> String {
    name.rsplit('}').next().unwrap_or(name).rsplit(':').next().unwrap_or(name).to_string()
}

fn parse_xml(text: &str) -> Option<XmlElem> {
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    skip_xml_misc(&chars, &mut i);
    let root = parse_xml_elem(&chars, &mut i)?;
    skip_xml_misc(&chars, &mut i);
    if i != chars.len() {
        return None;
    }
    Some(root)
}

fn skip_xml_misc(chars: &[char], i: &mut usize) {
    loop {
        while *i < chars.len() && chars[*i].is_whitespace() {
            *i += 1;
        }
        if chars.get(*i) == Some(&'<') && chars.get(*i + 1) == Some(&'!') && chars.get(*i + 2) == Some(&'-') && chars.get(*i + 3) == Some(&'-') {
            *i += 4;
            while *i + 2 < chars.len() && !(chars[*i] == '-' && chars[*i + 1] == '-' && chars[*i + 2] == '>') {
                *i += 1;
            }
            *i = (*i + 3).min(chars.len());
            continue;
        }
        if chars.get(*i) == Some(&'<') && chars.get(*i + 1) == Some(&'?') {
            *i += 2;
            while *i + 1 < chars.len() && !(chars[*i] == '?' && chars[*i + 1] == '>') {
                *i += 1;
            }
            *i = (*i + 2).min(chars.len());
            continue;
        }
        if chars.get(*i) == Some(&'<') && chars.get(*i + 1) == Some(&'!') {
            *i += 2;
            while *i < chars.len() && chars[*i] != '>' {
                *i += 1;
            }
            *i = (*i + 1).min(chars.len());
            continue;
        }
        break;
    }
}

fn parse_xml_elem(chars: &[char], i: &mut usize) -> Option<XmlElem> {
    skip_xml_misc(chars, i);
    if chars.get(*i) != Some(&'<') || chars.get(*i + 1) == Some(&'/') {
        return None;
    }
    *i += 1;
    let start = *i;
    while *i < chars.len() && !chars[*i].is_whitespace() && chars[*i] != '>' && chars[*i] != '/' {
        *i += 1;
    }
    if start == *i {
        return None;
    }
    let raw_name: String = chars[start..*i].iter().collect();
    let tag = local_tag(&raw_name);
    let mut quote: Option<char> = None;
    while *i < chars.len() {
        let ch = chars[*i];
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
            *i += 1;
            continue;
        }
        if ch == '"' || ch == '\'' {
            quote = Some(ch);
            *i += 1;
            continue;
        }
        if ch == '>' || ch == '/' {
            break;
        }
        *i += 1;
    }
    let mut self_close = false;
    if chars.get(*i) == Some(&'/') {
        self_close = true;
        *i += 1;
    }
    if chars.get(*i) != Some(&'>') {
        return None;
    }
    *i += 1;
    if self_close {
        return Some(XmlElem { tag, text: String::new(), children: Vec::new() });
    }
    let mut text = String::new();
    let mut children = Vec::new();
    let mut seen_child = false;
    loop {
        if *i >= chars.len() {
            return None;
        }
        if chars[*i] == '<' {
            if chars.get(*i + 1) == Some(&'/') {
                *i += 2;
                let cstart = *i;
                while *i < chars.len() && chars[*i] != '>' {
                    *i += 1;
                }
                let close: String = chars[cstart..*i].iter().collect();
                if local_tag(close.trim()) != tag {
                    return None;
                }
                if chars.get(*i) != Some(&'>') {
                    return None;
                }
                *i += 1;
                return Some(XmlElem { tag, text: text.trim().to_string(), children });
            }
            if chars.get(*i + 1) == Some(&'!') || chars.get(*i + 1) == Some(&'?') {
                skip_xml_misc(chars, i);
                continue;
            }
            let child = parse_xml_elem(chars, i)?;
            children.push(child);
            seen_child = true;
        } else {
            if !seen_child {
                text.push(chars[*i]);
            }
            *i += 1;
        }
    }
}

pub fn maven_entries(text: &str, rel: &str) -> Vec<MavenEntry> {
    let Some(project) = parse_xml(text) else { return Vec::new() };
    let clean = xml_comment_re().replace_all(text, |caps: &regex::Captures| "\n".repeat(caps[0].matches('\n').count())).into_owned();
    let tags: Vec<_> = artifact_tag_re().find_iter(&clean).collect();
    let mut nodes = Vec::new();
    project.iter_tag("artifactId", &mut nodes);
    let mut locations: HashMap<usize, usize> = HashMap::new();
    let mut line = 1usize;
    let mut offset = 0usize;
    for (idx, tag) in tags.iter().enumerate() {
        if idx >= nodes.len() {
            break;
        }
        line += clean[offset..tag.start()].matches('\n').count();
        offset = tag.start();
        locations.insert(idx, line);
    }
    let mut result = Vec::new();
    for path in ["dependencies/dependency", "build/plugins/plugin"] {
        for (node_i, node) in project.findall(path).into_iter().enumerate() {
            let Some(artifact) = node.find("artifactId") else { continue };
            if artifact.text.trim().is_empty() {
                continue;
            }
            let mut artifact_nodes = Vec::new();
            project.iter_tag("artifactId", &mut artifact_nodes);
            let loc_idx = artifact_nodes.iter().position(|n| std::ptr::eq(*n, artifact));
            let mut source_roots = BTreeMap::new();
            let mut executions = vec![node];
            executions.extend(node.findall("executions/execution"));
            for execution in executions {
                let sources: Vec<String> = execution
                    .findall("configuration/sourceDirs/*")
                    .into_iter()
                    .filter(|src| !src.text.trim().is_empty())
                    .map(|src| src.text.trim().strip_prefix("${project.basedir}/").unwrap_or(src.text.trim()).to_string())
                    .collect();
                if !sources.is_empty() {
                    let key = {
                        let id = execution.findtext("id");
                        if !id.is_empty() {
                            id
                        } else {
                            let phase = execution.findtext("phase");
                            if !phase.is_empty() { phase } else { "default".into() }
                        }
                    };
                    source_roots.insert(key, sources);
                }
            }
            result.push(MavenEntry {
                kind: node.tag.clone(),
                name: artifact.text.trim().to_string(),
                file: rel.to_string(),
                line: loc_idx.and_then(|i| locations.get(&i).copied()).unwrap_or(1),
                group: node.findtext("groupId"),
                source_roots,
            });
            let _ = node_i;
        }
    }
    result
}
