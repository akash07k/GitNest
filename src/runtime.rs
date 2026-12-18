//! A single command worker with deadline-driven scheduling and transactional configuration updates.

use crate::config::{Config, NotificationPolicy, Repository, SyncWeekday, SyncWindow};
use crate::git::{
    Cancellation, Git, Outcome, RemoteBranches, Status, SyncPolicy, SyncPolicyGate, SyncPreview,
};
use crate::history::{HistoryOrigin, HistoryRecord, HistoryStore};
use crate::{config, discovery, logging, repository_list::RepositoryEntry, updates};
use anyhow::{Context, Result, bail, ensure};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Instant, SystemTime};

mod api;
mod commands;
mod coordinator;
mod scheduling;

pub use api::{
    BulkReport, Command, ErrorSource, Event, Phase, PreviewItem, RegistrationResult, Runtime,
    UpdateResult,
};
#[cfg(test)]
use commands::NewRepository;
#[cfg(test)]
use coordinator::SyncGate;
use coordinator::{Request, Worker};
use scheduling::next_automatic_deadline;
use scheduling::{Attempt, QueueResult, canonical_key, changed_deadlines, deferred_deadline};
#[cfg(test)]
use scheduling::{deadlines, due_repository};

const PROGRESS_QUEUE_CAPACITY: usize = 64 * 8;

#[cfg(test)]
mod tests;
