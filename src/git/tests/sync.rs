#[test]
fn two_way_pushes_committed_head_without_touching_dirty_files_or_tags() -> Result<()> {
    let (_root, upstream, publish, work) = two_way_fixture()?;
    let before_upstream = command(&upstream, &["rev-parse", "refs/heads/main"])?;
    std::fs::write(work.join("file"), "committed")?;
    command(&work, &["commit", "-am", "local commit"])?;
    command(&work, &["tag", "-a", "do-not-push", "-m", "test"])?;
    command(&work, &["config", "push.followTags", "true"])?;
    let head = command(&work, &["rev-parse", "HEAD"])?;
    std::fs::write(work.join("file"), "staged change")?;
    command(&work, &["add", "file"])?;
    std::fs::write(work.join("file"), "unstaged change")?;
    std::fs::write(work.join("untracked"), "preserve")?;
    let index = std::fs::read(work.join(".git").join("index"))?;
    let outcome = Git::local_fixture()?.synchronize_with(
        &work,
        &SyncPolicy {
            pull: true,
            push: true,
            branch: None,
        },
        &Cancellation::new(),
    );
    assert_eq!(outcome.status, Status::Updated, "{}", outcome.message);
    assert_eq!(
        outcome.push_target.as_deref(),
        Some("publish:refs/heads/main")
    );
    assert!(!outcome.incoming_blocked);
    assert_eq!(command(&publish, &["rev-parse", "refs/heads/main"])?, head);
    assert_eq!(
        command(&upstream, &["rev-parse", "refs/heads/main"])?,
        before_upstream
    );
    assert_eq!(std::fs::read(work.join(".git").join("index"))?, index);
    assert_eq!(
        std::fs::read_to_string(work.join("file"))?,
        "unstaged change"
    );
    assert_eq!(std::fs::read_to_string(work.join("untracked"))?, "preserve");
    assert_eq!(command(&publish, &["tag", "--list"])?, "");
    Ok(())
}

#[test]
fn dirty_worktree_pushes_to_distinct_remote_but_reports_blocked_incoming() -> Result<()> {
    let (root, upstream, publish, work) = two_way_fixture()?;
    std::fs::write(work.join("file"), "local commit")?;
    command(&work, &["commit", "-am", "local commit"])?;
    let local = command(&work, &["rev-parse", "HEAD"])?;
    command(&work, &["push", "upstream", "HEAD:refs/heads/main"])?;
    let other = root.path().join("other");
    command(
        root.path(),
        &[
            "clone",
            upstream.to_str().context("remote path")?,
            other.to_str().context("other path")?,
        ],
    )?;
    command(&other, &["config", "user.name", "GitNest Test"])?;
    command(&other, &["config", "user.email", "test@example.invalid"])?;
    command(&other, &["config", "commit.gpgSign", "false"])?;
    std::fs::write(other.join("file"), "incoming")?;
    command(&other, &["commit", "-am", "incoming"])?;
    command(&other, &["push"])?;
    let incoming = command(&other, &["rev-parse", "HEAD"])?;
    std::fs::write(work.join("file"), "dirty local")?;
    let index = std::fs::read(work.join(".git").join("index"))?;
    let outcome = Git::local_fixture()?.synchronize_with(
        &work,
        &SyncPolicy {
            pull: true,
            push: true,
            branch: Some("main".into()),
        },
        &Cancellation::new(),
    );
    assert_eq!(outcome.status, Status::Partial, "{}", outcome.message);
    assert!(outcome.incoming_blocked);
    assert!(outcome.last_success.is_none());
    assert_eq!(command(&work, &["rev-parse", "HEAD"])?, local);
    assert_eq!(command(&publish, &["rev-parse", "refs/heads/main"])?, local);
    assert_eq!(
        command(&upstream, &["rev-parse", "refs/heads/main"])?,
        incoming
    );
    assert_eq!(std::fs::read(work.join(".git").join("index"))?, index);
    assert_eq!(std::fs::read_to_string(work.join("file"))?, "dirty local");
    Ok(())
}

#[test]
fn two_way_skips_missing_destination_and_selected_branches() -> Result<()> {
    let (_root, upstream, publish, work) = two_way_fixture()?;
    let initial = command(&publish, &["rev-parse", "refs/heads/main"])?;
    std::fs::write(work.join("file"), "local")?;
    command(&work, &["commit", "-am", "local"])?;
    let git = Git::local_fixture()?;
    let token = Cancellation::new();
    command(&work, &["branch", "feature"])?;
    let selected = git.synchronize_with(
        &work,
        &SyncPolicy {
            pull: true,
            push: true,
            branch: Some("feature".into()),
        },
        &token,
    );
    assert_eq!(selected.status, Status::Skipped);
    assert!(selected.message.contains("not checked out"));
    assert_eq!(
        command(&publish, &["rev-parse", "refs/heads/main"])?,
        initial
    );
    command(&publish, &["update-ref", "-d", "refs/heads/main"])?;
    let missing = git.synchronize_with(
        &work,
        &SyncPolicy {
            pull: true,
            push: true,
            branch: None,
        },
        &token,
    );
    assert_eq!(missing.status, Status::Skipped, "{}", missing.message);
    assert!(missing.message.contains("branch is missing"));
    assert_eq!(
        command(&upstream, &["rev-parse", "refs/heads/main"])?,
        initial
    );
    Ok(())
}

