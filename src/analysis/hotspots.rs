use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use gix::bstr::ByteSlice;
use gix::object::tree::diff::ChangeDetached;
use gix::status::{Item, UntrackedFiles, index_worktree, tree_index};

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

fn open_worktree_repo(root: &Path) -> Option<(gix::Repository, String)> {
    let repo = gix::discover(root).ok()?;
    let workdir = repo.workdir()?;
    let git_root = workdir.canonicalize().unwrap_or_else(|_| workdir.to_path_buf());
    let resolved_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut prefix = String::new();
    if resolved_root != git_root
        && let Ok(rel) = resolved_root.strip_prefix(&git_root)
    {
        let posix = rel.to_string_lossy().replace('\\', "/");
        if !posix.is_empty() && posix != "." {
            prefix = format!("{posix}/");
        }
    }
    Some((repo, prefix))
}

fn normalize_rel(raw: &str, prefix: &str) -> Option<String> {
    let path = raw.replace('\\', "/");
    let stripped = if prefix.is_empty() {
        path.as_str()
    } else {
        path.strip_prefix(prefix)?
    };
    let stripped = stripped.strip_prefix("./").unwrap_or(stripped);
    if stripped.is_empty() {
        None
    } else {
        Some(stripped.to_owned())
    }
}

fn location_str(loc: &gix::bstr::BStr) -> String {
    loc.to_str_lossy().replace('\\', "/")
}

fn push_tree_change(change: ChangeDetached, prefix: &str, out: &mut Vec<ChangedFile>) {
    match change {
        ChangeDetached::Addition { location, .. } => {
            if let Some(file) = normalize_rel(&location_str(location.as_bstr()), prefix) {
                out.push(ChangedFile { file, status: "A".to_string(), old_file: None });
            }
        }
        ChangeDetached::Deletion { location, .. } => {
            if let Some(file) = normalize_rel(&location_str(location.as_bstr()), prefix) {
                out.push(ChangedFile { file, status: "D".to_string(), old_file: None });
            }
        }
        ChangeDetached::Modification { location, .. } => {
            if let Some(file) = normalize_rel(&location_str(location.as_bstr()), prefix) {
                out.push(ChangedFile { file, status: "M".to_string(), old_file: None });
            }
        }
        ChangeDetached::Rewrite { source_location, location, copy, .. } => {
            if let Some(file) = normalize_rel(&location_str(location.as_bstr()), prefix) {
                let old_file = normalize_rel(&location_str(source_location.as_bstr()), prefix);
                let status = if copy { "C" } else { "R" }.to_string();
                out.push(ChangedFile { file, status, old_file });
            }
        }
    }
}

fn push_tree_index_change(
    change: gix::diff::index::Change,
    prefix: &str,
    out: &mut Vec<ChangedFile>,
) {
    use gix::diff::index::Change;
    match change {
        Change::Addition { location, .. } => {
            if let Some(file) = normalize_rel(&location_str(location.as_bstr()), prefix) {
                out.push(ChangedFile { file, status: "A".to_string(), old_file: None });
            }
        }
        Change::Deletion { location, .. } => {
            if let Some(file) = normalize_rel(&location_str(location.as_bstr()), prefix) {
                out.push(ChangedFile { file, status: "D".to_string(), old_file: None });
            }
        }
        Change::Modification { location, .. } => {
            if let Some(file) = normalize_rel(&location_str(location.as_bstr()), prefix) {
                out.push(ChangedFile { file, status: "M".to_string(), old_file: None });
            }
        }
        Change::Rewrite { source_location, location, copy, .. } => {
            if let Some(file) = normalize_rel(&location_str(location.as_bstr()), prefix) {
                let old_file = normalize_rel(&location_str(source_location.as_bstr()), prefix);
                let status = if copy { "C" } else { "R" }.to_string();
                out.push(ChangedFile { file, status, old_file });
            }
        }
    }
}

