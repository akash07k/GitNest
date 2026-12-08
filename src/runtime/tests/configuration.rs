use super::*;

#[test]
fn configuration_failures_are_distinct_from_operation_failures() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let config = Config::default();
    let runtime = Runtime::start(root.path().to_path_buf(), config.clone())?;
    let saved = std::fs::read(root.path().join("config.toml"))?;
    let mut invalid = config;
    invalid.settings.interval_minutes = 0;
    for (command, expected) in [
        (Command::Update(invalid), ErrorSource::Configuration),
        (Command::Sync(vec![99]), ErrorSource::Operation),
    ] {
        runtime.send(command)?;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let event = runtime
                .events
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))?;
            match event {
                Event::Error { source, message } => {
                    assert_eq!(source, expected, "{message}");
                    break;
                }
                Event::ConfigChanged(_) => {
                    panic!("a rejected command must not acknowledge a configuration save");
                }
                _ => {}
            }
        }
        assert_eq!(
            std::fs::read(root.path().join("config.toml"))?,
            saved,
            "rejected commands must preserve saved configuration"
        );
    }
    runtime.shutdown()?;
    Ok(())
}

#[test]
fn global_and_repository_schedules_manual_sync_and_non_destructive_removal() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let folder = root.path().join("missing");
    let mut config = Config::default();
    config.settings.automatic = false;
    config.repositories.push(Repository {
        id: 1,
        name: "Missing".into(),
        path: folder.clone(),
        automatic: false,
        interval_minutes: Some(1),
        push: true,
        sync_mode: None,
        branch: None,
        group: None,
        notification_policy: None,
        inherit_sync_window: true,
        sync_window: None,
    });
    assert!(deadlines(&config, Instant::now(), SystemTime::now()).is_empty());
    let runtime = Runtime::start(root.path().to_path_buf(), config)?;
    runtime.send(Command::Sync(vec![1]))?;
    let mut status = None;
    let began = Instant::now();
    while began.elapsed() < Duration::from_secs(10) {
        for event in runtime.try_events() {
            if let Event::Status {
                outcome, automatic, ..
            } = event
            {
                assert!(
                    !automatic,
                    "manual synchronization must bypass automatic flags"
                );
                status = Some(outcome.status);
            }
        }
        if status.is_some() && !runtime.busy.load(Ordering::Acquire) {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(status, Some(Status::Missing));
    std::fs::create_dir(&folder)?;
    std::fs::write(folder.join("keep"), "user files")?;
    runtime.send(Command::Remove(vec![1]))?;
    let began = Instant::now();
    let mut removed = false;
    while began.elapsed() < Duration::from_secs(10) {
        removed |= runtime.try_events().iter().any(
            |event| matches!(event, Event::ConfigChanged(config) if config.repositories.is_empty()),
        );
        if removed {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    runtime.shutdown()?;
    assert!(removed);
    assert_eq!(std::fs::read_to_string(folder.join("keep"))?, "user files");
    assert_eq!(Config::load(root.path())?.repositories, []);
    Ok(())
}

#[test]
fn scheduling_uses_one_future_deadline_and_overrides() {
    let config = Config {
        repositories: vec![
            Repository {
                id: 1,
                name: "Global".into(),
                path: PathBuf::from("one"),
                automatic: true,
                interval_minutes: None,
                push: true,
                sync_mode: None,
                branch: None,
                group: None,
                notification_policy: None,
                inherit_sync_window: true,
                sync_window: None,
            },
            Repository {
                id: 2,
                name: "Override".into(),
                path: PathBuf::from("two"),
                automatic: true,
                interval_minutes: Some(5),
                push: true,
                sync_mode: None,
                branch: None,
                group: None,
                notification_policy: None,
                inherit_sync_window: true,
                sync_window: None,
            },
            Repository {
                id: 3,
                name: "Off".into(),
                path: PathBuf::from("three"),
                automatic: false,
                interval_minutes: None,
                push: true,
                sync_mode: None,
                branch: None,
                group: None,
                notification_policy: None,
                inherit_sync_window: true,
                sync_window: None,
            },
        ],
        ..Config::default()
    };
    let now = Instant::now();
    let system_now = SystemTime::now();
    let deadlines = deadlines(&config, now, system_now);
    assert_eq!(deadlines[&1].duration_since(now), Duration::from_mins(30));
    assert_eq!(deadlines[&2].duration_since(now), Duration::from_secs(300));
    assert!(!deadlines.contains_key(&3));
}

#[test]
fn disabling_automatic_sync_withdraws_queued_progress() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let mut config = Config::default();
    config.repositories.push(Repository {
        id: 1,
        name: "Queued".into(),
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
    let (mut worker, events) = worker(root.path().to_path_buf(), config)?;
    assert!(worker.queue_sync(1, Attempt::Automatic));
    let _: Vec<_> = events.try_iter().collect();
    worker.config.settings.automatic = false;
    let (completed, _receiver) = mpsc::sync_channel(1);
    worker.dispatch(&completed);
    assert!(worker.queued.is_empty());
    assert!(!worker.busy.load(Ordering::Acquire));
    assert!(events.try_iter().any(|event| {
        matches!(
            event,
            Event::QueueWithdrawn { id: 1, reason }
                if reason.contains("disabled before this queued attempt")
        )
    }));
    Ok(())
}

#[test]
fn preview_is_batch_only_and_does_not_enter_sync_history() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let mut config = Config::default();
    config.repositories.push(Repository {
        id: 1,
        name: "Missing".into(),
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
    let (mut worker, events) = worker(root.path().to_path_buf(), config)?;
    worker.handle_async(Command::Preview(vec![1]))?;
    let emitted: Vec<_> = events.try_iter().collect();
    assert!(
        emitted
            .iter()
            .any(|event| matches!(event, Event::PreviewStarted { count: 1 }))
    );
    assert!(emitted.iter().any(|event| {
        matches!(
            event,
            Event::PreviewReady(previews)
                if previews.len() == 1
                    && previews[0].id == 1
                    && previews[0].preview.blocker.is_some()
        )
    }));
    assert!(!worker.busy.load(Ordering::Acquire));
    assert!(worker.queued.is_empty());
    Ok(())
}

#[test]
fn missed_deadlines_coalesce_and_every_automatic_failure_has_an_event() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let mut config = Config::default();
    config.repositories.push(Repository {
        id: 1,
        name: "Missing".into(),
        path: root.path().join("missing"),
        automatic: true,
        interval_minutes: Some(1),
        push: true,
        sync_mode: None,
        branch: None,
        group: None,
        notification_policy: None,
        inherit_sync_window: true,
        sync_window: None,
    });
    let now = Instant::now();
    let system_now = SystemTime::now();
    let overdue = now.checked_sub(Duration::from_secs(600)).unwrap();
    let existing = HashMap::from([(1, overdue)]);
    let mut renamed = config.clone();
    renamed.repositories[0].name = "Renamed".into();
    assert_eq!(
        changed_deadlines(&config, &renamed, &existing, now, system_now)[&1],
        overdue,
        "unrelated preferences must not postpone a pending attempt"
    );
    renamed.settings.automatic = false;
    assert!(changed_deadlines(&config, &renamed, &existing, now, system_now).is_empty());
    let (mut worker, events) = worker(root.path().to_path_buf(), config)?;
    worker.deadlines = existing;
    worker.sync(1, Attempt::Automatic);
    assert_eq!(
        worker.deadlines.len(),
        1,
        "missed intervals must not create a catch-up queue"
    );
    assert!(worker.deadlines[&1] >= now + Duration::from_secs(60));
    worker.sync(1, Attempt::Automatic);
    let failures = events.try_iter().filter(|event|
        matches!(event, Event::Status { automatic: true, outcome, .. } if outcome.status == Status::Missing)).count();
    assert_eq!(
        failures, 2,
        "each automatic failure must remain eligible for a notification"
    );
    let mut two = worker.config.clone();
    let mut second = two.repositories[0].clone();
    second.id = 2;
    two.repositories.push(second);
    let old = now.checked_sub(Duration::from_secs(60)).unwrap();
    let ordered = HashMap::from([(1, now), (2, old)]);
    assert_eq!(
        due_repository(&two, &ordered, now),
        Some(2),
        "a short interval must not starve older pending repositories"
    );
    Ok(())
}

#[test]
fn busy_rejection_and_failed_removal_leave_registration_and_files_intact() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let folder = root.path().join("repo");
    std::fs::create_dir(&folder)?;
    std::fs::write(folder.join("keep"), "unchanged")?;
    let mut config = Config::default();
    config.settings.automatic = false;
    config.repositories.push(Repository {
        id: 1,
        name: "Existing".into(),
        path: folder.clone(),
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
    let runtime = Runtime::start(root.path().to_path_buf(), config.clone())?;
    runtime.pending.store(1, Ordering::Release);
    assert!(runtime.send(Command::Remove(vec![1])).is_err());
    runtime.pending.store(0, Ordering::Release);
    runtime.shutdown()?;
    let (mut worker, events) = worker(root.path().to_path_buf(), config)?;
    let path = root.path().join("config.toml");
    let original_permissions = std::fs::metadata(&path)?.permissions();
    let mut permissions = original_permissions.clone();
    permissions.set_readonly(true);
    std::fs::set_permissions(&path, permissions)?;
    let result = worker.handle(Command::Remove(vec![1]));
    std::fs::set_permissions(&path, original_permissions)?;
    assert!(result.is_err());
    assert_eq!(worker.config.repositories.len(), 1);
    assert!(
        events
            .try_iter()
            .all(|event| !matches!(event, Event::ConfigChanged(_)))
    );
    assert_eq!(std::fs::read_to_string(folder.join("keep"))?, "unchanged");
    worker.handle(Command::Remove(vec![1]))?;
    let next = worker.with_repository(NewRepository {
        path: folder,
        name: "Re-added".into(),
        attempt: Attempt::Automatic,
        interval_minutes: None,
        group: None,
        notification_policy: None,
        inherit_sync_window: true,
        sync_window: None,
    })?;
    assert_eq!(
        next.repositories[0].id, 2,
        "IDs must not be reused during a session"
    );
    Ok(())
}

#[test]
fn coordinator_rechecks_removal_after_sync_was_queued() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let folder = root.path().join("repo");
    std::fs::create_dir(&folder)?;
    let mut config = Config::default();
    config.settings.automatic = false;
    config.repositories.push(Repository {
        id: 1,
        name: "Existing".into(),
        path: folder,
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
    let (mut worker, events) = worker(root.path().to_path_buf(), config)?;
    worker.queue_sync(1, Attempt::Manual);
    let error = worker
        .handle(Command::Remove(vec![1]))
        .expect_err("queued synchronization must block removal");
    assert!(error.to_string().contains("wait for synchronization"));
    assert_eq!(worker.config.repositories.len(), 1);
    assert!(events.try_iter().all(|event| !matches!(
        event,
        Event::ConfigChanged(_)
            | Event::Schedule {
                id: 1,
                next_due: None
            }
    )));
    Ok(())
}

#[test]
fn retry_and_group_actions_acknowledge_only_eligible_repositories() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let mut config = Config::default();
    config.settings.automatic = false;
    for (id, group) in [(1, Some("Work")), (2, Some("work")), (3, None)] {
        config.repositories.push(Repository {
            id,
            name: format!("Repo {id}"),
            path: root.path().join(format!("missing-{id}")),
            automatic: true,
            interval_minutes: None,
            push: true,
            sync_mode: None,
            branch: None,
            group: group.map(str::to_owned),
            notification_policy: None,
            inherit_sync_window: true,
            sync_window: None,
        });
    }
    let (mut worker, events) = worker(root.path().to_path_buf(), config)?;
    worker.last_status.insert(1, Status::Failed);
    worker.last_status.insert(2, Status::UpToDate);
    worker.handle_async(Command::Retry(vec![1, 2, 99]))?;
    let retry_events: Vec<_> = events.try_iter().collect();
    assert!(retry_events.iter().any(|event| matches!(
        event,
        Event::ActionAcknowledged(message) if message.contains("1 queued") && message.contains("2 not eligible")
    )));
    assert_eq!(
        retry_events
            .iter()
            .filter(|event| matches!(event, Event::Progress { id: 1, .. }))
            .count(),
        1
    );
    worker.handle_async(Command::SyncGroup(Some("WORK".into())))?;
    let group_events: Vec<_> = events.try_iter().collect();
    assert!(group_events.iter().any(|event| matches!(
        event,
        Event::ActionAcknowledged(message) if message.contains("1 already active or queued")
            && message.contains("1 queued")
    )));
    Ok(())
}

#[test]
fn automatic_job_outside_window_is_deferred_without_progress() -> Result<()> {
    use chrono::Datelike;

    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let tomorrow = (chrono::Local::now().weekday().num_days_from_monday() + 1) % 7;
    let weekday = [
        SyncWeekday::Monday,
        SyncWeekday::Tuesday,
        SyncWeekday::Wednesday,
        SyncWeekday::Thursday,
        SyncWeekday::Friday,
        SyncWeekday::Saturday,
        SyncWeekday::Sunday,
    ][usize::try_from(tomorrow).expect("weekday fits usize")];
    let mut config = Config::default();
    config.settings.sync_window = Some(SyncWindow {
        days: vec![weekday],
        start_minute: 9 * 60,
        end_minute: 10 * 60,
    });
    config.repositories.push(Repository {
        id: 1,
        name: "Missing".into(),
        path: root.path().join("missing"),
        automatic: true,
        interval_minutes: Some(1),
        push: true,
        sync_mode: None,
        branch: None,
        group: None,
        notification_policy: None,
        inherit_sync_window: true,
        sync_window: None,
    });
    let (mut worker, events) = worker(root.path().to_path_buf(), config)?;
    worker.deadlines.insert(
        1,
        Instant::now()
            .checked_sub(Duration::from_secs(1))
            .expect("past instant"),
    );
    worker.queue_due();
    let events: Vec<_> = events.try_iter().collect();
    assert!(
        events
            .iter()
            .any(|event| matches!(event, Event::Deferred { id: 1, .. }))
    );
    assert!(
        events
            .iter()
            .all(|event| !matches!(event, Event::Progress { .. }))
    );
    Ok(())
}

#[test]
fn progress_and_schedule_events_are_repository_directed_and_change_driven() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let mut config = Config::default();
    config.settings.automatic = false;
    for id in [1, 2] {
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
    let (mut worker, events) = worker(root.path().to_path_buf(), config)?;
    worker.reschedule();
    let initial: Vec<_> = events.try_iter().collect();
    assert_eq!(initial.len(), 2);
    assert!(
        initial
            .iter()
            .all(|event| matches!(event, Event::Schedule { next_due: None, .. }))
    );
    worker.handle(Command::Sync(vec![2]))?;
    let manual: Vec<_> = events.try_iter().collect();
    let progress: Vec<_> = manual
        .iter()
        .filter_map(|event| match event {
            Event::Progress {
                id,
                phase,
                automatic,
            } => {
                assert!(!automatic);
                Some((*id, *phase))
            }
            _ => None,
        })
        .collect();
    assert_eq!(progress, vec![(2, Phase::Queued), (2, Phase::Syncing)]);
    assert!(manual.iter().any(|event| matches!(
        event,
        Event::Schedule {
            id: 2,
            next_due: None
        }
    )));
    let mut next = worker.config.clone();
    next.settings.automatic = true;
    worker.handle(Command::Update(next))?;
    let scheduled: Vec<_> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::Schedule { id, next_due } => Some((id, next_due)),
            _ => None,
        })
        .collect();
    assert_eq!(scheduled.len(), 2);
    assert!(
        scheduled
            .iter()
            .all(|(_, due)| due.is_some_and(|due| due > SystemTime::now()))
    );
    worker.handle(Command::Remove(vec![2]))?;
    assert!(events.try_iter().any(|event| matches!(
        event,
        Event::Schedule {
            id: 2,
            next_due: None
        }
    )));
    assert!(
        events
            .try_iter()
            .all(|event| matches!(event, Event::HistorySnapshot(_))),
        "idle operation must only publish the pruned history snapshot"
    );
    Ok(())
}