#[test]
fn two_way_skips_diverged_upstream_and_push_destination() -> Result<()> {
    let (root, upstream, publish, work) = two_way_fixture()?;
    let initial = command(&publish, &["rev-parse", "refs/heads/main"])?;
    let other = root.path().join("other");
    command(
        root.path(),
        &[
            "clone",
            upstream.to_str().context("remote path")?,
            other.to_str().context("other path")?,
        ],
    )?;
    command(&other, &["config", "user.name", "GitNest Test"])?;
    command(&other, &["config", "user.email", "test@example.invalid"])?;
    command(&other, &["config", "commit.gpgSign", "false"])?;
    std::fs::write(other.join("file"), "remote")?;
    command(&other, &["commit", "-am", "remote"])?;
    let other_head = command(&other, &["rev-parse", "HEAD"])?;
    std::fs::write(work.join("file"), "local")?;
    command(&work, &["commit", "-am", "local"])?;
    let local_head = command(&work, &["rev-parse", "HEAD"])?;
    command(
        &other,
        &[
            "push",
            publish.to_str().context("remote path")?,
            "HEAD:refs/heads/main",
        ],
    )?;
    let git = Git::local_fixture()?;
    let policy = SyncPolicy {
        pull: true,
        push: true,
        branch: None,
    };
    let cancellation = Cancellation::new();
    let destination_diverged = git.synchronize_with(&work, &policy, &cancellation);
    assert_eq!(
        destination_diverged.status,
        Status::Skipped,
        "{}",
        destination_diverged.message
    );
    assert!(
        destination_diverged
            .message
            .contains("push-destination histories diverged")
    );
    assert_eq!(
        command(&publish, &["rev-parse", "refs/heads/main"])?,
        other_head
    );
    assert_eq!(
        command(&upstream, &["rev-parse", "refs/heads/main"])?,
        initial
    );
    command(&other, &["push", "origin", "HEAD:refs/heads/main"])?;
    let upstream_diverged = git.synchronize_with(&work, &policy, &cancellation);
    assert_eq!(
        upstream_diverged.status,
        Status::Skipped,
        "{}",
        upstream_diverged.message
    );
    assert!(
        upstream_diverged
            .message
            .contains("upstream histories diverged")
    );
    assert_eq!(command(&work, &["rev-parse", "HEAD"])?, local_head);
    assert_eq!(
        command(&publish, &["rev-parse", "refs/heads/main"])?,
        other_head
    );
    Ok(())
}

#[test]
fn disabled_push_never_updates_push_destination() -> Result<()> {
    let (_root, _upstream, publish, work) = two_way_fixture()?;
    let original_remote = command(&publish, &["rev-parse", "refs/heads/main"])?;
    std::fs::write(work.join("file"), "local")?;
    command(&work, &["commit", "-am", "local"])?;
    let outcome = Git::local_fixture()?.synchronize_with(
        &work,
        &SyncPolicy {
            pull: true,
            push: false,
            branch: None,
        },
        &Cancellation::new(),
    );
    assert_eq!(outcome.status, Status::UpToDate, "{}", outcome.message);
    assert_eq!(
        command(&publish, &["rev-parse", "refs/heads/main"])?,
        original_remote
    );
    Ok(())
}

#[test]
fn preview_reports_the_exact_selective_policy_actions() -> Result<()> {
    let (_root, _upstream, publish, work) = two_way_fixture()?;
    std::fs::write(work.join("file"), "local")?;
    command(&work, &["commit", "-am", "local"])?;
    let original_remote = command(&publish, &["rev-parse", "refs/heads/main"])?;
    let git = Git::local_fixture()?;

    let pull = git.preview(
        &work,
        &SyncPolicy {
            pull: true,
            push: false,
            branch: None,
        },
        &Cancellation::new(),
    )?;
    assert!(!pull.planned_pull);
    assert!(!pull.planned_push);
    assert_eq!(pull.outgoing_commits, 0);

    let push = git.preview(
        &work,
        &SyncPolicy {
            pull: false,
            push: true,
            branch: None,
        },
        &Cancellation::new(),
    )?;
    assert!(!push.planned_pull);
    assert!(push.planned_push);
    assert_eq!(push.outgoing_commits, 1);

    let two_way = git.preview(
        &work,
        &SyncPolicy {
            pull: true,
            push: true,
            branch: None,
        },
        &Cancellation::new(),
    )?;
    assert!(!two_way.planned_pull);
    assert!(two_way.planned_push);
    assert_eq!(two_way.outgoing_commits, 1);
    assert_eq!(
        command(&publish, &["rev-parse", "refs/heads/main"])?,
        original_remote
    );
    Ok(())
}

