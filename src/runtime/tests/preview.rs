use super::*;
use chrono::Datelike;

#[test]
fn preview_is_batch_only_and_does_not_enter_sync_history() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let (mut worker, events) = worker(
        root.path().to_path_buf(),
        missing_repository_config("Missing"),
    )?;
    let operation = Cancellation::new();
    let (completed, updates) = mpsc::sync_channel(8);
    worker.handle_async(
        Command::Preview {
            operation: operation.clone(),
            ids: vec![1],
        },
        &completed,
    )?;
    while worker.preview_jobs.iter().any(|job| !job.is_finished()) {
        thread::sleep(Duration::from_millis(5));
    }
    worker.drain_completions(&updates);
    let emitted: Vec<_> = events.try_iter().collect();
    assert!(emitted.iter().any(|event| matches!(
        event,
        Event::PreviewStarted {
            operation: started,
            count: 1
        } if started == &operation
    )));
    assert!(emitted.iter().any(|event| matches!(
        event,
        Event::PreviewReady {
            operation: ready,
            previews
        } if ready == &operation
            && previews.len() == 1
            && previews[0].id == 1
            && previews[0].preview.blocker.is_some()
    )));
    assert!(!worker.busy.load(Ordering::Acquire));
    assert!(worker.queued.is_empty());
    Ok(())
}

#[test]
fn preview_does_not_overlap_queued_synchronization() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let (mut worker, events) = worker(
        root.path().to_path_buf(),
        missing_repository_config("Queued"),
    )?;
    assert!(worker.queue_sync(1, Attempt::Manual));
    let _: Vec<_> = events.try_iter().collect();
    let operation = Cancellation::new();
    let (completed, _updates) = mpsc::sync_channel(8);
    worker.handle_async(
        Command::Preview {
            operation: operation.clone(),
            ids: vec![1],
        },
        &completed,
    )?;
    let emitted: Vec<_> = events.try_iter().collect();
    assert!(worker.preview_jobs.is_empty());
    assert!(worker.previewing.is_empty());
    assert!(emitted.iter().any(|event| matches!(
        event,
        Event::PreviewReady {
            operation: ready,
            previews
        } if ready == &operation
            && previews[0]
                .preview
                .blocker
                .as_deref()
                .is_some_and(|message| message.contains("already active or queued"))
    )));
    Ok(())
}

#[test]
fn completed_sync_reschedules_with_an_allowed_window_deadline() -> Result<()> {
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
    let window = SyncWindow {
        days: vec![weekday],
        start_minute: 9 * 60,
        end_minute: 10 * 60,
    };
    let mut config = missing_repository_config("Missing");
    config.settings.automatic = true;
    config.settings.sync_window = Some(window.clone());
    config.repositories[0].interval_minutes = Some(1);
    let runtime = Runtime::start(root.path().to_path_buf(), config)?;
    runtime.send(Command::Sync(vec![1]))?;
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut status_seen = false;
    let mut next_due = None;
    while next_due.is_none() {
        match runtime
            .events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))?
        {
            Event::Status { id: 1, .. } => status_seen = true,
            Event::Schedule {
                id: 1,
                next_due: Some(value),
            } if status_seen => next_due = Some(value),
            _ => {}
        }
    }
    runtime.shutdown()?;
    let next_due = next_due.expect("completion emitted a next due time");
    assert!(
        crate::runtime::scheduling::window_allows_now(&window, next_due),
        "scheduled {next_due:?} outside {window:?}"
    );
    Ok(())
}

fn missing_repository_config(name: &str) -> Config {
    let mut config = Config::default();
    config.repositories.push(Repository {
        id: 1,
        name: name.into(),
        path: PathBuf::from("missing"),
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
    config
}
