//! A single command worker with deadline-driven scheduling and transactional configuration updates.

use crate::config::{Config, Repository};
use crate::git::{Cancellation, Git, Outcome, RemoteBranches, Status, SyncPolicy, SyncPolicyGate};
use crate::{config, logging, updates};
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

pub use api::{Command, ErrorSource, Event, Phase, RegistrationResult, Runtime, UpdateResult};
#[cfg(test)]
use coordinator::SyncGate;
use coordinator::{Request, Worker};
use scheduling::{Attempt, canonical_key, changed_deadlines};
#[cfg(test)]
use scheduling::{deadlines, due_repository};

const PROGRESS_QUEUE_CAPACITY: usize = 64 * 8;

#[cfg(test)]
mod tests;
