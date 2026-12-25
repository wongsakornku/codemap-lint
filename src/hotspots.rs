use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::process::Command;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedFile {
    pub file: String,
    pub status: String,
    pub old_file: Option<String>,
}

pub enum GitDiffOutcome {
    Ok {
        git_ref: String,
        files: Vec<ChangedFile>,
    },
    Err {
        git_ref: String,
        error: String,
        reason: String,
    },
}

pub fn git_change_counts(root: &Path, since_days: u32) -> std::collections::HashMap<String, usize> {
    let output = run_git(root, &["log", "--relative", &format!("--since={since_days}.days.ago"), "--name-only", "--pretty=format:"]);
    let Some(proc) = output else { return std::collections::HashMap::new() };
    if !proc.status.success() {
        return std::collections::HashMap::new();
    }
    let mut counts = std::collections::HashMap::new();
    for raw in String::from_utf8_lossy(&proc.stdout).lines() {
        let rel = raw.trim().replace('\\', "/");
        if !rel.is_empty() {
            *counts.entry(rel).or_insert(0) += 1;
        }
    }
    counts
}

fn run_git(root: &Path, args: &[&str]) -> Option<std::process::Output> {
    Command::new("git")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .arg("-C")
        .arg(root)
        .args(["-c", "core.fsmonitor=false"])
        .args(args)
        .output()
        .ok()
}

fn parse_name_status(output: &str) -> Vec<ChangedFile> {
    let mut fields = output.split('\0');
    let mut entries = Vec::new();
    while let Some(status) = fields.next().and_then(|code| code.chars().next()) {
        let Some(path) = fields.next().filter(|path| !path.is_empty()) else { break };
        let (file, old_file) = if matches!(status, 'R' | 'C') {
            let Some(file) = fields.next().filter(|file| !file.is_empty()) else { break };
            (file, Some(path.to_owned()))
        } else {
            (path, None)
        };
        entries.push(ChangedFile { file: file.to_owned(), status: status.to_string(), old_file });
    }
    entries
}

fn parse_porcelain(output: &str, prefix: &str) -> Vec<ChangedFile> {
    let mut fields = output.split('\0');
    let mut entries = Vec::new();
    while let Some(line) = fields.next().filter(|line| line.len() >= 4) {
        let xy = &line[..2];
        let old = if xy.contains(['R', 'C']) { fields.next() } else { None };
        let Some(path) = line[3..].strip_prefix(prefix) else { continue };
        let status = if xy == "??" || xy.contains('A') { "A" }
            else if xy.contains('R') { "R" }
            else if xy.contains('C') { "C" }
            else if xy.contains('D') { "D" }
            else { "M" };
        entries.push(ChangedFile {
            file: path.to_owned(),
            status: status.to_owned(),
            old_file: old.and_then(|path| path.strip_prefix(prefix)).map(str::to_owned),
        });
    }
    entries
}

