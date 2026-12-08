//! Installed Git execution, cancellable process ownership, and conservative fast-forward updates.

use crate::config;
use crate::logging;
use anyhow::{Context, Result, bail, ensure};
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

/// Maximum captured bytes per pipe; readers still drain the remaining bytes.
const OUTPUT_LIMIT: usize = 64 * 1024;
/// Every child, including credential helpers, has a bounded two-minute lifetime.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(120);

/// The user-visible result of a synchronization attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    UpToDate,
    Updated,
    Partial,
    Skipped,
    Failed,
    Missing,
    Cancelled,
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::UpToDate => "Up to date",
            Self::Updated => "Updated",
            Self::Partial => "Partially synced",
            Self::Skipped => "Skipped",
            Self::Failed => "Failed",
            Self::Missing => "Missing folder",
            Self::Cancelled => "Cancelled",
        })
    }
}

/// Session-only result metadata; diagnostics are redacted before reaching the UI.
#[derive(Clone, Debug)]
pub struct Outcome {
    pub status: Status,
    pub message: String,
    pub failure: Option<FailureDetail>,
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub push_target: Option<String>,
    pub incoming_blocked: bool,
    pub last_attempt: SystemTime,
    pub last_success: Option<SystemTime>,
    pub duration: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureCategory {
    Authentication,
    Connectivity,
    Timeout,
    UnknownRemoteOutcome,
    DirtyWorktree,
    Branch,
    Upstream,
    Divergence,
    PushDestination,
    RepositoryState,
    Filesystem,
    Cancelled,
    Configuration,
    Other,
}

impl FailureCategory {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Authentication => "Authentication",
            Self::Connectivity => "Connectivity",
            Self::Timeout => "Timeout",
            Self::UnknownRemoteOutcome => "Remote outcome unknown",
            Self::DirtyWorktree => "Dirty worktree",
            Self::Branch => "Branch",
            Self::Upstream => "Upstream",
            Self::Divergence => "Diverged history",
            Self::PushDestination => "Push destination",
            Self::RepositoryState => "Repository state",
            Self::Filesystem => "Folder access",
            Self::Cancelled => "Cancelled",
            Self::Configuration => "Configuration",
            Self::Other => "Other",
        }
    }

    #[must_use]
    pub const fn action(self) -> &'static str {
        match self {
            Self::Authentication => "Authenticate with installed Git, then retry this repository.",
            Self::Connectivity => "Check connectivity and the remote, then retry.",
            Self::Timeout => "Check connectivity and run the operation with installed Git.",
            Self::UnknownRemoteOutcome => "Check the remote with installed Git before retrying.",
            Self::DirtyWorktree => "Commit or clean local changes, then retry.",
            Self::Branch => "Open the repository and check out the selected branch.",
            Self::Upstream => "Configure a valid upstream branch with installed Git.",
            Self::Divergence => "Reconcile divergent history with installed Git.",
            Self::PushDestination => "Review the configured push destination with installed Git.",
            Self::RepositoryState => "Resolve the interrupted or invalid Git state, then retry.",
            Self::Filesystem => "Restore the repository folder or storage access, then retry.",
            Self::Cancelled => "Retry when the operation should run again.",
            Self::Configuration => "Review Git or GitNest configuration, then retry.",
            Self::Other => "Open logs, review the detail, and retry when the cause is resolved.",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FailureDetail {
    pub category: FailureCategory,
    pub action: String,
    pub technical: String,
}

/// A shared cancellation signal, independent of the worker command queue.
#[derive(Clone, Debug, Default)]
pub struct Cancellation {
    generation: Arc<AtomicU64>,
    checkpoint: u64,
    additional: Vec<(Arc<AtomicU64>, u64)>,
}

/// A registration commits at this terminal generation; subsequent cancellation is too late.
const COMMITTED: u64 = u64::MAX;

impl PartialEq for Cancellation {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.generation, &other.generation) && self.checkpoint == other.checkpoint
    }
}

impl Eq for Cancellation {}

