use super::{
    Arc, AtomicBool, AtomicUsize, Attempt, Cancellation, Command, Config, ErrorSource, Event, Git,
    HashMap, HashSet, Instant, JoinHandle, Mutex, Ordering, Outcome, PROGRESS_QUEUE_CAPACITY,
    PathBuf, Phase, Receiver, RecvTimeoutError, RegistrationResult, Result, Status, SyncPolicy,
    SyncPolicyGate, SystemTime, VecDeque, canonical_key, ensure, logging, mpsc, thread,
};

#[derive(Debug)]
pub(super) enum Request {
    Command(Box<Command>, Cancellation),
    Shutdown,
}

pub(super) struct Worker {
    pub(super) root: PathBuf,
    pub(super) config: Config,
    pub(super) git: Git,
    pub(super) push_policies: SyncPolicyGate,
    pub(super) requests: Receiver<Request>,
    pub(super) events: mpsc::Sender<Event>,
    pub(super) cancellation: Cancellation,
    pub(super) shutdown: Cancellation,
    pub(super) stopping: Arc<AtomicBool>,
    pub(super) busy: Arc<AtomicBool>,
    pub(super) pending: Arc<AtomicUsize>,
    pub(super) current: Arc<Mutex<Option<Cancellation>>>,
    pub(super) active_cancellations: Arc<Mutex<HashMap<u64, Cancellation>>>,
    pub(super) update_active: Arc<AtomicBool>,
    pub(super) queued: VecDeque<(u64, Attempt)>,
    pub(super) queued_ids: HashSet<u64>,
    pub(super) active: HashMap<u64, ActiveSync>,
    pub(super) jobs: HashMap<u64, JoinHandle<()>>,
    pub(super) deadlines: HashMap<u64, Instant>,
    pub(super) successes: HashMap<u64, SystemTime>,
    pub(super) next_id: Option<u64>,
    #[cfg(test)]
    pub(super) sync_gate: Option<SyncGate>,
}

#[derive(Debug)]
pub(super) struct ActiveSync {
    pub(super) common_directory: PathBuf,
}

#[derive(Debug)]
pub(super) struct SyncComplete {
    id: u64,
    outcome: Outcome,
    attempt: Attempt,
}

pub(super) enum SyncUpdate {
    Transfer {
        id: u64,
        detail: String,
        automatic: bool,
    },
    Complete(SyncComplete),
}

#[cfg(test)]
#[derive(Clone)]
pub(super) struct SyncGate {
    pub(super) started: mpsc::Sender<()>,
    pub(super) release: Arc<Mutex<Receiver<()>>>,
}