fn collect_status(
    repo: &gix::Repository,
    prefix: &str,
    include_untracked: bool,
    out: &mut Vec<ChangedFile>,
) -> bool {
    let Ok(platform) = repo.status(gix::progress::Discard) else {
        return false;
    };
    let untracked = if include_untracked {
        UntrackedFiles::Files
    } else {
        UntrackedFiles::None
    };
    let Ok(iter) = platform
        .untracked_files(untracked)
        .tree_index_track_renames(tree_index::TrackRenames::AsConfigured)
        .into_iter(Vec::<gix::bstr::BString>::new())
    else {
        return false;
    };

    for item in iter {
        let Ok(item) = item else {
            return false;
        };
        match item {
            Item::TreeIndex(change) => push_tree_index_change(change, prefix, out),
            Item::IndexWorktree(iw) => match iw {
                index_worktree::Item::Modification { rela_path, status, .. } => {
                    let is_deleted = matches!(
                        status,
                        gix::status::plumbing::index_as_worktree::EntryStatus::Change(
                            gix::status::plumbing::index_as_worktree::Change::Removed
                        )
                    );
                    if let Some(file) = normalize_rel(&location_str(rela_path.as_bstr()), prefix) {
                        out.push(ChangedFile {
                            file,
                            status: if is_deleted { "D" } else { "M" }.to_string(),
                            old_file: None,
                        });
                    }
                }
                index_worktree::Item::DirectoryContents { entry, .. } => {
                    if let Some(file) = normalize_rel(&location_str(entry.rela_path.as_bstr()), prefix) {
                        out.push(ChangedFile { file, status: "A".to_string(), old_file: None });
                    }
                }
                index_worktree::Item::Rewrite { source, dirwalk_entry, copy, .. } => {
                    if let Some(file) = normalize_rel(&location_str(dirwalk_entry.rela_path.as_bstr()), prefix) {
                        let old_file = normalize_rel(&location_str(source.rela_path().as_bstr()), prefix);
                        out.push(ChangedFile {
                            file,
                            status: if copy { "C" } else { "R" }.to_string(),
                            old_file,
                        });
                    }
                }
            },
        }
    }
    true
}

pub fn git_change_counts(root: &Path, since_days: u32) -> HashMap<String, usize> {
    let mut counts = HashMap::new();
    let Some((repo, prefix)) = open_worktree_repo(root) else {
        return counts;
    };
    let Ok(head_id) = repo.head_id() else {
        return counts;
    };
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let cutoff = now_secs.saturating_sub(i64::from(since_days) * 86_400);

    let Ok(walk) = repo.rev_walk([head_id.detach()]).first_parent_only().all() else {
        return counts;
    };

    for info in walk.flatten() {
        let Ok(commit) = info.object() else { continue };
        let Ok(time) = commit.time() else { continue };
        if time.seconds < cutoff {
            continue;
        }
        let Ok(new_tree) = commit.tree() else { continue };
        let old_tree = commit
            .parent_ids()
            .next()
            .and_then(|pid| pid.object().ok())
            .and_then(|obj| obj.peel_to_tree().ok());

        let Ok(changes) = repo.diff_tree_to_tree(old_tree.as_ref(), Some(&new_tree), None) else {
            continue;
        };
        for change in changes {
            let loc = match change {
                ChangeDetached::Addition { location, .. }
                | ChangeDetached::Deletion { location, .. }
                | ChangeDetached::Modification { location, .. }
                | ChangeDetached::Rewrite { location, .. } => location,
            };
            if let Some(rel) = normalize_rel(&location_str(loc.as_bstr()), &prefix) {
                *counts.entry(rel).or_insert(0) += 1;
            }
        }
    }
    counts
}

