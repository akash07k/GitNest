use super::{
    Arc, Attempt, BulkReport, Cancellation, Command, Config, Context, ErrorSource, Event, HashSet,
    Instant, NotificationPolicy, Ordering, PathBuf, Phase, RegistrationResult, RemoteBranches,
    Repository, RepositoryEntry, Result, SyncWindow, SystemTime, UpdateResult, Worker, bail,
    changed_deadlines, config, discovery, ensure, logging, thread, updates,
};

#[derive(Clone, Copy)]
enum UpdateAction {
    Check,
    Install,
}

fn check_update(check: impl FnOnce() -> Result<updates::Status>) -> UpdateResult {
    match check() {
        Ok(updates::Status::Available {
            version,
            release_notes,
        }) => UpdateResult::Available {
            version,
            release_notes,
        },
        Ok(updates::Status::Current) => UpdateResult::Current,
        Ok(updates::Status::Unmanaged) => UpdateResult::Unmanaged,
        Err(error) => UpdateResult::Failed(format!("{error:#}")),
    }
}

pub(super) struct NewRepository {
    pub(super) path: PathBuf,
    pub(super) name: String,
    pub(super) attempt: Attempt,
    pub(super) interval_minutes: Option<u64>,
    pub(super) group: Option<String>,
    pub(super) notification_policy: Option<NotificationPolicy>,
    pub(super) inherit_sync_window: bool,
    pub(super) sync_window: Option<SyncWindow>,
}

