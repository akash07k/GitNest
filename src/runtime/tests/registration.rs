use super::*;

#[test]
fn clone_accepts_empty_child_in_nonempty_parent_and_preserves_nonempty_targets() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let remote = root.path().join("remote.git");
    let output = std::process::Command::new("git")
        .args(["init", "--bare"])
        .arg(&remote)
        .output()?;
    ensure!(output.status.success(), "initializing fixture remote");
    let parent = root.path().join("parent");
    std::fs::create_dir(&parent)?;
    let sibling = parent.join("keep.txt");
    std::fs::write(&sibling, "sibling")?;
    let empty = parent.join("empty");
    std::fs::create_dir(&empty)?;
    let git = Git::local_fixture()?;
    let url = remote.to_str().context("test remote Unicode")?;
    git.clone_repository(url, &empty, &Cancellation::new())?;
    assert!(empty.join(".git").is_dir());
    let occupied = parent.join("occupied");
    std::fs::create_dir(&occupied)?;
    let existing = occupied.join("keep.txt");
    std::fs::write(&existing, "existing")?;
    let error = git
        .clone_repository(url, &occupied, &Cancellation::new())
        .expect_err("a nonempty destination must be rejected");
    assert!(format!("{error:#}").contains("new or empty"));
    assert_eq!(std::fs::read_to_string(existing)?, "existing");
    assert_eq!(std::fs::read_to_string(sibling)?, "sibling");
    Ok(())
}

#[test]
fn bulk_registration_commits_valid_entries_and_reports_duplicates_and_failures() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let first = empty_worktree(root.path(), "first")?;
    let second = empty_worktree(root.path(), "second")?;
    let invalid = root.path().join("missing");
    let config = Config::load(root.path())?;
    let (mut worker, events) = worker(root.path().to_path_buf(), config)?;
    let mut enabled = RepositoryEntry::discovered(second.clone());
    enabled.automatic = true;
    enabled.push = false;
    enabled.interval_minutes = Some(30);
    let operation = Cancellation::new();
    worker.handle(Command::AddRepositories {
        repositories: vec![
            RepositoryEntry::discovered(first.clone()),
            RepositoryEntry {
                automatic: true,
                ..RepositoryEntry::discovered(first.clone())
            },
            RepositoryEntry::discovered(invalid.clone()),
            enabled,
        ],
        cancellation: operation.clone(),
    })?;
    let report = events
        .try_iter()
        .find_map(|event| match event {
            Event::BulkRegistrationFinished {
                operation: finished,
                result,
            } if finished == operation => Some(result),
            _ => None,
        })
        .context("bulk registration did not finish")?
        .map_err(anyhow::Error::msg)?;
    assert_eq!(report.added, vec![first.clone(), second.clone()]);
    assert_eq!(report.skipped.len(), 2);
    assert!(report.skipped.iter().any(|(path, _)| path == &first));
    assert!(report.skipped.iter().any(|(path, _)| path == &invalid));
    assert!(!report.cancelled);
    let saved = Config::load(root.path())?;
    assert_eq!(saved.repositories.len(), 2);
    assert_ne!(saved.repositories[0].id, saved.repositories[1].id);
    assert!(!saved.repositories[0].automatic);
    assert!(saved.repositories[1].automatic);
    assert!(!saved.repositories[1].push);
    assert_eq!(saved.repositories[1].interval_minutes, Some(30));
    Ok(())
}

