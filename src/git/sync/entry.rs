use super::{
    Cancellation, FailureCategory, Git, Instant, Interrupted, Outcome, Path, Status, SyncPolicy,
    SyncPolicyGate, SyncState, SystemTime, logging,
};

impl Git {
    /// Fetches the configured upstream and updates only a clean, unchanged, fast-forwardable branch.
    #[must_use]
    pub fn synchronize(&self, path: &Path, cancellation: &Cancellation) -> Outcome {
        self.synchronize_with(
            path,
            &SyncPolicy {
                push: false,
                branch: None,
            },
            cancellation,
        )
    }

    /// Synchronizes the selected branch according to the given push policy.
    #[must_use]
    pub fn synchronize_with(
        &self,
        path: &Path,
        policy: &SyncPolicy,
        cancellation: &Cancellation,
    ) -> Outcome {
        self.synchronize_with_admission(path, policy, cancellation, None)
    }

    pub(crate) fn synchronize_managed(
        &self,
        path: &Path,
        repository_id: u64,
        policy: &SyncPolicy,
        policies: &SyncPolicyGate,
        cancellation: &Cancellation,
    ) -> Outcome {
        self.synchronize_with_admission(path, policy, cancellation, Some((repository_id, policies)))
    }

    fn synchronize_with_admission(
        &self,
        path: &Path,
        policy: &SyncPolicy,
        cancellation: &Cancellation,
        admission: Option<(u64, &SyncPolicyGate)>,
    ) -> Outcome {
        let last_attempt = SystemTime::now();
        let began = Instant::now();
        let mut state = SyncState::default();
        let result = self.sync_inner(path, policy, cancellation, admission, &mut state);
        let SyncState {
            branch,
            upstream,
            push_target,
            incoming_blocked,
            push_started,
            failure: failure_category,
        } = state;
        let (status, message) = match result {
            Ok(result) => result,
            Err(error) if push_started => (
                Status::Failed,
                format!(
                    "push outcome may be unknown; check the remote before retrying: {}",
                    logging::redact(&format!("{error:#}"))
                ),
            ),
            Err(error)
                if error
                    .downcast_ref::<Interrupted>()
                    .is_some_and(|error| matches!(error, Interrupted::Cancelled)) =>
            {
                (Status::Cancelled, error.to_string())
            }
            Err(error) => (Status::Failed, logging::redact(&format!("{error:#}"))),
        };
        let last_success =
            matches!(status, Status::Updated | Status::UpToDate).then(SystemTime::now);
        let failure_category = failure_category.or_else(|| {
            (push_started && status == Status::Failed)
                .then_some(FailureCategory::UnknownRemoteOutcome)
        });
        let failure = Self::failure_detail(status, &message, failure_category);
        Outcome {
            status,
            message,
            failure,
            branch,
            upstream,
            push_target,
            incoming_blocked,
            last_attempt,
            last_success,
            duration: began.elapsed(),
        }
    }
}