#[test]
fn push_only_never_fast_forwards_the_worktree() -> Result<()> {
    let (root, upstream, publish, work) = two_way_fixture()?;
    let initial = command(&upstream, &["rev-parse", "refs/heads/main"])?;
    let other = root.path().join("other");
    command(
        root.path(),
        &[
            "clone",
            upstream.to_str().context("remote path")?,
            other.to_str().context("other path")?,
        ],
    )?;
    command(&other, &["config", "user.name", "GitNest Test"])?;
    command(&other, &["config", "user.email", "test@example.invalid"])?;
    command(&other, &["config", "commit.gpgSign", "false"])?;
    std::fs::write(other.join("file"), "incoming")?;
    command(&other, &["commit", "-am", "incoming"])?;
    command(&other, &["push"])?;
    let incoming = command(&other, &["rev-parse", "HEAD"])?;

    std::fs::write(work.join("file"), "local")?;
    command(&work, &["commit", "-am", "local"])?;
    let local = command(&work, &["rev-parse", "HEAD"])?;
    let outcome = Git::local_fixture()?.synchronize_with(
        &work,
        &SyncPolicy {
            pull: false,
            push: true,
            branch: None,
        },
        &Cancellation::new(),
    );
    assert_eq!(outcome.status, Status::Updated, "{}", outcome.message);
    assert_eq!(command(&work, &["rev-parse", "HEAD"])?, local);
    assert_eq!(command(&publish, &["rev-parse", "refs/heads/main"])?, local);
    assert_eq!(command(&upstream, &["rev-parse", "refs/heads/main"])?, incoming);
    assert_ne!(incoming, initial);
    Ok(())
}

#[test]
fn managed_sync_rechecks_push_policy_immediately_before_push() -> Result<()> {
    let (_root, _upstream, publish, work) = two_way_fixture()?;
    let original_remote = command(&publish, &["rev-parse", "refs/heads/main"])?;
    std::fs::write(work.join("file"), "local")?;
    command(&work, &["commit", "-am", "local"])?;
    let expected = SyncPolicy {
        pull: true,
        push: true,
        branch: None,
    };
    let mut config = config::Config::default();
    config.repositories.push(config::Repository {
        id: 7,
        name: "Managed".into(),
        path: work.clone(),
        automatic: true,
        interval_minutes: None,
        push: true,
        sync_mode: None,
        branch: None,
        group: None,
        notification_policy: None,
        inherit_sync_window: true,
        sync_window: None,
    });
    let policies = SyncPolicyGate::from_config(&config);
    config.settings.push = false;
    policies.replace(&config);
    let outcome = Git::local_fixture()?.synchronize_managed(
        &work,
        7,
        &expected,
        &policies,
        &Cancellation::new(),
    );
    assert_eq!(outcome.status, Status::Skipped, "{}", outcome.message);
    assert!(outcome.message.contains("push policy changed"));
    assert_eq!(
        command(&publish, &["rev-parse", "refs/heads/main"])?,
        original_remote
    );
    Ok(())
}

#[test]
fn policy_save_waits_for_an_admitted_push() -> Result<()> {
    let mut config = config::Config::default();
    config.repositories.push(config::Repository {
        id: 1,
        name: "Managed".into(),
        path: std::env::current_dir()?,
        automatic: true,
        interval_minutes: None,
        push: true,
        sync_mode: None,
        branch: None,
        group: None,
        notification_policy: None,
        inherit_sync_window: true,
        sync_window: None,
    });
    let policies = SyncPolicyGate::from_config(&config);
    let push_policies = policies.clone();
    let expected = SyncPolicy {
        pull: true,
        push: true,
        branch: None,
    };
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let push = thread::spawn(move || {
        push_policies
            .with_current(1, &expected, || {
                started_tx.send(())?;
                release_rx.recv()?;
                Ok(())
            })
            .map(|result| result.is_some())
    });
    started_rx.recv_timeout(Duration::from_secs(10))?;
    config.settings.push = false;
    let update_policies = policies;
    let (updated_tx, updated_rx) = mpsc::channel();
    let update = thread::spawn(move || {
        update_policies.replace(&config);
        updated_tx.send(())?;
        Ok::<_, anyhow::Error>(())
    });
    assert!(
        updated_rx.recv_timeout(Duration::from_millis(100)).is_err(),
        "configuration changed while a push admission was still active"
    );
    release_tx.send(())?;
    assert!(push.join().expect("push thread panicked")?);
    updated_rx.recv_timeout(Duration::from_secs(10))?;
    update.join().expect("policy thread panicked")?;
    Ok(())
}
