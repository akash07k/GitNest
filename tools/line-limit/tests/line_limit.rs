use std::{fs, path::PathBuf};

use gitnest_line_limit::{Exception, check_tree};

#[test]
fn counts_nonblank_lines_in_source_files() {
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("under.rs"),
        format!("{}// comment\n\t \n", "let x = 1;\n".repeat(599)),
    )
    .unwrap();
    fs::write(
        root.path().join("over.ps1"),
        format!("{}// comment\n", "Write-Output 'x'\n".repeat(600)),
    )
    .unwrap();

    let violations = check_tree(root.path(), &[]).unwrap();
    assert_eq!(violations.len(), 1);
    assert_eq!(violations[0].path, PathBuf::from("over.ps1"));
    assert_eq!(violations[0].lines, 601);
    assert_eq!(violations[0].max_lines, 600);
}

#[test]
fn comments_count_but_blank_lines_do_not() {
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("source.rs"),
        format!("\u{feff}{}// final\r\n \t\r\n", "let x = 1;\r".repeat(600)),
    )
    .unwrap();
    let violations = check_tree(root.path(), &[]).unwrap();
    assert_eq!(violations.len(), 1);
    assert_eq!(violations[0].lines, 601);
}

#[test]
fn exact_finite_exception_is_enforced() {
    let root = tempfile::tempdir().unwrap();
    let exception = [Exception {
        path: PathBuf::from("large.rs"),
        max_lines: 620,
        reason: "Approved exception".into(),
    }];
    fs::write(root.path().join("large.rs"), "let x = 1;\n".repeat(620)).unwrap();
    assert!(check_tree(root.path(), &exception).unwrap().is_empty());
    fs::write(root.path().join("large.rs"), "let x = 1;\n".repeat(621)).unwrap();
    assert_eq!(check_tree(root.path(), &exception).unwrap().len(), 1);
}

#[test]
fn rejects_invalid_or_unmatched_exceptions() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("file.rs"), "let x = 1;\n").unwrap();
    for (path, reason) in [
        ("*.rs", "Wildcard"),
        ("file.rs", "  "),
        ("missing.rs", "Missing file"),
    ] {
        let exception = [Exception {
            path: PathBuf::from(path),
            max_lines: 601,
            reason: reason.into(),
        }];
        assert!(check_tree(root.path(), &exception).is_err());
    }
}

#[test]
fn ignores_generated_and_non_source_files() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("target")).unwrap();
    fs::write(
        root.path().join("target").join("generated.rs"),
        "let x = 1;\n".repeat(601),
    )
    .unwrap();
    fs::write(root.path().join("README.md"), "documentation\n".repeat(601)).unwrap();
    fs::write(root.path().join("sound.wav"), [0xff]).unwrap();
    assert!(check_tree(root.path(), &[]).unwrap().is_empty());
}

#[test]
fn reports_non_utf8_source_errors() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("invalid.rs"), [0xff]).unwrap();
    let error = check_tree(root.path(), &[]).unwrap_err();
    assert!(error.contains("invalid.rs"));
    assert!(error.contains("UTF-8"));
}