pub fn git_diff_files(root: &Path, git_ref: &str) -> GitDiffOutcome {
    if !git_ref.is_empty() && git_ref.starts_with('-') {
        return GitDiffOutcome::Err {
            git_ref: git_ref.to_string(),
            error: format!("invalid git ref: {git_ref}"),
            reason: "invalid_git_ref".to_string(),
        };
    }
    let inside = run_git(root, &["rev-parse", "--is-inside-work-tree"]);
    if !inside.as_ref().is_some_and(|p| p.status.success() && String::from_utf8_lossy(&p.stdout).trim() == "true") {
        return GitDiffOutcome::Err {
            git_ref: if git_ref.is_empty() { "HEAD".to_string() } else { git_ref.to_string() },
            error: "not a git repository (or git unavailable)".to_string(),
            reason: "git_unavailable".to_string(),
        };
    }
    let mut prefix = String::new();
    if let Some(top) = run_git(root, &["rev-parse", "--show-toplevel"]) {
        if top.status.success() {
            let top_str = String::from_utf8_lossy(&top.stdout);
            let top = Path::new(top_str.strip_suffix('\n').unwrap_or(&top_str));
            let git_root = top.canonicalize().unwrap_or_else(|_| top.to_path_buf());
            let resolved_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
            if resolved_root != git_root {
                if let Ok(rel) = resolved_root.strip_prefix(&git_root) {
                    let posix = rel.to_string_lossy().replace('\\', "/");
                    if !posix.is_empty() && posix != "." {
                        prefix = format!("{posix}/");
                    }
                }
            }
        }
    }

    let mut raw_entries = Vec::new();
    if git_ref.is_empty() {
        let head_ok = run_git(root, &["rev-parse", "--verify", "HEAD"]).is_some_and(|p| p.status.success());
        if head_ok {
            let Some(diff_proc) = run_git(root, &["diff", "--name-status", "-z", "--relative", "HEAD", "--"]) else {
                return GitDiffOutcome::Err {
                    git_ref: "HEAD".to_string(),
                    error: "invalid git ref: HEAD".to_string(),
                    reason: "invalid_git_ref".to_string(),
                };
            };
            if !diff_proc.status.success() {
                return GitDiffOutcome::Err {
                    git_ref: "HEAD".to_string(),
                    error: "invalid git ref: HEAD".to_string(),
                    reason: "invalid_git_ref".to_string(),
                };
            }
            raw_entries.extend(parse_name_status(&String::from_utf8_lossy(&diff_proc.stdout)));
            if let Some(untracked) = run_git(root, &["ls-files", "-z", "--others", "--exclude-standard"]) {
                if untracked.status.success() {
                    let mut seen: HashSet<String> = raw_entries.iter().map(|e| e.file.clone()).collect();
                    for raw in String::from_utf8_lossy(&untracked.stdout).split('\0') {
                        let path = raw.to_owned();
                        if !path.is_empty() && seen.insert(path.clone()) {
                            raw_entries.push(ChangedFile {
                                file: path,
                                status: "A".to_string(),
                                old_file: None,
                            });
                        }
                    }
                }
            }
        } else if let Some(status_proc) = run_git(root, &["status", "--porcelain", "-z", "--untracked-files=all"]) {
            if status_proc.status.success() {
                raw_entries.extend(parse_porcelain(&String::from_utf8_lossy(&status_proc.stdout), &prefix));
            }
        }
    } else {
        let Some(diff_proc) = run_git(root, &["diff", "--name-status", "-z", "--relative", git_ref, "--"]) else {
            return GitDiffOutcome::Err {
                git_ref: git_ref.to_string(),
                error: format!("invalid git ref: {git_ref}"),
                reason: "invalid_git_ref".to_string(),
            };
        };
        if !diff_proc.status.success() {
            return GitDiffOutcome::Err {
                git_ref: git_ref.to_string(),
                error: format!("invalid git ref: {git_ref}"),
                reason: "invalid_git_ref".to_string(),
            };
        }
        raw_entries.extend(parse_name_status(&String::from_utf8_lossy(&diff_proc.stdout)));
    }

    let mut dedup: BTreeMap<String, ChangedFile> = BTreeMap::new();
    for entry in raw_entries {
        if !entry.file.is_empty() {
            dedup.entry(entry.file.clone()).or_insert(entry);
        }
    }
    GitDiffOutcome::Ok {
        git_ref: if git_ref.is_empty() { "HEAD".to_string() } else { git_ref.to_string() },
        files: dedup.into_values().collect(),
    }
}

pub(crate) fn git_previous_text(root: &Path, git_ref: &str, path: &str, max_bytes: u64) -> Option<String> {
    let object = format!("{git_ref}:./{path}");
    let output = run_git(root, &["show", "--no-textconv", &object])?;
    if !output.status.success() || output.stdout.contains(&0)
        || (max_bytes > 0 && output.stdout.len() as u64 > max_bytes)
    {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}
