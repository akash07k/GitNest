use super::*;

#[test]
fn queued_registration_cancel_is_owned_and_does_not_cancel_an_unrelated_sync() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let running = empty_worktree(root.path(), "running")?;
    let added = empty_worktree(root.path(), "pending registration")?;
    let mut config = Config::default();
    config.settings.automatic = false;
    config.repositories.push(Repository {
        id: 1,
        name: "Running".into(),
        path: running,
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
    let (runtime, started, release) = paused_runtime(root.path().to_path_buf(), config)?;
    let before = std::fs::read(root.path().join("config.toml"))?;
    runtime.send(Command::Sync(vec![1]))?;
    started
        .recv_timeout(Duration::from_secs(10))
        .context("sync did not reach its gate")?;
    let operation = Cancellation::new();
    runtime.send(Command::AddExisting {
        path: added.clone(),
        name: String::new(),
        automatic: true,
        interval_minutes: None,
        group: None,
        notification_policy: None,
        inherit_sync_window: true,
        sync_window: None,
        branch: None,
        cancellation: operation.clone(),
    })?;
    assert!(
        operation.cancel(),
        "queued registration cancellation must be accepted"
    );
    let active = runtime
        .active_cancellations
        .lock()
        .expect("test active cancellation map")
        .get(&1)
        .cloned()
        .context("sync is not active")?;
    assert!(
        !active.is_cancelled(),
        "a registration token must not cancel the active sync"
    );
    release.send(())?;
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut synced = false;
    let mut cancelled = false;
    while !synced || !cancelled {
        let event = runtime
            .events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))?;
        match event {
            Event::Status { id: 1, outcome, .. } => {
                assert_eq!(
                    outcome.status,
                    Status::Skipped,
                    "unrelated sync was cancelled"
                );
                assert_eq!(outcome.branch.as_deref(), Some("main"));
                synced = true;
            }
            Event::RegistrationFinished {
                operation: finished,
                result,
            } if finished == operation => {
                assert_eq!(result, RegistrationResult::Cancelled);
                cancelled = true;
            }
            Event::Added { .. } | Event::ConfigChanged(_) => {
                panic!("cancelled registration was published")
            }
            _ => {}
        }
    }
    runtime.shutdown()?;
    assert_eq!(std::fs::read(root.path().join("config.toml"))?, before);
    assert!(
        added.join(".git").is_dir(),
        "registration cancellation must never remove user paths"
    );
    Ok(())
}

#[test]
fn bounded_sync_pool_overlaps_jobs_and_coalesces_duplicate_repository() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let mut config = Config::default();
    config.settings.automatic = false;
    config.settings.max_parallel = 2;
    for id in 1..=3 {
        config.repositories.push(Repository {
            id,
            name: format!("Repo {id}"),
            path: root.path().join(format!("missing-{id}")),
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
    }
    let (runtime, started, release) = paused_runtime(root.path().to_path_buf(), config)?;
    runtime.send(Command::Sync(Vec::new()))?;
    started.recv_timeout(Duration::from_secs(10))?;
    started.recv_timeout(Duration::from_secs(10))?;
    assert!(
        started.recv_timeout(Duration::from_millis(150)).is_err(),
        "the configured pool bound was exceeded"
    );
    runtime.send(Command::Sync(vec![1]))?;
    release.send(())?;
    started.recv_timeout(Duration::from_secs(10))?;
    release.send(())?;
    release.send(())?;
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut completed = HashSet::new();
    while completed.len() < 3 {
        if let Event::Status { id, .. } = runtime
            .events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))?
        {
            assert!(
                completed.insert(id),
                "duplicate job completed for repository {id}"
            );
        }
    }
    runtime.shutdown()?;
    Ok(())
}

