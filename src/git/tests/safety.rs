#[test]
fn real_git_safety_and_linked_worktree() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let path = root.path().join("work");
    std::fs::create_dir(&path)?;
    command(&path, &["init", "-b", "main"])?;
    command(&path, &["config", "user.name", "GitNest Test"])?;
    command(&path, &["config", "user.email", "test@example.invalid"])?;
    command(&path, &["config", "commit.gpgSign", "false"])?;
    command(
        &path,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/test/test.git",
        ],
    )?;
    let git = Git::discover()?;
    let cancellation = Cancellation::default();
    assert_eq!(
        git.synchronize(&path, &cancellation).status,
        Status::Skipped,
        "empty/unborn worktrees must not attempt a network update"
    );
    std::fs::write(path.join("file"), "initial")?;
    command(&path, &["add", "file"])?;
    command(&path, &["commit", "-m", "initial"])?;
    assert_eq!(
        git.worktree(&path, &cancellation)?,
        std::fs::canonicalize(&path)?
    );
    let initial = command(&path, &["rev-parse", "HEAD"])?;
    std::fs::write(path.join("untracked"), "do not touch")?;
    assert_eq!(
        git.synchronize(&path, &cancellation).status,
        Status::Skipped
    );
    assert_eq!(command(&path, &["rev-parse", "HEAD"])?, initial);
    std::fs::remove_file(path.join("untracked"))?;
    command(&path, &["checkout", "--detach"])?;
    assert_eq!(
        git.synchronize(&path, &cancellation).status,
        Status::Skipped
    );
    command(&path, &["checkout", "main"])?;
    let merge_head = command(&path, &["rev-parse", "--git-path", "MERGE_HEAD"])?;
    std::fs::write(path.join(merge_head), &initial)?;
    assert_eq!(
        git.synchronize(&path, &cancellation).status,
        Status::Skipped
    );
    std::fs::remove_file(path.join(".git").join("MERGE_HEAD"))?;
    let linked = root.path().join("linked");
    command(
        &path,
        &[
            "worktree",
            "add",
            "-b",
            "linked",
            linked.to_str().context("test path Unicode")?,
        ],
    )?;
    assert!(linked.join(".git").is_file());
    assert_eq!(
        git.worktree(&linked, &cancellation)?,
        std::fs::canonicalize(&linked)?
    );
    assert!(cancellation.cancel());
    assert_eq!(
        git.synchronize(&path, &cancellation).status,
        Status::Cancelled
    );
    Ok(())
}

