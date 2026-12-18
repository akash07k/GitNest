use super::{
    ErrorSource, Event, HistoryOrigin, HistoryRecord, Instant, Ordering, Receiver, SyncComplete,
    SyncUpdate, SystemTime, Worker, next_automatic_deadline,
};

impl Worker {
    pub(crate) fn drain_completions(&mut self, completed: &Receiver<SyncUpdate>) {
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
                SyncUpdate::PreviewComplete {
                    operation,
                    order,
                    reserved,
                    directories,
                    mut previews,
                    failures,
                } => {
                    for id in reserved {
                        self.previewing.remove(&id);
                    }
                    for directory in directories {
                        self.preview_directories.remove(&directory);
                    }
                    previews.sort_by_key(|preview| {
                        order
                            .iter()
                            .position(|id| *id == preview.id)
                            .unwrap_or(usize::MAX)
                    });
                    for (id, name, message) in failures {
                        self.emit(Event::PreviewFailed {
                            operation: operation.clone(),
                            id,
                            name,
                            message,
                        });
                    }
                    self.emit(Event::PreviewReady {
                        operation,
                        previews,
                    });
                    self.refresh_activity();
                }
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
        let now = Instant::now();
        let system_now = SystemTime::now();
        if let Some(repository) = repository
            && let Some(deadline) =
                next_automatic_deadline(&self.config, repository, now, system_now)
        {
            self.deadlines.insert(completed.id, deadline);
        } else {
            self.deadlines.remove(&completed.id);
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
        let count =
            self.queued.len() + self.active.len() + self.previewing.len() + usize::from(serial);
        self.pending.store(count, Ordering::Release);
        let active = count > 0;
        if self.busy.swap(active, Ordering::AcqRel) != active {
            self.emit(Event::Busy { active });
        }
    }
}