impl Worker {
    pub(super) fn handle(&mut self, command: Command) -> Result<()> {
        let began = Instant::now();
        match command {
            Command::Sync(ids) => {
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
                for &id in &ids {
                    self.emit(Event::Progress {
                        id,
                        phase: Phase::Queued,
                        automatic: false,
                    });
                }
                for id in ids {
                    if self.stopping.load(Ordering::Acquire) {
                        break;
                    }
                    self.sync(id, Attempt::Manual);
                }
            }
            Command::Preview { .. } | Command::Retry(_) | Command::SyncGroup(_) => {
                bail!("preview, retry, and group synchronization must be queued asynchronously")
            }
            Command::Discover { root, cancellation } => {
                let token = cancellation.combined_with(&self.shutdown);
                let registered: Vec<_> = self
                    .config
                    .repositories
                    .iter()
                    .map(|r| r.path.clone())
                    .collect();
                let events = self.events.clone();
                let operation = cancellation.clone();
                let git = self.git.clone();
                match thread::Builder::new()
                    .name("gitnest-discovery".into())
                    .spawn(move || {
                        let mut last = Instant::now()
                            .checked_sub(std::time::Duration::from_secs(1))
                            .unwrap_or_else(Instant::now);
                        let result = discovery::scan(&root, &registered, &git, &token, |path| {
                            if last.elapsed() >= std::time::Duration::from_millis(250) {
                                let _ = events.send(Event::DiscoveryProgress {
                                    operation: operation.clone(),
                                    path: path.to_path_buf(),
                                });
                                last = Instant::now();
                            }
                        })
                        .map_err(|error| logging::redact(&format!("{error:#}")));
                        let _ = events.send(Event::DiscoveryFinished { operation, result });
                    }) {
                    Ok(job) => self.discovery_jobs.push(job),
                    Err(error) => self.emit(Event::DiscoveryFinished {
                        operation: cancellation,
                        result: Err(format!("starting repository discovery: {error}")),
                    }),
                }
            }
            Command::AddRepositories {
                repositories,
                cancellation,
            } => {
                let token = cancellation.combined_with(&self.shutdown);
                let result = self
                    .register_many(repositories, &token)
                    .map_err(|error| logging::redact(&format!("{error:#}")));
                self.emit(Event::BulkRegistrationFinished {
                    operation: cancellation,
                    result,
                });
            }
            Command::AddExisting {
                path,
                name,
                automatic,
                interval_minutes,
                branch,
                group,
                notification_policy,
                inherit_sync_window,
                sync_window,
                cancellation,
            } => {
                self.registration(cancellation, move |worker, token| {
                    let path = config::resolve_path(&worker.root, &path)?;
                    let attempt = if automatic {
                        Attempt::Automatic
                    } else {
                        Attempt::Manual
                    };
                    let mut next = worker.with_repository(NewRepository {
                        path,
                        name,
                        attempt,
                        interval_minutes,
                        group,
                        notification_policy,
                        inherit_sync_window,
                        sync_window,
                    })?;
                    let repository = next
                        .repositories
                        .last_mut()
                        .context("new repository was not constructed")?;
                    log::info!(
                        "register repository={} status=validating path={}",
                        repository.id,
                        repository.path.display()
                    );
                    repository.path = worker.git.worktree(&repository.path, token)?;
                    if let Some(selected) = branch {
                        ensure!(
                            worker
                                .git
                                .local_branches(&repository.path, token)?
                                .contains(&selected),
                            "selected branch no longer exists; load branches again"
                        );
                        repository.branch = Some(selected);
                    }
                    let id = repository.id;
                    worker.persist_registration(next, token)?;
                    log::info!(
                        "register repository={id} status=added duration_ms={}",
                        began.elapsed().as_millis()
                    );
                    Ok(id)
                });
            }
            Command::Clone {
                url,
                path,
                name,
                automatic,
                interval_minutes,
                branch,
                group,
                notification_policy,
                inherit_sync_window,
                sync_window,
                pin_branch,
                cancellation,
            } => {
                let progress_operation = cancellation.clone();
                self.registration(cancellation, move |worker, token| {
                    let path = config::resolve_path(&worker.root, &path)?;
                    let attempt = if automatic {
                        Attempt::Automatic
                    } else {
                        Attempt::Manual
                    };
                    let mut next = worker.with_repository(NewRepository {
                        path,
                        name,
                        attempt,
                        interval_minutes,
                        group,
                        notification_policy,
                        inherit_sync_window,
                        sync_window,
                    })?;
                    let repository = next.repositories.last_mut().context("new repository was not constructed")?;
                    log::info!("clone repository={} status=started path={}", repository.id, repository.path.display());
                    let events = worker.events.clone();
                    let operation = progress_operation.clone();
                    let git = worker.git.with_progress(move |detail| {
                        let _ = events.send(Event::RegistrationProgress {
                            operation: operation.clone(),
                            detail,
                        });
                    });
                    repository.path = git.clone_repository_branch(&url, &repository.path, branch.as_deref(), token)?;
                    repository.branch = if pin_branch { branch } else { None };
                    let id = repository.id;
                    let path = repository.path.clone();
                    worker.persist_registration(next, token).with_context(|| format!("clone succeeded in {}; registration was not saved; files are preserved, add the existing folder after restoring config.toml access", config::display_path(&path)))?;
                    log::info!("clone repository={id} status=added duration_ms={}", began.elapsed().as_millis());
                    Ok(id)
                });
            }
            Command::ListLocalBranches { path, cancellation } => {
                let token = cancellation.combined_with(&self.shutdown);
                let result = config::resolve_path(&self.root, &path)
                    .and_then(|path| self.git.worktree(&path, &token))
                    .and_then(|path| self.git.local_branches(&path, &token))
                    .map(|branches| RemoteBranches {
                        default: None,
                        branches,
                    })
                    .map_err(|error| logging::redact(&format!("{error:#}")));
                self.emit(Event::Branches {
                    operation: cancellation,
                    result,
                });
            }
            Command::ListRemoteBranches { url, cancellation } => {
                let token = cancellation.combined_with(&self.shutdown);
                let result = self
                    .git
                    .remote_branches(&url, &token)
                    .map_err(|error| logging::redact(&format!("{error:#}")));
                self.emit(Event::Branches {
                    operation: cancellation,
                    result,
                });
            }
            Command::CheckUpdates { automatic } => {
                let attempt = if automatic {
                    Attempt::Automatic
                } else {
                    Attempt::Manual
                };
                self.start_update(UpdateAction::Check, attempt)?;
            }
            Command::InstallUpdate => {
                self.start_update(UpdateAction::Install, Attempt::Manual)?;
            }
            Command::Update(mut next) => {
                ensure!(
                    next.repositories.len() == self.config.repositories.len()
                        && next.repositories.iter().all(|candidate| self
                            .config
                            .repositories
                            .iter()
                            .any(|current| current.id == candidate.id
                                && config::resolve_path(&self.root, &candidate.path)
                                    .ok()
                                    .as_ref()
                                    == Some(&current.path))),
                    "repository list changed; reload properties and retry; use Add/Remove to change registrations"
                );
                for repository in &mut next.repositories {
                    repository.path = config::resolve_path(&self.root, &repository.path)?;
                }
                self.persist(next)?;
                log::info!(
                    "settings status=saved duration_ms={}",
                    began.elapsed().as_millis()
                );
            }
            Command::Remove(ids) => {
                let ids: HashSet<_> = ids.into_iter().collect();
                ensure!(
                    ids.iter().all(|id| {
                        !self.active.contains_key(id) && !self.queued_ids.contains(id)
                    }),
                    "wait for synchronization to finish before removing repositories"
                );
                ensure!(
                    ids.iter().all(|id| self
                        .config
                        .repositories
                        .iter()
                        .any(|repository| repository.id == *id)),
                    "selected repository is no longer registered"
                );
                let mut next = self.config.clone();
                next.repositories
                    .retain(|repository| !ids.contains(&repository.id));
                self.persist(next)?;
                let mut removed: Vec<_> = ids.into_iter().collect();
                removed.sort_unstable();
                log::info!(
                    "remove repositories={removed:?} status=removed-from-configuration duration_ms={}",
                    began.elapsed().as_millis()
                );
            }
        }
        Ok(())
    }