#[test]
fn linked_worktrees_share_one_sync_slot() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let main = root.path().join("main");
    std::fs::create_dir(&main)?;
    let output = std::process::Command::new("git")
        .current_dir(&main)
        .args(["init", "-b", "main"])
        .output()?;
    ensure!(
        output.status.success(),
        "initializing linked-worktree fixture"
    );
    for args in [
        ["config", "user.name", "GitNest Test"],
        ["config", "user.email", "test@example.invalid"],
    ] {
        let output = std::process::Command::new("git")
            .current_dir(&main)
            .args(args)
            .output()?;
        ensure!(
            output.status.success(),
            "configuring linked-worktree fixture"
        );
    }
    std::fs::write(main.join("file"), "initial")?;
    let output = std::process::Command::new("git")
        .current_dir(&main)
        .args(["commit", "--allow-empty", "-m", "initial", "--", "file"])
        .output()?;
    if !output.status.success() {
        let output = std::process::Command::new("git")
            .current_dir(&main)
            .args(["add", "file"])
            .output()?;
        ensure!(output.status.success(), "staging linked-worktree fixture");
        let output = std::process::Command::new("git")
            .current_dir(&main)
            .args(["commit", "-m", "initial"])
            .output()?;
        ensure!(
            output.status.success(),
            "committing linked-worktree fixture"
        );
    }
    let linked = root.path().join("linked");
    let output = std::process::Command::new("git")
        .current_dir(&main)
        .args(["worktree", "add", "-b", "linked"])
        .arg(&linked)
        .output()?;
    ensure!(output.status.success(), "creating linked worktree");
    let mut config = Config::default();
    config.settings.automatic = false;
    config.settings.max_parallel = 2;
    for (id, path) in [(1, main), (2, linked)] {
        config.repositories.push(Repository {
            id,
            name: format!("Repo {id}"),
            path,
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
    }
    let (runtime, started, release) = paused_runtime(root.path().to_path_buf(), config)?;
    runtime.send(Command::Sync(Vec::new()))?;
    started.recv_timeout(Duration::from_secs(10))?;
    assert!(
        started.recv_timeout(Duration::from_millis(150)).is_err(),
        "linked worktrees ran concurrently against one common directory"
    );
    let preview_operation = Cancellation::new();
    runtime.send(Command::Preview {
        operation: preview_operation.clone(),
        ids: vec![2],
    })?;
    loop {
        match runtime.events.recv_timeout(Duration::from_secs(10))? {
            Event::PreviewReady {
                operation,
                previews,
            } if operation == preview_operation => {
                assert!(
                    previews[0]
                        .preview
                        .blocker
                        .as_deref()
                        .is_some_and(|message| message.contains("already active or queued")),
                    "a linked-worktree preview overlapped active synchronization"
                );
                break;
            }
            _ => {}
        }
    }
    release.send(())?;
    started.recv_timeout(Duration::from_secs(10))?;
    release.send(())?;
    for _ in 0..2 {
        loop {
            if matches!(
                runtime.events.recv_timeout(Duration::from_secs(10))?,
                Event::Status { .. }
            ) {
                break;
            }
        }
    }
    let batch_operation = Cancellation::new();
    runtime.send(Command::Preview {
        operation: batch_operation.clone(),
        ids: vec![1, 2],
    })?;
    loop {
        match runtime.events.recv_timeout(Duration::from_secs(10))? {
            Event::PreviewReady {
                operation,
                previews,
            } if operation == batch_operation => {
                assert_eq!(previews.len(), 2);
                assert!(previews.iter().all(|preview| {
                    preview
                        .preview
                        .blocker
                        .as_deref()
                        .is_none_or(|message| !message.contains("already active or queued"))
                }));
                break;
            }
            _ => {}
        }
    }
    runtime.shutdown()?;
    Ok(())
}

#[test]
fn shutdown_cancels_the_active_job_and_acknowledges_queued_registration() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let mut config = Config::default();
    config.settings.automatic = false;
    config.repositories.push(Repository {
        id: 1,
        name: "Running".into(),
        path: root.path().join("missing"),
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
    let (runtime, started, release) = paused_runtime(root.path().to_path_buf(), config)?;
    runtime.send(Command::Sync(vec![1]))?;
    started.recv_timeout(Duration::from_secs(10))?;
    let operation = Cancellation::new();
    let destination = root.path().join("must-not-be-created");
    runtime.send(Command::Clone {
        url: "https://github.com/test/test.git".into(),
        path: destination.clone(),
        name: String::new(),
        automatic: true,
        interval_minutes: None,
        group: None,
        notification_policy: None,
        inherit_sync_window: true,
        sync_window: None,
        branch: None,
        pin_branch: false,
        cancellation: operation.clone(),
    })?;
    runtime.request_stop();
    release.send(())?;
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut synced = false;
    let mut cancelled = false;
    while !synced || !cancelled {
        let event = runtime
            .events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))?;
        match event {
            Event::Status { id: 1, outcome, .. } => {
                assert_eq!(outcome.status, Status::Cancelled);
                synced = true;
            }
            Event::RegistrationFinished {
                operation: finished,
                result,
            } if finished == operation => {
                assert_eq!(result, RegistrationResult::Cancelled);
                cancelled = true;
            }
            _ => {}
        }
    }
    runtime.shutdown()?;
    assert!(!destination.exists());
    assert_eq!(Config::load(root.path())?.repositories.len(), 1);
    Ok(())
}
