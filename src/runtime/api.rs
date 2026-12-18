use super::{
    Arc, AtomicBool, AtomicUsize, Cancellation, Config, Context, Git, HashMap, HashSet,
    HistoryRecord, HistoryStore, JoinHandle, Mutex, NotificationPolicy, Ordering, Outcome, PathBuf,
    Receiver, RemoteBranches, Request, Result, SyncPolicyGate, SyncPreview, SyncSender, SyncWindow,
    SystemTime, TrySendError, VecDeque, Worker, bail, config, ensure, logging, mpsc, thread,
};

/// UI requests; registrations require a fresh operation token and an empty Sync means all repositories.
#[derive(Clone, Debug)]
pub enum Command {
    Sync(Vec<u64>),
    Preview {
        operation: Cancellation,
        ids: Vec<u64>,
    },
    Retry(Vec<u64>),
    SyncGroup(Option<String>),
    AddExisting {
        path: PathBuf,
        name: String,
        automatic: bool,
        interval_minutes: Option<u64>,
        branch: Option<String>,
        group: Option<String>,
        notification_policy: Option<NotificationPolicy>,
        inherit_sync_window: bool,
        sync_window: Option<SyncWindow>,
        cancellation: Cancellation,
    },
    Discover {
        root: PathBuf,
        cancellation: Cancellation,
    },
    AddRepositories {
        repositories: Vec<crate::repository_list::RepositoryEntry>,
        cancellation: Cancellation,
    },
    Clone {
        url: String,
        path: PathBuf,
        name: String,
        automatic: bool,
        interval_minutes: Option<u64>,
        branch: Option<String>,
        group: Option<String>,
        notification_policy: Option<NotificationPolicy>,
        inherit_sync_window: bool,
        sync_window: Option<SyncWindow>,
        pin_branch: bool,
        cancellation: Cancellation,
    },
    ListLocalBranches {
        path: PathBuf,
        cancellation: Cancellation,
    },
    ListRemoteBranches {
        url: String,
        cancellation: Cancellation,
    },
    CheckUpdates {
        automatic: bool,
    },
    InstallUpdate,
    Update(Config),
    Remove(Vec<u64>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewItem {
    pub id: u64,
    pub name: String,
    pub preview: SyncPreview,
}

#[derive(Clone, Debug, Default)]
pub struct BulkReport {
    pub added: Vec<PathBuf>,
    pub skipped: Vec<(PathBuf, String)>,
    pub cancelled: bool,
}

/// Worker results, consumed by the main thread without transporting any GUI handles.
#[derive(Clone, Debug)]
pub enum Event {
    ConfigChanged(Config),
    HistorySnapshot(Vec<HistoryRecord>),
    HistoryAdded(HistoryRecord),
    ActionAcknowledged(String),
    PreviewStarted {
        operation: Cancellation,
        count: usize,
    },
    PreviewReady {
        operation: Cancellation,
        previews: Vec<PreviewItem>,
    },
    PreviewFailed {
        operation: Cancellation,
        id: u64,
        name: String,
        message: String,
    },
    PreviewRejected {
        operation: Cancellation,
        message: String,
    },
    Status {
        id: u64,
        outcome: Outcome,
        automatic: bool,
    },
    Deferred {
        id: u64,
        next_due: SystemTime,
        reason: String,
    },
    Added {
        id: u64,
    },
    Error {
        source: ErrorSource,
        message: String,
    },
    Busy {
        active: bool,
    },
    /// Repository-specific pending or active work; [`Event::Status`] ends that progress.
    Progress {
        id: u64,
        phase: Phase,
        automatic: bool,
    },
    Transfer {
        id: u64,
        detail: String,
        automatic: bool,
    },
    QueueWithdrawn {
        id: u64,
        reason: String,
    },
    /// The next automatic attempt, emitted on changes; None means disabled or removed.
    Schedule {
        id: u64,
        next_due: Option<SystemTime>,
    },
    /// Terminal acknowledgement for an accepted registration; compare operation tokens with `==`.
    RegistrationFinished {
        operation: Cancellation,
        result: RegistrationResult,
    },
    RegistrationProgress {
        operation: Cancellation,
        detail: String,
    },
    DiscoveryProgress {
        operation: Cancellation,
        path: PathBuf,
    },
    DiscoveryFinished {
        operation: Cancellation,
        result: std::result::Result<crate::discovery::ScanReport, String>,
    },
    BulkRegistrationFinished {
        operation: Cancellation,
        result: std::result::Result<BulkReport, String>,
    },
    Update {
        automatic: bool,
        result: UpdateResult,
    },
    Branches {
        operation: Cancellation,
        result: std::result::Result<RemoteBranches, String>,
    },
}

/// Distinguishes configuration acknowledgements from unrelated operation and logging failures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorSource {
    Configuration,
    Operation,
    Logging,
}

/// A repository's pending or active Git work, distinct from its latest completed outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Queued,
    Syncing,
}