#[test]
fn local_remote_fast_forward_ahead_divergence_and_skips_preserve_data() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let remote = root.path().join("remote.git");
    let source = root.path().join("源 source");
    let target = root.path().join("副本 target");
    std::fs::create_dir(&source)?;
    command(
        root.path(),
        &["init", "--bare", remote.to_str().context("remote Unicode")?],
    )?;
    command(&source, &["init", "-b", "main"])?;
    command(&source, &["config", "user.name", "GitNest Test"])?;
    command(&source, &["config", "user.email", "test@example.invalid"])?;
    command(&source, &["config", "commit.gpgSign", "false"])?;
    std::fs::write(source.join("file"), "initial")?;
    command(&source, &["add", "file"])?;
    command(&source, &["commit", "-m", "initial"])?;
    command(
        &source,
        &[
            "remote",
            "add",
            "origin",
            remote.to_str().context("remote Unicode")?,
        ],
    )?;
    command(&source, &["push", "-u", "origin", "main"])?;
    command(&remote, &["symbolic-ref", "HEAD", "refs/heads/main"])?;
    let git = Git::local_fixture()?;
    let cancellation = Cancellation::default();
    git.clone_repository(
        remote.to_str().context("remote Unicode")?,
        &target,
        &cancellation,
    )?;
    command(&target, &["remote", "rename", "origin", "tracking"])?;
    command(&target, &["branch", "-m", "main", "local-work"])?;
    command(&target, &["config", "user.name", "GitNest Test"])?;
    command(&target, &["config", "user.email", "test@example.invalid"])?;
    command(&target, &["config", "commit.gpgSign", "false"])?;
    command(&target, &["config", "pull.rebase", "true"])?;
    command(&target, &["config", "merge.autoStash", "true"])?;
    assert_eq!(
        git.synchronize(&target, &cancellation).status,
        Status::UpToDate
    );
    std::fs::write(source.join("file"), "remote update")?;
    command(&source, &["commit", "-am", "remote update"])?;
    command(&source, &["push"])?;
    let before = command(&target, &["rev-parse", "HEAD"])?;
    let index_before = std::fs::read(target.join(".git").join("index"))?;
    std::fs::write(target.join("file"), "local dirty")?;
    assert_eq!(
        git.synchronize(&target, &cancellation).status,
        Status::Skipped
    );
    assert_eq!(std::fs::read_to_string(target.join("file"))?, "local dirty");
    assert_eq!(command(&target, &["rev-parse", "HEAD"])?, before);
    assert_eq!(
        std::fs::read(target.join(".git").join("index"))?,
        index_before
    );
    std::fs::write(target.join("file"), "initial")?;
    let outcome = git.synchronize(&target, &cancellation);
    assert_eq!(outcome.status, Status::Updated, "{}", outcome.message);
    assert_eq!(outcome.branch.as_deref(), Some("local-work"));
    assert_eq!(
        outcome.upstream.as_deref(),
        Some("refs/remotes/tracking/main")
    );
    assert!(outcome.last_success.is_some());
    assert_eq!(
        std::fs::read_to_string(target.join("file"))?,
        "remote update"
    );
    assert_eq!(
        command(&target, &["rev-parse", "HEAD"])?,
        command(&source, &["rev-parse", "HEAD"])?
    );
    std::fs::write(target.join("local"), "local commit")?;
    command(&target, &["add", "local"])?;
    command(&target, &["commit", "-m", "local commit"])?;
    let local_commit = command(&target, &["rev-parse", "HEAD"])?;
    assert_eq!(
        git.synchronize(&target, &cancellation).status,
        Status::UpToDate
    );
    std::fs::write(source.join("file"), "remote divergence")?;
    command(&source, &["commit", "-am", "remote divergence"])?;
    command(&source, &["push"])?;
    let index_before = std::fs::read(target.join(".git").join("index"))?;
    let outcome = git.synchronize(&target, &cancellation);
    assert_eq!(outcome.status, Status::Skipped, "{}", outcome.message);
    assert!(outcome.message.contains("diverged"));
    assert_eq!(command(&target, &["rev-parse", "HEAD"])?, local_commit);
    assert_eq!(
        std::fs::read(target.join(".git").join("index"))?,
        index_before
    );
    assert_eq!(
        std::fs::read_to_string(target.join("local"))?,
        "local commit"
    );
    command(&target, &["branch", "--unset-upstream"])?;
    assert_eq!(
        git.synchronize(&target, &cancellation).status,
        Status::Skipped
    );
    std::fs::write(target.join(".git").join("index.lock"), "external lock")?;
    assert_eq!(
        git.synchronize(&target, &cancellation).status,
        Status::Skipped
    );
    assert_eq!(
        std::fs::read_to_string(target.join(".git").join("index.lock"))?,
        "external lock"
    );
    assert!(
        git.clone_repository(
            remote.to_str().context("remote Unicode")?,
            &target,
            &cancellation
        )
        .is_err()
    );
    let failed = root.path().join("failed");
    assert!(
        git.clone_repository(
            root.path()
                .join("absent.git")
                .to_str()
                .context("remote Unicode")?,
            &failed,
            &cancellation
        )
        .is_err()
    );
    assert_eq!(
        std::fs::read_to_string(target.join("local"))?,
        "local commit"
    );
    Ok(())
}
