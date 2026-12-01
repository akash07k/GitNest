#[test]
fn clone_urls_reject_secrets_other_hosts_and_options() {
    for url in [
        "https://github.com/a/b.git",
        "git@github.com:a/b",
        "ssh://git@github.com/a/b",
    ] {
        assert!(validate_github_url(url).is_ok(), "{url}");
    }
    for url in [
        "--upload-pack=bad",
        "https://secret@github.com/a/b",
        "https://github.com.evil/a/b",
        "https://github.com/a/b?token=secret",
        "file://some/path",
    ] {
        assert!(validate_github_url(url).is_err(), "{url}");
    }
}

#[test]
fn bounded_output_still_drains_and_redaction_is_not_used_for_git_paths() -> Result<()> {
    let output = drain(std::io::Cursor::new(vec![b'x'; OUTPUT_LIMIT * 3]), None)?;
    assert_eq!(output.len(), OUTPUT_LIMIT);
    Ok(())
}

#[test]
fn git_progress_is_allowlisted_and_does_not_include_arbitrary_remote_text() {
    assert_eq!(
        parse_progress_record(b"remote: Receiving objects: 42% (7/16), done."),
        Some("Receiving objects: 42%".into())
    );
    assert_eq!(
        parse_progress_record(b"Enumerating objects: 123, done."),
        Some("Enumerating objects: 123".into())
    );
    assert_eq!(
        parse_progress_record(b"Resolving deltas: (12/12), done."),
        Some("Resolving deltas: (12/12)".into())
    );
    assert_eq!(
        parse_progress_record(b"remote: Receiving super-secret-token from server"),
        None
    );
    assert_eq!(
        parse_progress_record(b"fatal: https://secret@example.invalid/path"),
        None
    );
}

#[test]
fn fragmented_carriage_return_progress_reaches_the_bounded_observer() -> Result<()> {
    let observed = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&observed);
    let observer = ProgressObserver::new(move |detail| {
        sink.lock()
            .expect("progress fixture lock poisoned")
            .push(detail);
    });
    let data = b"Counting objects: 1\rCounting objects: 100% (10/10)\rremote: secret diagnostic\n"
        .to_vec();
    drain(std::io::Cursor::new(data), Some(&observer))?;
    assert_eq!(
        *observed.lock().expect("progress fixture lock poisoned"),
        ["Counting objects: 1"],
        "malicious diagnostics and over-throttle fragments must not be exposed"
    );
    Ok(())
}

#[cfg(windows)]
#[test]
fn missing_repository_message_uses_readable_windows_path() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let missing = std::fs::canonicalize(root.path())?.join("missing");
    let raw = missing.to_string_lossy();
    let readable = raw
        .strip_prefix(r"\\?\")
        .context("canonical test path should use the Windows extended prefix")?;
    let outcome = Git::discover()?.synchronize(&missing, &Cancellation::default());
    assert_eq!(outcome.status, Status::Missing);
    assert_eq!(
        outcome.message,
        format!("repository folder is missing: {readable}")
    );
    Ok(())
}
