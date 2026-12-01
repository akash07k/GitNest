#[test]
fn push_target_is_unique_and_pinned_against_remote_reconfiguration() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let good = root.path().join("good.git");
    let other = root.path().join("other.git");
    let work = root.path().join("work");
    std::fs::create_dir(&work)?;
    for remote in [&good, &other] {
        command(
            root.path(),
            &["init", "--bare", remote.to_str().context("remote path")?],
        )?;
    }
    command(&work, &["init", "-b", "local"])?;
    command(&work, &["config", "user.name", "GitNest Test"])?;
    command(&work, &["config", "user.email", "test@example.invalid"])?;
    command(&work, &["config", "commit.gpgSign", "false"])?;
    std::fs::write(work.join("file"), "first")?;
    command(&work, &["add", "file"])?;
    command(&work, &["commit", "-m", "first"])?;
    command(
        &work,
        &[
            "remote",
            "add",
            "upstream",
            good.to_str().context("remote path")?,
        ],
    )?;
    command(
        &work,
        &[
            "remote",
            "add",
            "publish",
            good.to_str().context("remote path")?,
        ],
    )?;
    command(&work, &["push", "publish", "HEAD:refs/heads/local"])?;
    command(&work, &["config", "branch.local.pushRemote", "publish"])?;
    command(&work, &["config", "push.default", "current"])?;
    let git = Git::local_fixture()?;
    let token = Cancellation::new();
    let target = git.push_target(&work, "local", "upstream", "refs/heads/main", &token)?;
    assert_eq!(target.remote, "publish");
    assert_eq!(target.reference, "refs/heads/local");
    assert_eq!(target.url, good.to_str().context("remote path")?);

    command(
        &work,
        &[
            "config",
            "--add",
            "remote.publish.pushurl",
            other.to_str().context("remote path")?,
        ],
    )?;
    command(
        &work,
        &[
            "config",
            "--add",
            "remote.publish.pushurl",
            good.to_str().context("remote path")?,
        ],
    )?;
    assert!(
        git.push_target(&work, "local", "upstream", "refs/heads/main", &token)
            .is_err(),
        "multiple push destinations must be rejected"
    );
    command(&work, &["config", "remote.publish.mirror", "true"])?;
    command(
        &work,
        &[
            "config",
            &format!("url.{}.insteadOf", other.display()),
            "gitnest-pin-",
        ],
    )?;
    let pin = git.pinned_remote_args(&work, &target, &token)?;
    std::fs::write(work.join("file"), "second")?;
    command(&work, &["commit", "-am", "second"])?;
    let mut args = pin;
    args.extend(
        [
            "push",
            "--porcelain",
            "--no-follow-tags",
            "--recurse-submodules=no",
            "--",
            "publish",
            "HEAD:refs/heads/local",
        ]
        .into_iter()
        .map(str::to_owned),
    );
    let output = git.run(
        Some(&work),
        &args.into_iter().map(OsString::from).collect::<Vec<_>>(),
        &token,
    )?;
    assert!(output.status.success(), "{}", output.stderr);
    assert_eq!(
        command(&good, &["rev-parse", "refs/heads/local"])?,
        command(&work, &["rev-parse", "HEAD"])?
    );
    let absent = ProcessCommand::new("git")
        .args([
            "-C",
            other.to_str().context("remote path")?,
            "-c",
            "safe.bareRepository=all",
            "show-ref",
            "--verify",
            "--quiet",
            "refs/heads/local",
        ])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "NUL")
        .status()?;
    assert_eq!(
        absent.code(),
        Some(1),
        "reconfigured remote must not receive the push"
    );
    Ok(())
}

#[test]
fn remote_branches_and_explicit_branch_clone_are_verified() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let remote = root.path().join("remote.git");
    let source = root.path().join("source");
    let target = root.path().join("clone");
    std::fs::create_dir(&source)?;
    command(
        root.path(),
        &["init", "--bare", remote.to_str().context("remote path")?],
    )?;
    command(&source, &["init", "-b", "main"])?;
    command(&source, &["config", "user.name", "GitNest Test"])?;
    command(&source, &["config", "user.email", "test@example.invalid"])?;
    command(&source, &["config", "commit.gpgSign", "false"])?;
    std::fs::write(source.join("file"), "first")?;
    command(&source, &["add", "file"])?;
    command(&source, &["commit", "-m", "first"])?;
    command(&source, &["branch", "feature/例"])?;
    command(&source, &["tag", "feature-tag"])?;
    command(
        &source,
        &[
            "remote",
            "add",
            "origin",
            remote.to_str().context("remote path")?,
        ],
    )?;
    command(&source, &["push", "origin", "--all"])?;
    command(&remote, &["symbolic-ref", "HEAD", "refs/heads/main"])?;
    let git = Git::local_fixture()?;
    let token = Cancellation::new();
    let found = git.remote_branches(remote.to_str().context("remote path")?, &token)?;
    assert_eq!(found.default.as_deref(), Some("main"));
    assert_eq!(found.branches, ["feature/例", "main"]);
    git.clone_repository_branch(
        remote.to_str().context("remote path")?,
        &target,
        Some("feature/例"),
        &token,
    )?;
    assert_eq!(
        command(&target, &["branch", "--show-current"])?,
        "feature/例"
    );
    assert_eq!(git.local_branches(&target, &token)?, ["feature/例"]);
    let missing = root.path().join("missing-clone");
    assert!(
        git.clone_repository_branch(
            remote.to_str().context("remote path")?,
            &missing,
            Some("not-present"),
            &token
        )
        .is_err(),
        "a missing branch must not be registered"
    );
    Ok(())
}