impl Worker {
    pub(super) fn run(mut self) {
        let (completed_sender, completed) = mpsc::sync_channel(PROGRESS_QUEUE_CAPACITY);
        self.reschedule();
        while !self.stopping.load(Ordering::Acquire) {
            self.queue_due();
            self.dispatch(&completed_sender);
            self.drain_completions(&completed);
            let next_deadline = self
                .deadlines
                .values()
                .min()
                .map_or(std::time::Duration::from_secs(60), |deadline| {
                    deadline.saturating_duration_since(Instant::now())
                });
            let timeout = if self.active.is_empty() && self.queued.is_empty() {
                next_deadline
            } else {
                next_deadline.min(std::time::Duration::from_millis(25))
            };
            let request = match self.requests.recv_timeout(timeout) {
                Ok(request) => Some(request),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            if self.stopping.load(Ordering::Acquire) {
                if let Some(Request::Command(command, _)) = &request {
                    self.cancel_queued_registration(command);
                }
                break;
            }
            match request {
                Some(Request::Shutdown) => break,
                Some(Request::Command(command, cancellation)) => {
                    let command = *command;
                    if matches!(command, Command::Sync(_)) {
                        if let Err(error) = self.handle_async(command) {
                            self.error(ErrorSource::Operation, &error);
                        }
                        continue;
                    }
                    let work = !matches!(
                        command,
                        Command::Update(_) | Command::CheckUpdates { .. } | Command::InstallUpdate
                    );
                    let source = match &command {
                        Command::Update(_) | Command::Remove(_) => ErrorSource::Configuration,
                        _ => ErrorSource::Operation,
                    };
                    if work {
                        self.activate(cancellation);
                        if self.stopping.load(Ordering::Acquire) {
                            self.cancel_queued_registration(&command);
                            self.finish();
                            break;
                        }
                    }
                    if let Err(error) = self.handle(command) {
                        self.error(source, &error);
                    }
                    if work {
                        self.finish();
                    }
                }
                None => {}
            }
        }
        for request in self.requests.try_iter() {
            if let Request::Command(command, _) = request {
                self.cancel_queued_registration(&command);
            }
        }
        let _ = self.shutdown.cancel();
        for (_, cancellation) in self
            .active_cancellations
            .lock()
            .expect("active cancellation map poisoned")
            .drain()
        {
            let _ = cancellation.cancel();
        }
        while !self.jobs.is_empty() {
            self.drain_completions(&completed);
            if !self.jobs.is_empty() {
                thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        self.drain_completions(&completed);
    }

    pub(super) fn cancel_queued_registration(&self, command: &Command) {
        if let Command::AddExisting { cancellation, .. } | Command::Clone { cancellation, .. } =
            command
        {
            let _ = cancellation.cancel();
            self.emit(Event::RegistrationFinished {
                operation: cancellation.clone(),
                result: RegistrationResult::Cancelled,
            });
        } else if let Command::ListLocalBranches { cancellation, .. }
        | Command::ListRemoteBranches { cancellation, .. } = command
        {
            let _ = cancellation.cancel();
            self.emit(Event::Branches {
                operation: cancellation.clone(),
                result: Err("Branch lookup cancelled.".into()),
            });
        }
    }

    pub(super) fn handle_async(&mut self, command: Command) -> Result<()> {
        let Command::Sync(ids) = command else {
            return self.handle(command);
        };
        let selected: HashSet<_> = ids.iter().copied().collect();
        ensure!(
            selected.iter().all(|id| self
                .config
                .repositories
                .iter()
                .any(|repository| repository.id == *id)),
            "selected repository is no longer registered"
        );
        let ids: Vec<_> = self
            .config
            .repositories
            .iter()
            .filter(|repository| selected.is_empty() || selected.contains(&repository.id))
            .map(|repository| repository.id)
            .collect();
        for id in ids {
            self.queue_sync(id, Attempt::Manual);
        }
        Ok(())
    }

    pub(super) fn queue_due(&mut self) {
        let now = Instant::now();
        let due: Vec<_> = self
            .config
            .repositories
            .iter()
            .filter(|repository| {
                self.deadlines
                    .get(&repository.id)
                    .is_some_and(|deadline| *deadline <= now)
            })
            .map(|repository| repository.id)
            .collect();
        for id in due {
            if self.queue_sync(id, Attempt::Automatic) {
                self.deadlines.remove(&id);
            }
        }
    }

    pub(super) fn queue_sync(&mut self, id: u64, attempt: Attempt) -> bool {
        if self.active.contains_key(&id) {
            return false;
        }
        if self.queued_ids.contains(&id) {
            if matches!(attempt, Attempt::Manual)
                && let Some((_, queued)) = self
                    .queued
                    .iter_mut()
                    .find(|(queued_id, _)| *queued_id == id)
            {
                *queued = Attempt::Manual;
            }
            return false;
        }
        self.queued_ids.insert(id);
        self.queued.push_back((id, attempt));
        self.emit(Event::Progress {
            id,
            phase: Phase::Queued,
            automatic: matches!(attempt, Attempt::Automatic),
        });
        self.pending.store(
            self.queued.len()
                + self.active.len()
                + usize::from(
                    self.current
                        .lock()
                        .expect("active operation slot poisoned")
                        .is_some(),
                ),
            Ordering::Release,
        );
        if !self.busy.swap(true, Ordering::AcqRel) {
            self.emit(Event::Busy { active: true });
        }
        true
    }

    pub(super) fn dispatch(&mut self, completed: &mpsc::SyncSender<SyncUpdate>) {
        while self.active.len() < usize::from(self.config.settings.max_parallel) {
            let active_directories: HashSet<_> = self
                .active
                .values()
                .map(|active| active.common_directory.clone())
                .collect();
            let Some(index) = self.queued.iter().position(|(id, attempt)| {
                let Some(repository) = self
                    .config
                    .repositories
                    .iter()
                    .find(|repository| repository.id == *id)
                else {
                    return true;
                };
                if matches!(attempt, Attempt::Automatic)
                    && self.config.effective_interval(repository).is_none()
                {
                    return true;
                }
                let key = self
                    .git
                    .common_directory(&repository.path, &self.shutdown)
                    .unwrap_or_else(|_| canonical_key(&repository.path));
                !active_directories.contains(&key)
            }) else {
                break;
            };
            let (id, attempt) = self.queued.remove(index).expect("queued index exists");
            self.queued_ids.remove(&id);
            let Some(repository) = self
                .config
                .repositories
                .iter()
                .find(|repository| repository.id == id)
                .cloned()
            else {
                continue;
            };
            if matches!(attempt, Attempt::Automatic)
                && self.config.effective_interval(&repository).is_none()
            {
                self.refresh_activity();
                continue;
            }
            let common_directory = self
                .git
                .common_directory(&repository.path, &self.shutdown)
                .unwrap_or_else(|_| canonical_key(&repository.path));
            let cancellation = Cancellation::new();
            let combined = cancellation.combined_with(&self.shutdown);
            let policy = SyncPolicy {
                push: self.config.settings.push && repository.push,
                branch: repository.branch,
            };
            let automatic = matches!(attempt, Attempt::Automatic);
            let progress = completed.clone();
            let git = self.git.with_progress(move |detail| {
                let _ = progress.try_send(SyncUpdate::Transfer {
                    id,
                    detail,
                    automatic,
                });
            });
            let completed = completed.clone();
            let push_policies = self.push_policies.clone();
            #[cfg(test)]
            let sync_gate = self.sync_gate.clone();
            self.emit(Event::Progress {
                id,
                phase: Phase::Syncing,
                automatic,
            });
            self.active.insert(id, ActiveSync { common_directory });
            self.active_cancellations
                .lock()
                .expect("active cancellation map poisoned")
                .insert(id, cancellation);
            let job = thread::Builder::new()
                .name(format!("gitnest-sync-{id}"))
                .spawn(move || {
                    #[cfg(test)]
                    if let Some(gate) = sync_gate {
                        let _ = gate.started.send(());
                        let _ = gate
                            .release
                            .lock()
                            .expect("sync gate release channel poisoned")
                            .recv();
                    }
                    let outcome = git.synchronize_managed(
                        &repository.path,
                        id,
                        &policy,
                        &push_policies,
                        &combined,
                    );
                    let _ = completed.send(SyncUpdate::Complete(SyncComplete {
                        id,
                        outcome,
                        attempt,
                    }));
                });
            match job {
                Ok(job) => {
                    self.jobs.insert(id, job);
                }
                Err(error) => {
                    self.active.remove(&id);
                    self.active_cancellations
                        .lock()
                        .expect("active cancellation map poisoned")
                        .remove(&id);
                    let now = SystemTime::now();
                    self.complete_sync(SyncComplete {
                        id,
                        outcome: Outcome {
                            status: Status::Failed,
                            message: format!("starting synchronization thread: {error}"),
                            branch: None,
                            upstream: None,
                            push_target: None,
                            incoming_blocked: false,
                            last_attempt: now,
                            last_success: None,
                            duration: std::time::Duration::ZERO,
                        },
                        attempt,
                    });
                }
            }
            self.refresh_activity();
        }
    }

    pub(super) fn drain_completions(&mut self, completed: &Receiver<SyncUpdate>) {
        while let Ok(update) = completed.try_recv() {
            match update {
                SyncUpdate::Transfer {
                    id,
                    detail,
                    automatic,
                } => self.emit(Event::Transfer {
                    id,
                    detail,
                    automatic,
                }),
                SyncUpdate::Complete(result) => self.complete_sync(result),
            }
        }
    }

    pub(super) fn complete_sync(&mut self, completed: SyncComplete) {
        self.active.remove(&completed.id);
        self.active_cancellations
            .lock()
            .expect("active cancellation map poisoned")
            .remove(&completed.id);
        if let Some(job) = self.jobs.remove(&completed.id) {
            let _ = job.join();
        }
        let repository = self
            .config
            .repositories
            .iter()
            .find(|repository| repository.id == completed.id);
        let mut outcome = completed.outcome;
        if let Some(success) = outcome.last_success {
            self.successes.insert(completed.id, success);
        } else {
            outcome.last_success = self.successes.get(&completed.id).copied();
        }
        if let Some(repository) = repository
            && let Some(interval) = self.config.effective_interval(repository)
            && let Some(deadline) = Instant::now().checked_add(interval)
        {
            self.deadlines.insert(completed.id, deadline);
        }
        let automatic = completed.attempt.is_automatic();
        Self::log_sync(completed.id, completed.attempt, &outcome);
        self.emit(Event::Status {
            id: completed.id,
            outcome,
            automatic,
        });
        self.emit_schedule(completed.id);
        self.refresh_activity();
    }

    pub(super) fn refresh_activity(&self) {
        let serial = self
            .current
            .lock()
            .expect("active operation slot poisoned")
            .is_some();
        let count = self.queued.len() + self.active.len() + usize::from(serial);
        self.pending.store(count, Ordering::Release);
        let active = count > 0;
        if self.busy.swap(active, Ordering::AcqRel) != active {
            self.emit(Event::Busy { active });
        }
    }

    pub(super) fn activate(&mut self, cancellation: Cancellation) {
        self.cancellation = cancellation.combined_with(&self.shutdown);
        *self.current.lock().expect("active operation slot poisoned") = Some(cancellation);
        self.refresh_activity();
    }

    pub(super) fn finish(&self) {
        self.current
            .lock()
            .expect("active operation slot poisoned")
            .take();
        self.refresh_activity();
    }

    pub(super) fn emit(&self, event: Event) {
        let _ = self.events.send(event);
    }

    pub(super) fn error(&self, source: ErrorSource, error: &anyhow::Error) {
        let message = logging::redact(&format!("{error:#}"));
        log::error!("{message}");
        self.emit(Event::Error { source, message });
    }
}