#[test]
fn bulk_registration_cancellation_and_save_failure_do_not_change_config() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let path = empty_worktree(root.path(), "repository")?;
    let config = Config::load(root.path())?;
    let (mut worker, events) = worker(root.path().to_path_buf(), config)?;
    let before = std::fs::read(root.path().join("config.toml"))?;
    let operation = Cancellation::new();
    assert!(operation.cancel());
    worker.handle(Command::AddRepositories {
        repositories: vec![RepositoryEntry::discovered(path.clone())],
        cancellation: operation.clone(),
    })?;
    assert!(events.try_iter().any(|event| matches!(
        event,
        Event::BulkRegistrationFinished { operation: finished, result: Ok(report) }
            if finished == operation && report.cancelled && report.added.is_empty()
    )));
    assert_eq!(std::fs::read(root.path().join("config.toml"))?, before);
    let config_path = root.path().join("config.toml");
    let original_permissions = std::fs::metadata(&config_path)?.permissions();
    let mut readonly = original_permissions.clone();
    readonly.set_readonly(true);
    std::fs::set_permissions(&config_path, readonly)?;
    let operation = Cancellation::new();
    let result = worker.handle(Command::AddRepositories {
        repositories: vec![RepositoryEntry::discovered(path)],
        cancellation: operation.clone(),
    });
    std::fs::set_permissions(&config_path, original_permissions)?;
    result?;
    assert!(events.try_iter().any(|event| matches!(
        event,
        Event::BulkRegistrationFinished { operation: finished, result: Err(_) }
            if finished == operation
    )));
    assert_eq!(worker.config.repositories.len(), 0);
    assert_eq!(std::fs::read(config_path)?, before);
    Ok(())
}

#[test]
fn cancelled_clone_and_successful_clone_with_failed_registration_preserve_paths() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let remote = root.path().join("remote.git");
    let output = std::process::Command::new("git")
        .args(["-c", "safe.bareRepository=all", "init", "--bare"])
        .arg(&remote)
        .output()?;
    ensure!(
        output.status.success(),
        "initializing fixture remote: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let config = Config::load(root.path())?;
    let (mut worker, events) = worker(root.path().to_path_buf(), config)?;
    worker.git = Git::local_fixture()?;
    let clone = root.path().join("cloned");
    let operation = Cancellation::new();
    let mut command = Command::Clone {
        url: remote.to_str().context("test remote Unicode")?.into(),
        path: clone.clone(),
        name: "Cloned".into(),
        automatic: true,
        interval_minutes: None,
        branch: None,
        group: None,
        notification_policy: None,
        inherit_sync_window: true,
        sync_window: None,
        pin_branch: false,
        cancellation: operation.clone(),
    };
    assert!(operation.cancel());
    worker.handle(command.clone())?;
    assert!(events.try_iter().any(|event| matches!(event,
        Event::RegistrationFinished { operation: finished, result: RegistrationResult::Cancelled }
            if finished == operation)));
    assert!(
        !clone.exists(),
        "pre-start cancellation must not create a destination"
    );
    if let Command::Clone { cancellation, .. } = &mut command {
        *cancellation = Cancellation::new();
    }
    let config_path = root.path().join("config.toml");
    let before = std::fs::read(&config_path)?;
    let original_permissions = std::fs::metadata(&config_path)?.permissions();
    let mut readonly = original_permissions.clone();
    readonly.set_readonly(true);
    std::fs::set_permissions(&config_path, readonly)?;
    let result = worker.handle(command);
    std::fs::set_permissions(&config_path, original_permissions)?;
    result?;
    let events: Vec<_> = events.try_iter().collect();
    assert!(events.iter().any(|event| matches!(event,
        Event::RegistrationFinished { result: RegistrationResult::Failed { message }, .. }
            if message.contains("clone succeeded"))));
    assert!(
        clone.join(".git").is_dir(),
        "successful clone files must remain recoverable"
    );
    assert_eq!(worker.config.repositories, []);
    assert!(
        events
            .iter()
            .all(|event| !matches!(event, Event::Added { .. } | Event::ConfigChanged(_)))
    );
    assert_eq!(std::fs::read(config_path)?, before);
    Ok(())
}

