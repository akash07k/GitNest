use super::{
    Config, Event, HashMap, Instant, Outcome, Path, PathBuf, Phase, Status, SyncPolicy, SystemTime,
    Worker,
};

impl Worker {
    pub(super) fn reschedule(&mut self) {
        let now = Instant::now();
        self.deadlines = deadlines(&self.config, now);
        self.emit_schedules();
    }

    pub(super) fn sync(&mut self, id: u64, attempt: Attempt) {
        let automatic = attempt.is_automatic();
        self.emit(Event::Progress {
            id,
            phase: Phase::Syncing,
            automatic,
        });
        #[cfg(test)]
        if let Some(gate) = &self.sync_gate {
            let _ = gate.started.send(());
            let _ = gate
                .release
                .lock()
                .expect("sync gate release channel poisoned")
                .recv();
        }
        let Some(repository) = self
            .config
            .repositories
            .iter()
            .find(|repository| repository.id == id)
        else {
            return;
        };
        let policy = SyncPolicy {
            push: self.config.settings.push && repository.push,
            branch: repository.branch.clone(),
        };
        let mut outcome = self
            .git
            .synchronize_with(&repository.path, &policy, &self.cancellation);
        if let Some(success) = outcome.last_success {
            self.successes.insert(id, success);
        } else {
            outcome.last_success = self.successes.get(&id).copied();
        }
        if let Some(interval) = self.config.effective_interval(repository)
            && let Some(deadline) = Instant::now().checked_add(interval)
        {
            self.deadlines.insert(id, deadline);
        }
        Self::log_sync(id, attempt, &outcome);
        self.emit(Event::Status {
            id,
            outcome,
            automatic,
        });
        self.emit_schedule(id);
    }

    pub(super) fn log_sync(id: u64, attempt: Attempt, outcome: &Outcome) {
        let automatic = attempt.is_automatic();
        if matches!(outcome.status, Status::Failed | Status::Missing) {
            log::error!(
                "sync repository={id} automatic={automatic} status={} duration_ms={} detail={}",
                outcome.status,
                outcome.duration.as_millis(),
                outcome.message
            );
        } else {
            log::info!(
                "sync repository={id} automatic={automatic} status={} duration_ms={} detail={}",
                outcome.status,
                outcome.duration.as_millis(),
                outcome.message
            );
        }
    }

    pub(super) fn emit_schedules(&self) {
        for repository in &self.config.repositories {
            self.emit_schedule(repository.id);
        }
    }

    pub(super) fn emit_schedule(&self, id: u64) {
        let next_due = self.deadlines.get(&id).and_then(|deadline| {
            SystemTime::now().checked_add(deadline.saturating_duration_since(Instant::now()))
        });
        self.emit(Event::Schedule { id, next_due });
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Attempt {
    Automatic,
    Manual,
}

impl Attempt {
    pub(super) const fn is_automatic(self) -> bool {
        matches!(self, Self::Automatic)
    }
}

pub(super) fn canonical_key(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

pub(super) fn deadlines(config: &Config, now: Instant) -> HashMap<u64, Instant> {
    config
        .repositories
        .iter()
        .filter_map(|repository| {
            let interval = config.effective_interval(repository)?;
            Some((repository.id, now.checked_add(interval)?))
        })
        .collect()
}

pub(super) fn changed_deadlines(
    previous: &Config,
    next: &Config,
    existing: &HashMap<u64, Instant>,
    now: Instant,
) -> HashMap<u64, Instant> {
    next.repositories
        .iter()
        .filter_map(|repository| {
            let interval = next.effective_interval(repository)?;
            let unchanged = previous
                .repositories
                .iter()
                .find(|old| old.id == repository.id)
                .is_some_and(|old| previous.effective_interval(old) == Some(interval));
            let deadline = if unchanged {
                existing
                    .get(&repository.id)
                    .copied()
                    .or_else(|| now.checked_add(interval))
            } else {
                now.checked_add(interval)
            }?;
            Some((repository.id, deadline))
        })
        .collect()
}

#[cfg(test)]
pub(super) fn due_repository(
    config: &Config,
    deadlines: &HashMap<u64, Instant>,
    now: Instant,
) -> Option<u64> {
    config
        .repositories
        .iter()
        .filter_map(|repository| {
            let deadline = *deadlines.get(&repository.id)?;
            (deadline <= now).then_some((repository.id, deadline))
        })
        .min_by_key(|(_, deadline)| *deadline)
        .map(|(id, _)| id)
}