fn merge_changed_files(raw_entries: Vec<ChangedFile>) -> Vec<ChangedFile> {
    let mut dedup: BTreeMap<String, ChangedFile> = BTreeMap::new();
    for entry in raw_entries {
        if entry.file.is_empty() {
            continue;
        }
        match dedup.get_mut(&entry.file) {
            Some(existing)
                if matches!(existing.status.as_str(), "A" | "C") && entry.status == "D" =>
            {
                dedup.remove(&entry.file);
            }
            Some(existing) if existing.status == "R" && entry.status == "D" => {
                let old = existing.old_file.take();
                dedup.remove(&entry.file);
                if let Some(old_file) = old {
                    dedup.entry(old_file.clone()).or_insert(ChangedFile {
                        file: old_file,
                        status: "D".to_string(),
                        old_file: None,
                    });
                }
            }
            Some(existing)
                if existing.status == "D" && matches!(entry.status.as_str(), "A" | "M" | "R") =>
            {
                existing.status = "M".to_string();
                existing.old_file = None;
            }
            Some(existing) if entry.status == "D" => {
                existing.status = "D".to_string();
                existing.old_file = None;
            }
            Some(_) => {}
            None => {
                dedup.insert(entry.file.clone(), entry);
            }
        }
    }
    dedup.into_values().collect()
}

pub fn git_diff_files(root: &Path, git_ref: &str) -> GitDiffOutcome {
    if !git_ref.is_empty() && git_ref.starts_with('-') {
        return GitDiffOutcome::Err {
            git_ref: git_ref.to_string(),
            error: format!("invalid git ref: {git_ref}"),
            reason: "invalid_git_ref".to_string(),
        };
    }
    let Some((repo, prefix)) = open_worktree_repo(root) else {
        return GitDiffOutcome::Err {
            git_ref: if git_ref.is_empty() { "HEAD".to_string() } else { git_ref.to_string() },
            error: "not a git repository (or git unavailable)".to_string(),
            reason: "git_unavailable".to_string(),
        };
    };

    let mut raw_entries = Vec::new();
    if git_ref.is_empty() {
        if !collect_status(&repo, &prefix, true, &mut raw_entries) {
            return GitDiffOutcome::Err {
                git_ref: "HEAD".to_string(),
                error: "failed to read git status".to_string(),
                reason: "git_status_failed".to_string(),
            };
        }
    } else {
        let Ok(ref_tree) = repo
            .rev_parse_single(git_ref)
            .and_then(|spec| spec.object())
            .and_then(|obj| obj.peel_to_tree())
        else {
            return GitDiffOutcome::Err {
                git_ref: git_ref.to_string(),
                error: format!("invalid git ref: {git_ref}"),
                reason: "invalid_git_ref".to_string(),
            };
        };
        let Ok(head_tree) = repo.head_tree() else {
            return GitDiffOutcome::Err {
                git_ref: git_ref.to_string(),
                error: "repository has no commits yet (unborn HEAD)".to_string(),
                reason: "unborn_head".to_string(),
            };
        };
        match repo.diff_tree_to_tree(Some(&ref_tree), Some(&head_tree), None) {
            Ok(changes) => {
                for change in changes {
                    push_tree_change(change, &prefix, &mut raw_entries);
                }
            }
            Err(_) => {
                return GitDiffOutcome::Err {
                    git_ref: git_ref.to_string(),
                    error: "failed to diff git trees".to_string(),
                    reason: "git_diff_failed".to_string(),
                };
            }
        }
        if !collect_status(&repo, &prefix, false, &mut raw_entries) {
            return GitDiffOutcome::Err {
                git_ref: git_ref.to_string(),
                error: "failed to read git status".to_string(),
                reason: "git_status_failed".to_string(),
            };
        }
    }

    GitDiffOutcome::Ok {
        git_ref: if git_ref.is_empty() { "HEAD".to_string() } else { git_ref.to_string() },
        files: merge_changed_files(raw_entries),
    }
}

