use regex::Regex;
use std::collections::HashSet;
use std::path::Path;
use std::sync::OnceLock;

use crate::cache::FileCache;
use crate::discovery::rel_path;
use crate::models::{LayerFacts, Location};

fn env_decl() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*#?\s*([A-Z][A-Z0-9_]*)\s*=").unwrap())
}
fn sh_env() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\$\{?([A-Z][A-Z0-9_]*)").unwrap())
}

pub fn extract_env_shell_facts(env_files: &[String], shell_files: &[String], root: &Path, cache: &mut FileCache) -> LayerFacts {
    let mut facts = LayerFacts::default();
    for fp in env_files {
        let rel = rel_path(fp, root);
        for (lineno, line) in cache.read_lines(fp).into_iter().enumerate() {
            if let Some(caps) = env_decl().captures(&line) {
                facts.env_decls.entry(caps[1].to_string()).or_default().push(Location::new(rel.clone(), lineno + 1));
            }
        }
    }
    for fp in shell_files {
        let rel = rel_path(fp, root);
        for (lineno, line) in cache.read_lines(fp).into_iter().enumerate() {
            let keys: HashSet<_> = sh_env().captures_iter(&line).map(|c| c[1].to_string()).collect();
            for k in keys {
                facts.env_sh.entry(k).or_default().push(Location::new(rel.clone(), lineno + 1));
            }
        }
    }
    facts
}