impl Cancellation {
    /// Creates an operation-owned token; clones identify and cancel the same operation.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Requests cancellation, returning false once a registration's persistence commit has begun.
    ///
    /// Cancellation does not affect other operation tokens. A caller must still wait for its
    /// registration completion event, including when cancellation is too late to accept.
    #[must_use]
    pub fn cancel(&self) -> bool {
        let mut generation = self.generation.load(Ordering::Acquire);
        loop {
            let Some(next) = generation.checked_add(1).filter(|next| *next != COMMITTED) else {
                return false;
            };
            match self.generation.compare_exchange_weak(
                generation,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return true,
                Err(current) => generation = current,
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn fresh(&self) -> Self {
        Self {
            generation: Arc::clone(&self.generation),
            checkpoint: self.generation.load(Ordering::Acquire),
            additional: self
                .additional
                .iter()
                .map(|(signal, _)| (Arc::clone(signal), signal.load(Ordering::Acquire)))
                .collect(),
        }
    }

    pub(crate) fn combined_with(&self, other: &Self) -> Self {
        let mut combined = self.clone();
        combined
            .additional
            .push((Arc::clone(&other.generation), other.checkpoint));
        combined.additional.extend(other.additional.iter().cloned());
        combined
    }

    pub(crate) fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            return Err(Interrupted::Cancelled.into());
        }
        Ok(())
    }

    pub(crate) fn claim_registration_commit(&self) -> Result<()> {
        self.check()?;
        self.generation
            .compare_exchange(
                self.checkpoint,
                COMMITTED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .map_err(|_| Interrupted::Cancelled)?;
        Ok(())
    }

    pub(crate) fn commit_started(&self) -> bool {
        self.generation.load(Ordering::Acquire) == COMMITTED
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        let generation = self.generation.load(Ordering::Acquire);
        (generation != self.checkpoint && generation != COMMITTED)
            || self.additional.iter().any(|(signal, checkpoint)| {
                let generation = signal.load(Ordering::Acquire);
                generation != *checkpoint && generation != COMMITTED
            })
    }

    pub(crate) fn cancelled_error(error: &anyhow::Error) -> bool {
        error
            .downcast_ref::<Interrupted>()
            .is_some_and(|error| matches!(error, Interrupted::Cancelled))
    }
}

/// One installed Git executable and its bounded process runner.
#[derive(Clone)]
pub struct Git {
    executable: PathBuf,
    timeout: Duration,
    progress: Option<ProgressObserver>,
    allow_local_remotes: bool,
}

impl fmt::Debug for Git {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Git")
            .field("executable", &self.executable)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

#[derive(Clone)]
struct ProgressObserver {
    callback: Arc<dyn Fn(String) + Send + Sync>,
    last_sent: Arc<Mutex<Option<(String, Instant)>>>,
}

impl ProgressObserver {
    fn new(callback: impl Fn(String) + Send + Sync + 'static) -> Self {
        Self {
            callback: Arc::new(callback),
            last_sent: Arc::new(Mutex::new(None)),
        }
    }

    fn report(&self, detail: String) {
        let now = Instant::now();
        let mut last = self
            .last_sent
            .lock()
            .expect("Git progress throttle lock poisoned");
        let phase = detail.split(':').next().unwrap_or(&detail).to_owned();
        if last.as_ref().is_some_and(|(last_phase, sent)| {
            *last_phase == phase && now.duration_since(*sent) < Duration::from_millis(250)
        }) {
            return;
        }
        *last = Some((phase, now));
        (self.callback)(detail);
    }
}

#[derive(Debug)]
struct Output {
    status: ExitStatus,
    stdout: String,
    stderr: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PushTarget {
    remote: String,
    reference: String,
    url: String,
}

/// Remote branch names and the server-advertised default, when present.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteBranches {
    pub default: Option<String>,
    pub branches: Vec<String>,
}

/// Policy for a sync attempt; an absent branch follows the currently checked-out branch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncPolicy {
    pub pull: bool,
    pub push: bool,
    pub branch: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncPreview {
    pub mode: crate::config::SyncMode,
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub push_target: Option<String>,
    pub incoming_commits: u32,
    pub outgoing_commits: u32,
    pub dirty: bool,
    pub planned_pull: bool,
    pub planned_push: bool,
    pub blocker: Option<String>,
    pub warning: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct SyncPolicyGate {
    policies: Arc<RwLock<HashMap<u64, SyncPolicy>>>,
}

impl SyncPolicyGate {
    pub(crate) fn from_config(config: &config::Config) -> Self {
        let gate = Self::default();
        gate.replace(config);
        gate
    }

    pub(crate) fn replace(&self, config: &config::Config) {
        let next = config
            .repositories
            .iter()
            .map(|repository| {
                let mode = config.effective_sync_mode(repository);
                (
                    repository.id,
                    SyncPolicy {
                        pull: mode.pulls(),
                        push: mode.pushes(),
                        branch: repository.branch.clone(),
                    },
                )
            })
            .collect();
        *self
            .policies
            .write()
            .expect("synchronization policy lock poisoned") = next;
    }

    fn with_current<T>(
        &self,
        repository_id: u64,
        expected: &SyncPolicy,
        operation: impl FnOnce() -> Result<T>,
    ) -> Result<Option<T>> {
        let policies = self
            .policies
            .read()
            .expect("synchronization policy lock poisoned");
        if policies.get(&repository_id) != Some(expected) {
            return Ok(None);
        }
        operation().map(Some)
    }
}

#[derive(Default)]
struct SyncState {
    branch: Option<String>,
    upstream: Option<String>,
    push_target: Option<String>,
    incoming_blocked: bool,
    push_started: bool,
    failure: Option<FailureCategory>,
}

enum SyncDecision<T> {
    Ready(T),
    Finished(Status, String),
}

struct FetchPlan {
    branch: String,
    upstream: String,
    original: String,
    target: String,
    remote: String,
    remote_ref: String,
    dirty: bool,
    upstream_ahead: bool,
    intended: String,
}

struct PushPlan {
    destination: PushTarget,
    pin: Vec<String>,
    expected_oid: String,
}

struct PreparedPush {
    plan: Option<PushPlan>,
    skip: Option<&'static str>,
}

struct FetchContext {
    policy: SyncPolicy,
    branch: String,
    original: String,
    worktree: SyncWorktree,
}

struct ApplyContext<'a> {
    path: &'a Path,
    policy: &'a SyncPolicy,
    fetch: &'a FetchPlan,
    prepared: PreparedPush,
    admission: Option<(u64, &'a SyncPolicyGate)>,
    cancellation: &'a Cancellation,
    state: &'a mut SyncState,
}

enum WorktreeState {
    Clean,
    Dirty,
    Blocked(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SyncWorktree {
    Clean,
    Dirty,
}

#[derive(Debug)]
enum Interrupted {
    Cancelled,
    TimedOut,
}

impl fmt::Display for Interrupted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Cancelled => "operation cancelled; partial clone files are preserved",
            Self::TimedOut => "Git timed out; check connectivity and authenticate using installed Git outside GitNest",
        })
    }
}

impl std::error::Error for Interrupted {}

mod owned_process;
mod process;
mod remote;
mod repository;
mod sync;
#[cfg(test)]
mod tests;

use process::git_path_argument;
pub use process::validate_github_url;
#[cfg(test)]
use process::{drain, execute, parse_progress_record, terminate_tree};
