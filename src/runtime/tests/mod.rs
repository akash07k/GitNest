use super::*;
use std::time::Duration;

mod configuration;
mod pool;
mod registration;

fn worker(root: PathBuf, mut config: Config) -> Result<(Worker, Receiver<Event>)> {
    for repository in &mut config.repositories {
        repository.path = config::resolve_path(&root, &repository.path)?;
    }
    let (_sender, requests) = mpsc::sync_channel(32);
    let (events, receiver) = mpsc::channel();
    let next_id = config
        .repositories
        .iter()
        .map(|repository| repository.id)
        .max()
        .unwrap_or(0)
        .checked_add(1);
    let push_policies = SyncPolicyGate::from_config(&config);
    Ok((
        Worker {
            root,
            config,
            git: Git::discover()?,
            push_policies,
            requests,
            events,
            cancellation: Cancellation::default(),
            shutdown: Cancellation::default(),
            stopping: Arc::new(AtomicBool::new(false)),
            busy: Arc::new(AtomicBool::new(false)),
            pending: Arc::new(AtomicUsize::new(0)),
            current: Arc::new(Mutex::new(None)),
            active_cancellations: Arc::new(Mutex::new(HashMap::new())),
            update_active: Arc::new(AtomicBool::new(false)),
            queued: VecDeque::new(),
            queued_ids: HashSet::new(),
            active: HashMap::new(),
            jobs: HashMap::new(),
            deadlines: HashMap::new(),
            successes: HashMap::new(),
            next_id,
            sync_gate: None,
        },
        receiver,
    ))
}

fn empty_worktree(root: &std::path::Path, name: &str) -> Result<PathBuf> {
    let path = root.join(name);
    std::fs::create_dir(&path)?;
    for arguments in [
        vec!["init", "-b", "main"],
        vec![
            "remote",
            "add",
            "origin",
            "https://github.com/test/test.git",
        ],
    ] {
        let output = std::process::Command::new("git")
            .current_dir(&path)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "NUL")
            .args(arguments)
            .output()?;
        ensure!(
            output.status.success(),
            "fixture Git failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(path)
}

fn paused_runtime(
    root: PathBuf,
    config: Config,
) -> Result<(Runtime, Receiver<()>, mpsc::Sender<()>)> {
    config.save(&root)?;
    let (mut worker, events) = worker(root, config)?;
    let (commands, requests) = mpsc::sync_channel(32);
    let (started_sender, started) = mpsc::channel();
    let (release, resume) = mpsc::channel();
    worker.requests = requests;
    worker.sync_gate = Some(SyncGate {
        started: started_sender,
        release: Arc::new(Mutex::new(resume)),
    });
    let cancellation = worker.shutdown.clone();
    let stopping = Arc::clone(&worker.stopping);
    let busy = Arc::clone(&worker.busy);
    let pending = Arc::clone(&worker.pending);
    let current = Arc::clone(&worker.current);
    let active_cancellations = Arc::clone(&worker.active_cancellations);
    let worker = thread::Builder::new().spawn(move || worker.run())?;
    Ok((
        Runtime {
            commands,
            events,
            cancellation,
            stopping,
            busy,
            pending,
            current,
            active_cancellations,
            worker: Some(worker),
        },
        started,
        release,
    ))
}
