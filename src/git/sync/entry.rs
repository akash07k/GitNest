use super::{
    Cancellation, FailureCategory, FailureDetail, Git, Instant, Interrupted, Outcome, Path, Result,
    Status, SyncDecision, SyncPolicy, SyncPolicyGate, SyncState, SystemTime, logging,
};
use crate::config::SyncMode;
use crate::git::SyncPreview;

impl Git {
    pub(super) fn failure_detail(
        status: Status,
        message: &str,
        category: Option<FailureCategory>,
    ) -> Option<FailureDetail> {
        let category = category.or_else(|| match status {
            Status::UpToDate | Status::Updated => None,
            Status::Partial => Some(FailureCategory::DirtyWorktree),
            Status::Skipped => Some(Self::classify_skipped(message)),
            Status::Failed => Some(Self::classify_failure(message)),
            Status::Missing => Some(FailureCategory::Filesystem),
            Status::Cancelled => Some(FailureCategory::Cancelled),
        })?;
        Some(FailureDetail {
            category,
            action: category.action().to_owned(),
            technical: message.to_owned(),
        })
    }

    fn classify_failure(message: &str) -> FailureCategory {
        let message = message.to_ascii_lowercase();
        if message.contains("timed out") {
            FailureCategory::Timeout
        } else if message.contains("authenticate") || message.contains("credential") {
            FailureCategory::Authentication
        } else if message.contains("connect")
            || message.contains("network")
            || message.contains("remote")
        {
            FailureCategory::Connectivity
        } else if message.contains("configuration") || message.contains("config") {
            FailureCategory::Configuration
        } else {
            FailureCategory::Other
        }
    }

    fn classify_skipped(message: &str) -> FailureCategory {
        let message = message.to_ascii_lowercase();
        if message.contains("dirty") || message.contains("worktree changed") {
            FailureCategory::DirtyWorktree
        } else if message.contains("diverged") || message.contains("divergent") {
            FailureCategory::Divergence
        } else if message.contains("push destination") {
            FailureCategory::PushDestination
        } else if message.contains("upstream") {
            FailureCategory::Upstream
        } else if message.contains("branch") || message.contains("head") {
            FailureCategory::Branch
        } else if message.contains("interrupted") || message.contains("operation") {
            FailureCategory::RepositoryState
        } else {
            FailureCategory::Other
        }
    }

    /// Fetches the configured upstream and updates only a clean, unchanged, fast-forwardable branch.
    #[must_use]
    pub fn synchronize(&self, path: &Path, cancellation: &Cancellation) -> Outcome {
        self.synchronize_with(
            path,
            &SyncPolicy {
                pull: true,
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

    /// Inspects one repository for the actions an approved sync would take.
    ///
    /// # Errors
    /// Reports fetch, branch, upstream, push-destination, cancellation, or repository-inspection failures.
    pub fn preview(
        &self,
        path: &Path,
        policy: &SyncPolicy,
        cancellation: &Cancellation,
    ) -> Result<SyncPreview> {
        let mut state = SyncState::default();
        let mode = if policy.pull && policy.push {
            SyncMode::TwoWay
        } else if policy.pull {
            SyncMode::PullOnly
        } else {
            SyncMode::PushOnly
        };
        let fetch = match self.inspect_fetch(path, policy, cancellation, &mut state)? {
            SyncDecision::Ready(fetch) => fetch,
            SyncDecision::Finished(status, message) => {
                return Ok(SyncPreview {
                    mode,
                    branch: state.branch,
                    upstream: state.upstream,
                    push_target: state.push_target,
                    dirty: false,
                    blocker: Some(format!("{status}: {message}")),
                    ..SyncPreview::default()
                });
            }
        };

        let prepared =
            match self.prepare_push(path, policy, &fetch, cancellation, &mut state.push_target)? {
                SyncDecision::Ready(prepared) => prepared,
                SyncDecision::Finished(status, message) => {
                    return Ok(SyncPreview {
                        mode,
                        branch: Some(fetch.branch),
                        upstream: Some(fetch.upstream),
                        push_target: state.push_target,
                        dirty: fetch.dirty,
                        blocker: Some(format!("{status}: {message}")),
                        ..SyncPreview::default()
                    });
                }
            };

        let planned_pull = policy.pull && fetch.upstream_ahead && !fetch.dirty;
        let incoming_commits = if planned_pull {
            self.preview_commit_count(
                path,
                &format!("{}..{}", fetch.original, fetch.target),
                cancellation,
            )
        } else {
            0
        };
        let (planned_push, outgoing_commits) = match &prepared.plan {
            Some(plan) if plan.expected_oid != fetch.intended => {
                let count = self.preview_commit_count(
                    path,
                    &format!("{}..{}", plan.expected_oid, fetch.intended),
                    cancellation,
                );
                (true, count)
            }
            _ => (false, 0),
        };
        let warning = prepared.skip.map(str::to_owned).or_else(|| {
            (fetch.dirty && fetch.upstream_ahead).then(|| {
                "Incoming changes are blocked by dirty worktree; committed local changes may still push.".into()
            })
        });
        let blocker = if policy.pull && fetch.dirty && fetch.upstream_ahead {
            Some("Pull is blocked until the worktree is clean.".to_owned())
        } else {
            None
        };
        Ok(SyncPreview {
            mode,
            branch: Some(fetch.branch),
            upstream: Some(fetch.upstream),
            push_target: state.push_target,
            incoming_commits,
            outgoing_commits,
            dirty: fetch.dirty,
            planned_pull,
            planned_push,
            blocker,
            warning,
        })
    }

    fn preview_commit_count(&self, path: &Path, range: &str, cancellation: &Cancellation) -> u32 {
        let Ok(output) =
            self.run_strings(Some(path), &["rev-list", "--count", range], cancellation)
        else {
            return 0;
        };
        if !output.status.success() {
            return 0;
        }
        output.stdout.trim().parse().unwrap_or(0)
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