/// The acknowledged end of one registration attempt, identified by its cancellation token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegistrationResult {
    Added { id: u64 },
    Cancelled,
    Failed { message: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateResult {
    Available {
        version: String,
        release_notes: String,
    },
    Current,
    Unmanaged,
    Downloading,
    Restarting(String),
    Busy,
    Failed(String),
}

/// Owns a single Git worker, its cancellation signal, and its bounded command queue.
#[derive(Debug)]
pub struct Runtime {
    pub(super) commands: SyncSender<Request>,
    pub(super) events: Receiver<Event>,
    pub(super) cancellation: Cancellation,
    pub(super) stopping: Arc<AtomicBool>,
    pub(super) busy: Arc<AtomicBool>,
    pub(super) pending: Arc<AtomicUsize>,
    pub(super) current: Arc<Mutex<Option<Cancellation>>>,
    pub(super) active_cancellations: Arc<Mutex<HashMap<u64, Cancellation>>>,
    pub(super) worker: Option<JoinHandle<()>>,
}

impl Runtime {
    /// Starts the worker after validating writable portable storage and installed Git.
    ///
    /// # Errors
    /// Reports invalid configuration, unavailable Git, unwritable config.toml, or thread creation failure.
    pub fn start(mut root: PathBuf, mut config: Config) -> Result<Self> {
        root = std::fs::canonicalize(&root)
            .with_context(|| format!("opening portable root {}", root.display()))?;
        for repository in &mut config.repositories {
            repository.path = config::resolve_path(&root, &repository.path)?;
        }
        config.save(&root)?;
        let git = Git::discover()?;
        let (commands, requests) = mpsc::sync_channel(32);
        let (sender, events) = mpsc::channel();
        let cancellation = Cancellation::default();
        let stopping = Arc::new(AtomicBool::new(false));
        let busy = Arc::new(AtomicBool::new(false));
        let pending = Arc::new(AtomicUsize::new(0));
        let current = Arc::new(Mutex::new(None));
        let active_cancellations = Arc::new(Mutex::new(HashMap::new()));
        let update_active = Arc::new(AtomicBool::new(false));
        let next_id = config.next_repository_id();
        config.last_repository_id = next_id.and_then(|id| id.checked_sub(1)).unwrap_or(u64::MAX);
        let push_policies = SyncPolicyGate::from_config(&config);
        let (history, history_error) = match HistoryStore::load(&root, &config.repositories) {
            Ok(history) => (history, None),
            Err(error) => {
                let message = format!(
                    "loading synchronization history failed; in-memory history will not persist: {error:#}"
                );
                log::error!("{message}");
                (HistoryStore::unavailable(), Some(message))
            }
        };
        let worker = Worker {
            root,
            config,
            git,
            push_policies,
            history,
            history_error,
            requests,
            events: sender,
            cancellation: Cancellation::new(),
            shutdown: cancellation.clone(),
            stopping: Arc::clone(&stopping),
            busy: Arc::clone(&busy),
            pending: Arc::clone(&pending),
            current: Arc::clone(&current),
            active_cancellations: Arc::clone(&active_cancellations),
            update_active: Arc::clone(&update_active),
            queued: VecDeque::new(),
            queued_ids: HashSet::new(),
            active: HashMap::new(),
            jobs: HashMap::new(),
            discovery_jobs: Vec::new(),
            preview_jobs: Vec::new(),
            previewing: HashSet::new(),
            preview_directories: HashSet::new(),
            deadlines: HashMap::new(),
            clock_instant: std::time::Instant::now(),
            clock_system: chrono::Local::now().timestamp(),
            clock_offset: {
                use chrono::Offset;
                chrono::Local::now().offset().fix().local_minus_utc()
            },
            successes: HashMap::new(),
            last_status: HashMap::new(),
            next_id,
            #[cfg(test)]
            sync_gate: None,
        };
        let worker = thread::Builder::new()
            .name("gitnest-git".into())
            .spawn(move || worker.run())
            .context("starting GitNest worker")?;
        Ok(Self {
            commands,
            events,
            cancellation,
            stopping,
            busy,
            pending,
            current,
            active_cancellations,
            worker: Some(worker),
        })
    }

    /// Submits without blocking; sync requests may queue, while removals reject active work.
    ///
    /// # Errors
    /// Reports busy, full-queue, or stopped-worker states; rejected requests emit no completion event.
    pub fn send(&self, command: Command) -> Result<()> {
        ensure!(
            !self.stopping.load(Ordering::Acquire),
            "GitNest is shutting down"
        );
        let registration = match &command {
            Command::AddExisting { cancellation, .. }
            | Command::Clone { cancellation, .. }
            | Command::Discover { cancellation, .. }
            | Command::AddRepositories { cancellation, .. }
            | Command::ListLocalBranches { cancellation, .. }
            | Command::ListRemoteBranches { cancellation, .. } => Some(cancellation.clone()),
            Command::Preview { operation, .. } => Some(operation.clone()),
            _ => None,
        };
        let cancellation = registration.unwrap_or_default();
        ensure!(
            !cancellation.commit_started(),
            "registration token is already completed; create a new operation token"
        );
        if matches!(command, Command::Remove(_)) {
            ensure!(
                self.pending.load(Ordering::Acquire) == 0,
                "GitNest is busy; wait for active synchronization before removing repositories"
            );
        }
        match self
            .commands
            .try_send(Request::Command(Box::new(command), cancellation))
        {
            Ok(()) => Ok(()),
            Err(error) => match error {
                TrySendError::Full(_) => {
                    bail!("GitNest command queue is full; wait for the worker")
                }
                TrySendError::Disconnected(_) => bail!("GitNest worker has stopped"),
            },
        }
    }

    /// Drains currently available events without waiting.
    #[must_use]
    pub fn try_events(&self) -> Vec<Event> {
        let mut events: Vec<_> = self.events.try_iter().collect();
        events.extend(
            logging::take_errors()
                .into_iter()
                .map(|message| Event::Error {
                    source: ErrorSource::Logging,
                    message,
                }),
        );
        events
    }

    /// Requests cancellation of the current batch, including its owned Git child processes.
    ///
    /// # Panics
    /// Panics if an internal worker panic poisoned the active-operation bookkeeping lock.
    pub fn cancel_current(&self) {
        if !self.busy.load(Ordering::Acquire) {
            return;
        }
        let current = self
            .current
            .lock()
            .expect("active operation slot poisoned")
            .clone();
        if let Some(current) = current {
            let _ = current.cancel();
        }
        for cancellation in self
            .active_cancellations
            .lock()
            .expect("active cancellation map poisoned")
            .values()
        {
            let _ = cancellation.cancel();
        }
    }

    /// Cancels active Git, wakes the worker, and waits for safe teardown.
    ///
    /// # Errors
    /// Reports a worker panic; configuration writes are allowed to complete before exit.
    pub fn shutdown(mut self) -> Result<()> {
        self.request_stop();
        if let Some(worker) = self.worker.take() {
            worker
                .join()
                .map_err(|_| anyhow::anyhow!("GitNest worker panicked during shutdown"))?;
        }
        Ok(())
    }

    pub(super) fn request_stop(&self) {
        self.stopping.store(true, Ordering::Release);
        let _ = self.cancellation.cancel();
        let _ = self.commands.try_send(Request::Shutdown);
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        // Explicit shutdown joins; Drop only signals and releases ownership without blocking.
        self.request_stop();
    }
}

impl std::fmt::Display for Phase {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Queued => "Queued",
            Self::Syncing => "Syncing",
        })
    }
}
