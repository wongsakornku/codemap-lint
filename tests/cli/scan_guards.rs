use std::fs;
use std::process::Command;
use std::time::Instant;

use crate::common::{bin, tempfile_dir};

fn run(args: &[&str]) -> std::process::Output {
    Command::new(bin()).args(args).output().unwrap()
}

#[test]
fn explicit_home_root_is_refused_before_scanning() {
    let home = std::env::var("HOME").expect("HOME");
    for flags in [
        vec!["--root", home.as_str(), "--doctor"],
        vec!["--root", home.as_str(), "--outline", "--all"],
        vec!["--root", home.as_str(), "--find", "config"],
        vec!["--root", home.as_str(), "--check"],
        vec![
            "--root",
            home.as_str(),
            "--outline",
            "Projects/codemap-lint/src/main.rs",
        ],
    ] {
        let started = Instant::now();
        let out = run(&flags);
        let elapsed = started.elapsed();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{flags:?} stderr={stderr}");
        assert!(
            stderr.contains("refusing to scan home directory"),
            "{flags:?} stderr={stderr}"
        );
        assert!(
            elapsed.as_millis() < 1500,
            "{flags:?} took {elapsed:?}; scan guard should refuse immediately"
        );
    }
}

#[test]
fn nested_git_parent_refuses_doctor_outline_and_find() {
    let tmp = tempfile_dir("nested-git-parent");
    for name in ["repo_a", "repo_b"] {
        fs::create_dir_all(tmp.join(name).join(".git")).unwrap();
        fs::write(tmp.join(name).join("app.py"), "print(1)\n").unwrap();
    }
    let root = tmp.to_str().unwrap();
    for flags in [
        vec!["--root", root, "--doctor"],
        vec!["--root", root, "--outline", "--all"],
        vec!["--root", root, "--find", "app"],
        vec!["--root", root, "--sql"],
    ] {
        let out = run(&flags);
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert_eq!(
            out.status.code(),
            Some(2),
            "{flags:?} stdout={stdout} stderr={stderr}"
        );
        assert!(
            stderr.contains("multi-repo root") || stdout.contains("multi-repo root"),
            "{flags:?} stdout={stdout} stderr={stderr}"
        );
    }

    let check = run(&["--root", root, "--check"]);
    assert_eq!(check.status.code(), Some(2));
    let check_out = String::from_utf8_lossy(&check.stdout);
    assert!(check_out.contains("SKIPPED"), "{check_out}");
}

#[test]
fn unmarked_root_stops_after_discover_file_ceiling() {
    let tmp = tempfile_dir("discover-ceiling");
    for i in 0..6 {
        fs::write(tmp.join(format!("f{i}.py")), "x = 1\n").unwrap();
    }
    let out = Command::new(bin())
        .env("CODEMAP_MAX_DISCOVER_FILES", "3")
        .args(["--root", tmp.to_str().unwrap(), "--doctor"])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        out.status.code(),
        Some(2),
        "stdout={stdout} stderr={stderr}"
    );
    assert!(
        stdout.contains("after 3 files") || stderr.contains("after 3 files"),
        "stdout={stdout} stderr={stderr}"
    );

    let outline = Command::new(bin())
        .env("CODEMAP_MAX_DISCOVER_FILES", "3")
        .args(["--root", tmp.to_str().unwrap(), "--outline", "."])
        .output()
        .unwrap();
    let outline_out = String::from_utf8_lossy(&outline.stdout);
    assert_eq!(outline.status.code(), Some(2), "stdout={outline_out}");
    assert!(outline_out.contains("after 3 files"), "{outline_out}");

    let outline_json = Command::new(bin())
        .env("CODEMAP_MAX_DISCOVER_FILES", "3")
        .args(["--root", tmp.to_str().unwrap(), "--outline", ".", "--json"])
        .output()
        .unwrap();
    assert_eq!(outline_json.status.code(), Some(2));
    let parsed: serde_json::Value = serde_json::from_slice(&outline_json.stdout).unwrap();
    assert_eq!(parsed["skipped"], "scan_blocked", "{parsed}");
    assert!(
        parsed["error"]
            .as_str()
            .is_some_and(|s| s.contains("after 3 files")),
        "{parsed}"
    );

    let zero_limit = Command::new(bin())
        .env("CODEMAP_MAX_DISCOVER_FILES", "0")
        .args(["--root", tmp.to_str().unwrap(), "--doctor"])
        .output()
        .unwrap();
    assert_eq!(
        zero_limit.status.code(),
        Some(0),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&zero_limit.stdout),
        String::from_utf8_lossy(&zero_limit.stderr)
    );
}

#[test]
fn unmarked_root_counts_empty_dirs_and_minified_files_against_ceiling() {
    let dirs_tmp = tempfile_dir("discover-dir-ceiling");
    for i in 0..5 {
        fs::create_dir(dirs_tmp.join(format!("d{i}"))).unwrap();
    }
    let dirs_out = Command::new(bin())
        .env("CODEMAP_MAX_DISCOVER_FILES", "3")
        .args(["--root", dirs_tmp.to_str().unwrap(), "--doctor"])
        .output()
        .unwrap();
    let dirs_stdout = String::from_utf8_lossy(&dirs_out.stdout);
    assert_eq!(dirs_out.status.code(), Some(2), "{dirs_stdout}");
    assert!(
        dirs_stdout.contains("after 3 directories"),
        "{dirs_stdout}"
    );

    let min_tmp = tempfile_dir("discover-minified-ceiling");
    let minified = "a".repeat(20_000);
    for i in 0..5 {
        fs::write(min_tmp.join(format!("bundle{i}.js")), &minified).unwrap();
    }
    let min_out = Command::new(bin())
        .env("CODEMAP_MAX_DISCOVER_FILES", "3")
        .args(["--root", min_tmp.to_str().unwrap(), "--doctor"])
        .output()
        .unwrap();
    let min_stdout = String::from_utf8_lossy(&min_out.stdout);
    assert_eq!(min_out.status.code(), Some(2), "{min_stdout}");
    assert!(min_stdout.contains("after 3 files"), "{min_stdout}");
}

#[test]
fn trace_depth_above_cap_is_rejected() {
    let tmp = tempfile_dir("depth-cap");
    fs::write(tmp.join(".codemap.toml"), "[output]\nlimit = 5\n").unwrap();
    fs::write(tmp.join("app.py"), "def ping():\n    return 1\n").unwrap();
    let out = run(&[
        "--root",
        tmp.to_str().unwrap(),
        "--trace",
        "ping",
        "--depth",
        "17",
    ]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("--depth must be at most 16"), "{stderr}");
}

#[test]
fn mcp_refuses_home_root_at_startup() {
    let home = std::env::var("HOME").expect("HOME");
    let started = Instant::now();
    let out = Command::new(bin())
        .args(["mcp", "--root", &home])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("refusing to scan home directory"),
        "{stderr}"
    );
    assert!(started.elapsed().as_millis() < 1500);
}