#[test]
fn branch_lookup_and_explicit_clone_register_the_selected_branch() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let remote = root.path().join("remote.git");
    let source = root.path().join("source");
    std::fs::create_dir(&source)?;
    for (dir, args) in [
        (
            root.path(),
            vec!["init", "--bare", remote.to_str().context("remote path")?],
        ),
        (&remote, vec!["symbolic-ref", "HEAD", "refs/heads/main"]),
        (&source, vec!["init", "-b", "main"]),
        (&source, vec!["config", "user.name", "GitNest Test"]),
        (
            &source,
            vec!["config", "user.email", "test@example.invalid"],
        ),
        (&source, vec!["config", "commit.gpgSign", "false"]),
    ] {
        let output = std::process::Command::new("git")
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "NUL")
            .args(["-c", "safe.bareRepository=all"])
            .args(args)
            .output()?;
        ensure!(
            output.status.success(),
            "fixture: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    std::fs::write(source.join("file"), "initial")?;
    for args in [
        vec!["add", "file"],
        vec!["commit", "-m", "initial"],
        vec!["branch", "feature/topic"],
        vec![
            "remote",
            "add",
            "origin",
            remote.to_str().context("remote path")?,
        ],
        vec!["push", "origin", "main", "feature/topic"],
    ] {
        let output = std::process::Command::new("git")
            .current_dir(&source)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "NUL")
            .args(["-c", "safe.bareRepository=all"])
            .args(args)
            .output()?;
        ensure!(
            output.status.success(),
            "fixture: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let config = Config::load(root.path())?;
    let (mut worker, events) = worker(root.path().to_path_buf(), config)?;
    worker.git = Git::local_fixture()?;
    let lookup = Cancellation::new();
    worker.handle(Command::ListRemoteBranches {
        url: remote.to_str().context("remote path")?.to_owned(),
        cancellation: lookup.clone(),
    })?;
    let branches = events
        .try_iter()
        .find_map(|event| match event {
            Event::Branches { operation, result } if operation == lookup => Some(result),
            _ => None,
        })
        .context("branch listing did not complete")?
        .map_err(anyhow::Error::msg)?;
    assert_eq!(branches.default.as_deref(), Some("main"));
    assert!(branches.branches.iter().any(|name| name == "feature/topic"));
    let clone = root.path().join("clone");
    let operation = Cancellation::new();
    worker.handle(Command::Clone {
        url: remote.to_str().context("remote path")?.to_owned(),
        path: clone.clone(),
        name: "Clone".into(),
        automatic: false,
        interval_minutes: None,
        branch: Some("feature/topic".into()),
        group: None,
        notification_policy: None,
        inherit_sync_window: true,
        sync_window: None,
        pin_branch: true,
        cancellation: operation.clone(),
    })?;
    assert!(events.try_iter().any(|event| matches!(
        event,
        Event::RegistrationFinished {
            operation: finished,
            result: RegistrationResult::Added { .. },
        } if finished == operation
    )));
    assert_eq!(
        worker.config.repositories[0].branch.as_deref(),
        Some("feature/topic")
    );
    let output = std::process::Command::new("git")
        .current_dir(&clone)
        .args(["symbolic-ref", "--short", "HEAD"])
        .output()?;
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "feature/topic"
    );
    assert_eq!(
        Config::load(root.path())?.repositories[0].branch.as_deref(),
        Some("feature/topic")
    );
    for args in [
        vec!["config", "user.name", "GitNest Test"],
        vec!["config", "user.email", "test@example.invalid"],
        vec!["config", "commit.gpgSign", "false"],
    ] {
        let output = std::process::Command::new("git")
            .current_dir(&clone)
            .args(args)
            .output()?;
        ensure!(output.status.success(), "configuring clone fixture");
    }
    std::fs::write(clone.join("file"), "committed change")?;
    let output = std::process::Command::new("git")
        .current_dir(&clone)
        .args(["commit", "-am", "local"])
        .output()?;
    ensure!(output.status.success(), "committing clone fixture");
    let before = std::process::Command::new("git")
        .args(["-c", "safe.bareRepository=all"])
        .current_dir(&remote)
        .args(["rev-parse", "refs/heads/feature/topic"])
        .output()?;
    ensure!(before.status.success(), "reading remote branch");
    for (global, repository) in [(false, true), (true, false)] {
        worker.config.settings.push = global;
        worker.config.repositories[0].push = repository;
        worker.sync(worker.config.repositories[0].id, Attempt::Manual);
        let after = std::process::Command::new("git")
            .args(["-c", "safe.bareRepository=all"])
            .current_dir(&remote)
            .args(["rev-parse", "refs/heads/feature/topic"])
            .output()?;
        assert_eq!(
            after.stdout, before.stdout,
            "either switch must disable push"
        );
    }
    worker.config.settings.push = true;
    worker.config.repositories[0].push = true;
    worker.sync(worker.config.repositories[0].id, Attempt::Manual);
    let after = std::process::Command::new("git")
        .args(["-c", "safe.bareRepository=all"])
        .current_dir(&remote)
        .args(["rev-parse", "refs/heads/feature/topic"])
        .output()?;
    assert_ne!(after.stdout, before.stdout, "both switches enable push");
    Ok(())
}

