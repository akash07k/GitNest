use super::{
    ApplyContext, Cancellation, Context, FailureCategory, FailureDetail, FetchPlan, Git, Instant,
    Interrupted, Outcome, Path, PreparedPush, PushPlan, Result, Status, SyncDecision, SyncPolicy,
    SyncPolicyGate, SyncState, SyncWorktree, SystemTime, WorktreeState, bail, config, ensure,
    logging,
};

mod entry;
#[cfg(test)]
mod tests;

impl Git {
    fn failure_detail(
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

    fn sync_inner(
        &self,
        path: &Path,
        policy: &SyncPolicy,
        cancellation: &Cancellation,
        admission: Option<(u64, &SyncPolicyGate)>,
        state: &mut SyncState,
    ) -> Result<(Status, String)> {
        let fetch = match self.inspect_fetch(path, policy, cancellation, state)? {
            SyncDecision::Ready(fetch) => fetch,
            SyncDecision::Finished(status, message) => return Ok((status, message)),
        };
        let prepared =
            match self.prepare_push(path, policy, &fetch, cancellation, &mut state.push_target)? {
                SyncDecision::Ready(prepared) => prepared,
                SyncDecision::Finished(status, message) => {
                    state.failure = Some(FailureCategory::PushDestination);
                    return Ok((status, message));
                }
            };
        self.apply_updates(ApplyContext {
            path,
            policy,
            fetch: &fetch,
            prepared,
            admission,
            cancellation,
            state,
        })
    }

    fn inspect_fetch(
        &self,
        path: &Path,
        policy: &SyncPolicy,
        cancellation: &Cancellation,
        state: &mut SyncState,
    ) -> Result<SyncDecision<FetchPlan>> {
        cancellation.check()?;
        if !path.is_dir() {
            state.failure = Some(FailureCategory::Filesystem);
            return Ok(SyncDecision::Finished(
                Status::Missing,
                format!(
                    "repository folder is missing: {}",
                    config::display_path(path)
                ),
            ));
        }
        self.worktree(path, cancellation)?;
        let branch_output = self.run_strings(
            Some(path),
            &["symbolic-ref", "--quiet", "--short", "HEAD"],
            cancellation,
        )?;
        if !branch_output.status.success() {
            state.failure = Some(FailureCategory::Branch);
            return Ok(SyncDecision::Finished(
                Status::Skipped,
                "detached or unborn HEAD; check out a branch using installed Git".into(),
            ));
        }
        let branch = branch_output.stdout.trim().to_owned();
        state.branch = Some(branch.clone());
        if let Some(selected) = policy.branch.as_deref()
            && selected != branch
        {
            let selected_ref = format!("refs/heads/{selected}");
            let selected_exists = self.run_strings(
                Some(path),
                &["show-ref", "--verify", "--quiet", &selected_ref],
                cancellation,
            )?;
            return match selected_exists.status.code() {
                Some(0) => {
                    state.failure = Some(FailureCategory::Branch);
                    Ok(SyncDecision::Finished(
                        Status::Skipped,
                        format!(
                            "selected branch {selected} is not checked out; switch it using installed Git"
                        ),
                    ))
                }
                Some(1) => {
                    state.failure = Some(FailureCategory::Branch);
                    Ok(SyncDecision::Finished(
                        Status::Skipped,
                        format!("selected branch {selected} no longer exists"),
                    ))
                }
                _ => bail!(
                    "cannot inspect selected branch: {}",
                    logging::redact(&selected_exists.stderr)
                ),
            };
        }
        let worktree = match self.worktree_state(path, cancellation)? {
            WorktreeState::Clean => SyncWorktree::Clean,
            WorktreeState::Dirty if policy.push => SyncWorktree::Dirty,
            WorktreeState::Dirty => {
                state.failure = Some(FailureCategory::DirtyWorktree);
                return Ok(SyncDecision::Finished(
                    Status::Skipped,
                    "tracked, untracked, or submodule changes; commit or clean them using installed Git".into(),
                ));
            }
            WorktreeState::Blocked(reason) => {
                state.failure = Some(FailureCategory::RepositoryState);
                return Ok(SyncDecision::Finished(Status::Skipped, reason));
            }
        };
        let original =
            self.run_strings(Some(path), &["rev-parse", "--verify", "HEAD"], cancellation)?;
        if !original.status.success() {
            state.failure = Some(FailureCategory::RepositoryState);
            return Ok(SyncDecision::Finished(
                Status::Skipped,
                "branch has no commits; initialize it using installed Git outside GitNest".into(),
            ));
        }
        let original = original.stdout.trim().to_owned();
        self.fetch_upstream(path, branch, original, worktree, cancellation, state)
    }

    fn fetch_upstream(
        &self,
        path: &Path,
        branch: String,
        original: String,
        worktree: SyncWorktree,
        cancellation: &Cancellation,
        state: &mut SyncState,
    ) -> Result<SyncDecision<FetchPlan>> {
        let dirty = worktree == SyncWorktree::Dirty;
        let full_upstream = self.run_strings(
            Some(path),
            &["rev-parse", "--symbolic-full-name", "@{upstream}"],
            cancellation,
        )?;
        if !full_upstream.status.success() {
            state.failure = Some(FailureCategory::Upstream);
            return Ok(SyncDecision::Finished(
                Status::Skipped,
                "branch has no valid upstream; configure tracking using installed Git".into(),
            ));
        }
        let upstream = full_upstream.stdout.trim().to_owned();
        state.upstream = Some(upstream.clone());
        let reference = format!("refs/heads/{branch}");
        let tracking = self.checked(
            Some(path),
            &[
                "for-each-ref",
                "--format=%(upstream:remotename)%09%(upstream:remoteref)",
                &reference,
            ],
            cancellation,
        )?;
        let (remote, remote_ref) = tracking
            .trim_end()
            .split_once('\t')
            .context("upstream remote is ambiguous; repair branch tracking using installed Git")?;
        if remote.is_empty() || remote == "." || !remote_ref.starts_with("refs/heads/") {
            state.failure = Some(FailureCategory::Upstream);
            return Ok(SyncDecision::Finished(
                Status::Skipped,
                "upstream must track a branch on a GitHub remote".into(),
            ));
        }
        let urls = self.checked(
            Some(path),
            &["remote", "get-url", "--all", remote],
            cancellation,
        )?;
        let urls: Vec<_> = urls.lines().collect();
        ensure!(
            urls.len() == 1,
            "upstream remote must have exactly one fetch URL; repair remote configuration using installed Git"
        );
        self.validate_remote(urls[0])?;
        self.checked(
            Some(path),
            &[
                "fetch",
                "--progress",
                "--no-tags",
                "--no-recurse-submodules",
                "--",
                remote,
                remote_ref,
            ],
            cancellation,
        )?;
        let target = self
            .checked(
                Some(path),
                &["rev-parse", "--verify", "FETCH_HEAD^{commit}"],
                cancellation,
            )?
            .trim()
            .to_owned();
        let upstream_ahead = original != target
            && !self.ancestor(path, &target, &original, cancellation)?
            && self.ancestor(path, &original, &target, cancellation)?;
        if original != target
            && !upstream_ahead
            && !self.ancestor(path, &target, &original, cancellation)?
        {
            state.failure = Some(FailureCategory::Divergence);
            return Ok(SyncDecision::Finished(
                Status::Skipped,
                "local and upstream histories diverged; reconcile them using installed Git".into(),
            ));
        }
        state.incoming_blocked = dirty && upstream_ahead;
        let intended = if upstream_ahead && !dirty {
            target.clone()
        } else {
            original.clone()
        };
        Ok(SyncDecision::Ready(FetchPlan {
            branch,
            upstream,
            original,
            target,
            remote: remote.to_owned(),
            remote_ref: remote_ref.to_owned(),
            dirty,
            upstream_ahead,
            intended,
        }))
    }

    fn prepare_push(
        &self,
        path: &Path,
        policy: &SyncPolicy,
        fetch: &FetchPlan,
        cancellation: &Cancellation,
        push_description: &mut Option<String>,
    ) -> Result<SyncDecision<PreparedPush>> {
        if !policy.push {
            return Ok(SyncDecision::Ready(PreparedPush {
                plan: None,
                skip: None,
            }));
        }
        let destination = self.push_target(
            path,
            &fetch.branch,
            &fetch.remote,
            &fetch.remote_ref,
            cancellation,
        )?;
        *push_description = Some(format!("{}:{}", destination.remote, destination.reference));
        let pin = self.pinned_remote_args(path, &destination, cancellation)?;
        match self.remote_branch_oid(path, &destination, &pin, cancellation)? {
            Some(oid) => {
                self.ensure_remote_commit(path, &destination, &pin, &oid, cancellation)?;
                if oid != fetch.intended
                    && !self.ancestor(path, &oid, &fetch.intended, cancellation)?
                {
                    if self.ancestor(path, &fetch.intended, &oid, cancellation)? {
                        return Ok(SyncDecision::Ready(PreparedPush {
                            plan: None,
                            skip: Some("push destination is ahead; no push was attempted"),
                        }));
                    }
                    return Ok(SyncDecision::Finished(
                        Status::Skipped,
                        "local and push-destination histories diverged; reconcile them using installed Git".into(),
                    ));
                }
                Ok(SyncDecision::Ready(PreparedPush {
                    plan: Some(PushPlan {
                        destination,
                        pin,
                        expected_oid: oid,
                    }),
                    skip: None,
                }))
            }
            None => Ok(SyncDecision::Ready(PreparedPush {
                plan: None,
                skip: Some("push destination branch is missing; no branch was created"),
            })),
        }
    }

    fn apply_updates(&self, context: ApplyContext<'_>) -> Result<(Status, String)> {
        let ApplyContext {
            path,
            policy,
            fetch,
            prepared,
            admission,
            cancellation,
            state,
        } = context;
        let push_started = &mut state.push_started;
        let prepared_push = prepared.plan;
        let mut push_skip = prepared.skip;
        if !self.branch_unchanged(
            path,
            &fetch.original,
            Some(&fetch.branch),
            Some(&fetch.upstream),
            cancellation,
        )? {
            state.failure = Some(FailureCategory::Branch);
            return Ok((
                Status::Skipped,
                "checked-out branch or upstream changed during fetch; retry when external Git is idle".into(),
            ));
        }
        let mut pulled = false;
        if fetch.upstream_ahead && !fetch.dirty {
            match self.worktree_state(path, cancellation)? {
                WorktreeState::Clean => {}
                WorktreeState::Dirty => {
                    state.failure = Some(FailureCategory::DirtyWorktree);
                    return Ok((
                        Status::Skipped,
                        "worktree changed during fetch; no pull or push was attempted".into(),
                    ));
                }
                WorktreeState::Blocked(reason) => {
                    state.failure = Some(FailureCategory::RepositoryState);
                    return Ok((
                        Status::Skipped,
                        format!("worktree changed during fetch: {reason}"),
                    ));
                }
            }
            self.checked(
                Some(path),
                &[
                    "-c",
                    "merge.autoStash=false",
                    "-c",
                    "merge.ff=only",
                    "merge",
                    "--ff-only",
                    "--no-edit",
                    "--no-autostash",
                    &fetch.target,
                ],
                cancellation,
            )?;
            pulled = true;
        }
        let mut pushed = false;
        if let Some(PushPlan {
            destination,
            pin,
            expected_oid,
        }) = prepared_push
            && expected_oid != fetch.intended
        {
            if !self.branch_unchanged(
                path,
                &fetch.intended,
                Some(&fetch.branch),
                Some(&fetch.upstream),
                cancellation,
            )? {
                state.failure = Some(FailureCategory::Branch);
                return Ok((
                    if pulled {
                        Status::Partial
                    } else {
                        Status::Skipped
                    },
                    "branch or upstream changed before push; no push was attempted".into(),
                ));
            }
            if let WorktreeState::Blocked(reason) = self.worktree_state(path, cancellation)? {
                state.failure = Some(FailureCategory::RepositoryState);
                return Ok((
                    if pulled {
                        Status::Partial
                    } else {
                        Status::Skipped
                    },
                    format!("push skipped: {reason}"),
                ));
            }
            let current_destination = self.push_target(
                path,
                &fetch.branch,
                &fetch.remote,
                &fetch.remote_ref,
                cancellation,
            )?;
            if current_destination != destination {
                state.failure = Some(FailureCategory::PushDestination);
                return Ok((
                    if pulled {
                        Status::Partial
                    } else {
                        Status::Skipped
                    },
                    "push destination changed during synchronization; no push was attempted".into(),
                ));
            }
            match self.remote_branch_oid(path, &destination, &pin, cancellation)? {
                None => {
                    push_skip = Some("push destination branch is missing; no branch was created");
                }
                Some(current_oid) if current_oid == fetch.intended => {}
                Some(current_oid) => {
                    self.ensure_remote_commit(
                        path,
                        &destination,
                        &pin,
                        &current_oid,
                        cancellation,
                    )?;
                    if self.ancestor(path, &current_oid, &fetch.intended, cancellation)? {
                        cancellation.check()?;
                        let refspec = format!("{}:{}", fetch.intended, destination.reference);
                        let lease = push_lease_argument(&destination.reference, &current_oid);
                        let mut push = || {
                            *push_started = true;
                            self.run_pinned(
                                path,
                                &pin,
                                &[
                                    "push",
                                    "--progress",
                                    "--porcelain",
                                    "--no-follow-tags",
                                    "--recurse-submodules=no",
                                    &lease,
                                    "--",
                                    &destination.remote,
                                    &refspec,
                                ],
                                cancellation,
                            )
                        };
                        let output = if let Some((repository_id, policies)) = admission {
                            policies.with_current(repository_id, policy, push)?
                        } else {
                            Some(push()?)
                        };
                        if let Some(output) = output {
                            ensure!(
                                output.status.success(),
                                "{}",
                                logging::redact(&output.stderr)
                            );
                            pushed = true;
                        } else {
                            push_skip =
                                Some("push policy changed during synchronization; no push started");
                            state.failure = Some(FailureCategory::Configuration);
                        }
                    } else {
                        push_skip = Some("push destination changed and is not a fast-forward");
                        state.failure = Some(FailureCategory::PushDestination);
                    }
                }
            }
        }
        if state.incoming_blocked {
            let action = if pushed {
                "committed changes pushed"
            } else {
                "no push completed"
            };
            state.failure = Some(FailureCategory::DirtyWorktree);
            return Ok((
                Status::Partial,
                format!("{action}; incoming changes were not pulled because the worktree is dirty"),
            ));
        }
        if let Some(reason) = push_skip {
            state
                .failure
                .get_or_insert(FailureCategory::PushDestination);
            return Ok((
                if pulled {
                    Status::Partial
                } else {
                    Status::Skipped
                },
                format!(
                    "{}; {reason}",
                    if pulled {
                        "upstream fast-forwarded"
                    } else {
                        "synchronization incomplete"
                    }
                ),
            ));
        }
        Ok(match (pulled, pushed) {
            (true, true) => (
                Status::Updated,
                "fast-forwarded upstream and pushed committed changes".into(),
            ),
            (true, false) => (
                Status::Updated,
                "fast-forwarded to the fetched upstream commit".into(),
            ),
            (false, true) => (
                Status::Updated,
                if fetch.dirty {
                    "pushed committed changes; uncommitted changes remain untouched"
                } else {
                    "pushed committed changes"
                }
                .into(),
            ),
            (false, false) => (
                Status::UpToDate,
                if fetch.dirty {
                    "no committed changes to push; uncommitted changes remain untouched"
                } else {
                    "branch is current or locally ahead; no working files changed"
                }
                .into(),
            ),
        })
    }
}

fn push_lease_argument(reference: &str, expected_oid: &str) -> String {
    format!("--force-with-lease={reference}:{expected_oid}")
}