pub(crate) fn git_previous_text(root: &Path, git_ref: &str, path: &str, max_bytes: u64) -> Option<String> {
    let (repo, prefix) = open_worktree_repo(root)?;
    let tree = repo
        .rev_parse_single(git_ref)
        .ok()?
        .object()
        .ok()?
        .peel_to_tree()
        .ok()?;
    let rel = path.replace('\\', "/");
    let rel = rel.strip_prefix("./").unwrap_or(&rel);
    let full = if prefix.is_empty() {
        rel.to_owned()
    } else {
        format!("{prefix}{rel}")
    };
    let entry = tree.lookup_entry_by_path(full).ok()??;
    let obj = entry.object().ok()?;
    let data = &obj.data;
    if data.contains(&0) || (max_bytes > 0 && data.len() as u64 > max_bytes) {
        return None;
    }
    Some(String::from_utf8_lossy(data).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cf(file: &str, status: &str) -> ChangedFile {
        ChangedFile {
            file: file.to_string(),
            status: status.to_string(),
            old_file: None,
        }
    }

    #[test]
    fn merge_changed_files_reconciles_add_mod_delete() {
        let merged = merge_changed_files(vec![
            cf("temp.py", "A"),
            cf("temp.py", "D"),
            cf("copied.py", "C"),
            cf("copied.py", "D"),
            cf("gone.py", "M"),
            cf("gone.py", "D"),
            cf("new.py", "A"),
            cf("new.py", "M"),
            cf("recreated.py", "D"),
            cf("recreated.py", "A"),
            ChangedFile {
                file: "moved.py".to_string(),
                status: "R".to_string(),
                old_file: Some("orig.py".to_string()),
            },
            cf("moved.py", "D"),
        ]);
        let summary: Vec<(&str, &str)> = merged
            .iter()
            .map(|c| (c.file.as_str(), c.status.as_str()))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("gone.py", "D"),
                ("new.py", "A"),
                ("orig.py", "D"),
                ("recreated.py", "M"),
            ]
        );
    }

    #[test]
    fn merge_changed_files_handles_delete_then_rename_and_clears_old_file() {
        let merged = merge_changed_files(vec![
            cf("target.py", "D"),
            ChangedFile {
                file: "target.py".to_string(),
                status: "R".to_string(),
                old_file: Some("other.py".to_string()),
            },
            ChangedFile {
                file: "stale.py".to_string(),
                status: "R".to_string(),
                old_file: Some("prev.py".to_string()),
            },
            cf("stale.py", "M"),
        ]);
        let target = merged.iter().find(|c| c.file == "target.py").unwrap();
        assert_eq!(target.status, "M");
        assert_eq!(target.old_file, None);
    }

    #[test]
    fn git_change_counts_includes_no_ff_merge_commit_once() {
        use std::process::Command;
        let dir = std::env::temp_dir().join(format!("codemap-hotspots-merge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let run = |args: &[&str]| {
            let status = Command::new("git")
                .args(args)
                .current_dir(&dir)
                .env("GIT_AUTHOR_NAME", "Test")
                .env("GIT_AUTHOR_EMAIL", "test@example.com")
                .env("GIT_COMMITTER_NAME", "Test")
                .env("GIT_COMMITTER_EMAIL", "test@example.com")
                .status()
                .expect("git command");
            assert!(status.success(), "git {args:?} failed");
        };
        run(&["init", "-b", "main"]);
        std::fs::write(dir.join("base.txt"), "base\n").unwrap();
        run(&["add", "base.txt"]);
        run(&["commit", "-m", "init"]);
        run(&["checkout", "-b", "feat"]);
        std::fs::write(dir.join("merged.txt"), "v1\n").unwrap();
        run(&["add", "merged.txt"]);
        run(&["commit", "-m", "feat 1"]);
        std::fs::write(dir.join("merged.txt"), "v2\n").unwrap();
        run(&["add", "merged.txt"]);
        run(&["commit", "-m", "feat 2"]);
        run(&["checkout", "main"]);
        run(&["merge", "--no-ff", "feat", "-m", "merge feat"]);

        let counts = git_change_counts(&dir, 30);
        assert_eq!(counts.get("merged.txt").copied(), Some(1), "{counts:?}");
        assert_eq!(counts.get("base.txt").copied(), Some(1), "{counts:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