    fn register_many(
        &mut self,
        repositories: Vec<RepositoryEntry>,
        token: &Cancellation,
    ) -> Result<BulkReport> {
        let mut next = self.config.clone();
        let mut report = BulkReport::default();
        for entry in repositories {
            if token.is_cancelled() {
                report.cancelled = true;
                break;
            }
            let original = entry.path.clone();
            let candidate = (|| -> Result<Config> {
                let path = config::resolve_path(&self.root, &entry.path)?;
                ensure!(
                    !next.repositories.iter().any(|existing| existing
                        .path
                        .to_string_lossy()
                        .eq_ignore_ascii_case(&path.to_string_lossy())),
                    "repository folder is already registered"
                );
                let id = next
                    .next_repository_id()
                    .context("repository identity range exhausted")?;
                let mut repository = entry.into_repository(id);
                repository.path = self.git.worktree(&path, token)?;
                if let Some(selected) = &repository.branch {
                    ensure!(
                        self.git
                            .local_branches(&repository.path, token)?
                            .contains(selected),
                        "selected branch no longer exists"
                    );
                }
                let mut candidate = next.clone();
                candidate.repositories.push(repository);
                candidate.last_repository_id = id;
                candidate.validate(&self.root)?;
                Ok(candidate)
            })();
            match candidate {
                Ok(candidate) => {
                    next = candidate;
                    report.added.push(original);
                }
                Err(error) if token.is_cancelled() || Cancellation::cancelled_error(&error) => {
                    report.cancelled = true;
                    break;
                }
                Err(error) => report
                    .skipped
                    .push((original, logging::redact(&format!("{error:#}")))),
            }
        }
        if token.is_cancelled() {
            report.cancelled = true;
        }
        if report.cancelled {
            report.added.clear();
        } else if !report.added.is_empty()
            && let Err(error) = self.persist_registration(next, token)
        {
            if token.is_cancelled() || Cancellation::cancelled_error(&error) {
                report.cancelled = true;
                report.added.clear();
            } else {
                return Err(error);
            }
        }
        Ok(report)
    }