#[test]
fn registration_cancel_at_atomic_commit_prevents_late_persistence_and_addition() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let path = empty_worktree(root.path(), "late cancellation")?;
    let config = Config::load(root.path())?;
    let before = std::fs::read(root.path().join("config.toml"))?;
    let (mut worker, events) = worker(root.path().to_path_buf(), config)?;
    let operation = Cancellation::new();
    worker.registration(operation.clone(), |worker, token| {
        let path = worker.git.worktree(&path, token)?;
        let next = worker.with_repository(NewRepository {
            path,
            name: String::new(),
            attempt: Attempt::Automatic,
            interval_minutes: None,
            group: None,
            notification_policy: None,
            inherit_sync_window: true,
            sync_window: None,
        })?;
        let id = next
            .repositories
            .last()
            .context("fixture repository missing")?
            .id;
        next.save_with_check(&worker.root, || {
            assert!(
                operation.cancel(),
                "cancellation must remain accepted while writing the temporary file"
            );
            token.claim_registration_commit()
        })?;
        worker.apply_saved(next);
        Ok(id)
    });
    let events: Vec<_> = events.try_iter().collect();
    assert!(events.iter().any(|event| matches!(event,
        Event::RegistrationFinished { operation: finished, result: RegistrationResult::Cancelled }
            if *finished == operation)));
    assert!(
        events
            .iter()
            .all(|event| !matches!(event, Event::Added { .. } | Event::ConfigChanged(_)))
    );
    assert_eq!(worker.config.repositories, []);
    assert_eq!(std::fs::read(root.path().join("config.toml"))?, before);
    Ok(())
}

#[test]
fn empty_registration_names_default_for_existing_folders_and_clones() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let existing = empty_worktree(root.path(), "existing folder")?;
    let config = Config::load(root.path())?;
    let (mut worker, events) = worker(root.path().to_path_buf(), config)?;
    let operation = Cancellation::new();
    worker.handle(Command::AddExisting {
        path: existing,
        name: "  ".into(),
        automatic: false,
        interval_minutes: None,
        branch: None,
        group: None,
        notification_policy: None,
        inherit_sync_window: true,
        sync_window: None,
        cancellation: operation.clone(),
    })?;
    assert!(
        !operation.cancel(),
        "cancellation after a claimed persistence commit must be rejected"
    );
    assert_eq!(worker.config.repositories[0].name, "existing folder");
    let remote = root.path().join("remote.git");
    let output = std::process::Command::new("git")
        .args(["init", "--bare"])
        .arg(&remote)
        .output()?;
    ensure!(output.status.success(), "initializing empty fixture remote");
    worker.git = Git::local_fixture()?;
    let clone_operation = Cancellation::new();
    worker.handle(Command::Clone {
        url: remote.to_str().context("fixture Unicode")?.into(),
        path: root.path().join("clone folder"),
        name: String::new(),
        automatic: false,
        interval_minutes: None,
        branch: None,
        group: None,
        notification_policy: None,
        inherit_sync_window: true,
        sync_window: None,
        pin_branch: false,
        cancellation: clone_operation.clone(),
    })?;
    assert_eq!(worker.config.repositories[1].name, "clone folder");
    assert_eq!(Config::load(root.path())?, worker.config);
    let completed: Vec<_> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::RegistrationFinished { operation, result } => Some((operation, result)),
            _ => None,
        })
        .collect();
    assert_eq!(
        completed,
        vec![
            (operation, RegistrationResult::Added { id: 1 }),
            (clone_operation, RegistrationResult::Added { id: 2 }),
        ]
    );
    Ok(())
}
