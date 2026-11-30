use std::{fs, path::Path, process::Command};

use gitnest_line_limit::{Exception, check_staged, check_tree};

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", root.join("no-global-config"))
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn staged_additions_are_checked_independently_of_the_working_tree() {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q"]);
    let file = dir.path().join("new.rs");
    fs::write(&file, "line\n".repeat(601)).unwrap();
    git(dir.path(), &["add", "new.rs"]);
    fs::write(&file, "small\n").unwrap();
    assert_eq!(check_staged(dir.path(), &[]).unwrap()[0].lines, 601);
    assert!(check_tree(dir.path(), &[]).unwrap().is_empty());

    git(dir.path(), &["add", "new.rs"]);
    fs::write(&file, "line\n".repeat(601)).unwrap();
    assert!(check_staged(dir.path(), &[]).unwrap().is_empty());
    assert_eq!(check_tree(dir.path(), &[]).unwrap()[0].lines, 601);
}

#[test]
fn staged_content_and_exception_errors_are_reported() {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q"]);
    let file = dir.path().join("bad.rs");
    fs::write(&file, [0xff]).unwrap();
    git(dir.path(), &["add", "bad.rs"]);
    fs::write(&file, "valid\n").unwrap();
    assert!(check_staged(dir.path(), &[]).unwrap_err().contains("UTF-8"));
    fs::write(&file, b"bad\0text").unwrap();
    git(dir.path(), &["add", "bad.rs"]);
    assert!(check_staged(dir.path(), &[]).unwrap_err().contains("NUL"));
    let exception = [Exception {
        path: "missing.rs".into(),
        max_lines: 601,
        reason: "approved".into(),
    }];
    fs::write(&file, "valid\n").unwrap();
    git(dir.path(), &["add", "bad.rs"]);
    assert!(
        check_staged(dir.path(), &exception)
            .unwrap_err()
            .contains("missing.rs")
    );
}

#[test]
fn staged_symbolic_links_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q"]);
    fs::write(dir.path().join("link"), "target").unwrap();
    git(dir.path(), &["add", "link"]);
    git(dir.path(), &["update-index", "--chmod=+x", "link"]);
    let output = Command::new("git")
        .current_dir(dir.path())
        .args(["hash-object", "-w", "link"])
        .output()
        .unwrap();
    assert!(output.status.success(), "hash-object failed");
    let object = String::from_utf8(output.stdout).unwrap();
    git(
        dir.path(),
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            "120000",
            object.trim(),
            "link",
        ],
    );
    assert!(
        check_staged(dir.path(), &[])
            .unwrap_err()
            .contains("symbolic link")
    );
}

#[test]
fn default_cli_checks_both_snapshots() {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q"]);
    let file = dir.path().join("source.rs");
    fs::write(&file, "short\n").unwrap();
    git(dir.path(), &["add", "source.rs"]);
    fs::write(&file, "line\n".repeat(601)).unwrap();
    let checker = env!("CARGO_BIN_EXE_gitnest-line-limit");
    let output = Command::new(checker)
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(
        !output.status.success(),
        "default check missed working content"
    );
    let output = Command::new(checker)
        .current_dir(dir.path())
        .arg("--staged")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "staged check inspected working content"
    );
}
