use super::{Command, Event, JobReap, Worker};
use crate::runtime::RegistrationResult;

impl Worker {
    pub(super) fn reap_discovery(&mut self, mode: JobReap) {
        let mut pending = Vec::new();
        for job in self.discovery_jobs.drain(..) {
            if matches!(mode, JobReap::All) || job.is_finished() {
                if job.join().is_err() {
                    log::error!("repository discovery worker panicked");
                }
            } else {
                pending.push(job);
            }
        }
        self.discovery_jobs = pending;
    }

    pub(super) fn reap_previews(&mut self, mode: JobReap) {
        let mut pending = Vec::new();
        for job in self.preview_jobs.drain(..) {
            if matches!(mode, JobReap::All) || job.is_finished() {
                if job.join().is_err() {
                    log::error!("repository preview worker panicked");
                }
            } else {
                pending.push(job);
            }
        }
        self.preview_jobs = pending;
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
        } else if let Command::Discover { cancellation, .. } = command {
            let _ = cancellation.cancel();
            self.emit(Event::DiscoveryFinished {
                operation: cancellation.clone(),
                result: Err("Repository discovery cancelled.".into()),
            });
        } else if let Command::AddRepositories { cancellation, .. } = command {
            let _ = cancellation.cancel();
            self.emit(Event::BulkRegistrationFinished {
                operation: cancellation.clone(),
                result: Ok(super::super::BulkReport {
                    cancelled: true,
                    ..super::super::BulkReport::default()
                }),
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
}
