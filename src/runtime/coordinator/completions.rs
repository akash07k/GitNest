use super::{
    ErrorSource, Event, HistoryOrigin, HistoryRecord, Instant, Ordering, Receiver, SyncComplete,
    SyncUpdate, Worker,
};

impl Worker {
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
        self.last_status.insert(completed.id, outcome.status);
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
        if let Some(repository) = repository {
            let origin = if automatic {
                HistoryOrigin::Automatic
            } else {
                HistoryOrigin::Manual
            };
            let record = HistoryRecord::from_outcome(repository, origin, &outcome);
            if let Err(error) = self.history.append(&record) {
                let message = format!("saving synchronization history failed: {error:#}");
                log::error!("{message}");
                self.emit(Event::Error {
                    source: ErrorSource::Logging,
                    message,
                });
            }
            self.emit(Event::HistoryAdded(record));
        }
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
}