    fn start_update(&self, action: UpdateAction, attempt: Attempt) -> Result<()> {
        let automatic = attempt.is_automatic();
        if self
            .update_active
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            self.emit(Event::Update {
                automatic,
                result: UpdateResult::Busy,
            });
            return Ok(());
        }
        if matches!(action, UpdateAction::Install) {
            self.emit(Event::Update {
                automatic: false,
                result: UpdateResult::Downloading,
            });
        }
        let active = Arc::clone(&self.update_active);
        let events = self.events.clone();
        let result = thread::Builder::new()
            .name("gitnest-updates".into())
            .spawn(move || {
                let result = match action {
                    UpdateAction::Install => match updates::download_and_wait_for_restart() {
                        Ok(version) => UpdateResult::Restarting(version),
                        Err(error) => UpdateResult::Failed(format!("{error:#}")),
                    },
                    UpdateAction::Check => check_update(updates::check),
                };
                active.store(false, Ordering::Release);
                let _ = events.send(Event::Update { automatic, result });
            });
        if let Err(error) = result {
            self.update_active.store(false, Ordering::Release);
            return Err(error.into());
        }
        Ok(())
    }

    pub(super) fn with_repository(&self, new: NewRepository) -> Result<Config> {
        let NewRepository {
            path,
            name,
            attempt,
            interval_minutes,
            group,
            notification_policy,
            inherit_sync_window,
            sync_window,
        } = new;
        let id = self
            .next_id
            .context("repository identity range exhausted")?;
        let mut next = self.config.clone();
        let name = if name.trim().is_empty() {
            path.file_name()
                .and_then(|name| name.to_str())
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .unwrap_or("Repository")
                .to_owned()
        } else {
            name
        };
        next.repositories.push(Repository {
            id,
            name,
            path,
            automatic: attempt.is_automatic(),
            interval_minutes,
            push: true,
            sync_mode: None,
            branch: None,
            group,
            notification_policy,
            inherit_sync_window,
            sync_window,
        });
        next.last_repository_id = id;
        next.validate(&self.root)?;
        Ok(next)
    }

    pub(super) fn persist(&mut self, next: Config) -> Result<()> {
        next.save(&self.root)?;
        self.apply_saved(next);
        Ok(())
    }

    pub(super) fn persist_registration(
        &mut self,
        next: Config,
        token: &Cancellation,
    ) -> Result<()> {
        next.save_with_check(&self.root, || token.claim_registration_commit())?;
        self.apply_saved(next);
        Ok(())
    }

    pub(super) fn registration(
        &mut self,
        operation: Cancellation,
        register: impl FnOnce(&mut Self, &Cancellation) -> Result<u64>,
    ) {
        let token = operation.combined_with(&self.shutdown);
        let result = token.check().and_then(|()| register(self, &token));
        let result = match result {
            Ok(id) => {
                self.emit(Event::Added { id });
                RegistrationResult::Added { id }
            }
            Err(error) if token.is_cancelled() || Cancellation::cancelled_error(&error) => {
                let _ = operation.cancel();
                log::info!("registration status=cancelled; partial clone files are preserved");
                RegistrationResult::Cancelled
            }
            Err(error) => {
                let message = logging::redact(&format!("{error:#}"));
                log::error!("registration status=failed detail={message}");
                RegistrationResult::Failed { message }
            }
        };
        self.emit(Event::RegistrationFinished { operation, result });
    }

    pub(super) fn apply_saved(&mut self, mut next: Config) {
        let removed: Vec<_> = self
            .config
            .repositories
            .iter()
            .filter(|old| {
                !next
                    .repositories
                    .iter()
                    .any(|repository| repository.id == old.id)
            })
            .map(|repository| repository.id)
            .collect();
        let now = Instant::now();
        let next_deadlines =
            changed_deadlines(&self.config, &next, &self.deadlines, now, SystemTime::now());
        self.next_id = next.last_repository_id.checked_add(1);
        next.normalize_repository_groups();
        self.push_policies.replace(&next);
        self.config = next;
        self.successes.retain(|id, _| {
            self.config
                .repositories
                .iter()
                .any(|repository| repository.id == *id)
        });
        self.deadlines = next_deadlines;
        let removed_any = !removed.is_empty();
        self.emit(Event::ConfigChanged(self.config.clone()));
        self.emit_schedules();
        for id in removed {
            self.emit(Event::Schedule { id, next_due: None });
        }
        if removed_any {
            if let Err(error) = self.history.retain_repositories(&self.config.repositories) {
                let message = format!("pruning synchronization history failed: {error:#}");
                log::error!("{message}");
                self.emit(Event::Error {
                    source: ErrorSource::Logging,
                    message,
                });
            }
            self.emit(Event::HistorySnapshot(self.history.records().to_vec()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_check_reports_dns_failure_without_retrying() {
        let calls = std::cell::Cell::new(0);
        let result = check_update(|| {
            calls.set(calls.get() + 1);
            Err(anyhow::anyhow!("DNS resolution failed")).context("checking GitHub Releases")
        });
        assert_eq!(calls.get(), 1);
        assert!(matches!(
            result,
            UpdateResult::Failed(message)
                if message.contains("checking GitHub Releases") && message.contains("DNS resolution failed")
        ));
    }
}
