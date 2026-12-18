//! Native repository list, commands, and modal workflows.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    path::PathBuf,
    rc::Rc,
    time::Instant,
};

use ::windows::Win32::Foundation::HWND;
use anyhow::{Context, Result};
use gitnest::{
    config::NotificationPolicy,
    git::{Cancellation, FailureDetail, Outcome, Status},
    history::HistoryRecord,
};
use wxdragon::{
    event::{EventType, MenuEvents, WxEvtHandler},
    prelude::*,
    timer::Timer,
};

use super::dialogs::{self, AddInput, BranchPicker, BranchSource, RepositoryForm, RepositoryInput};
use crate::{
    config::{Config, Repository},
    runtime::{
        Command, ErrorSource, Event as RuntimeEvent, Phase, RegistrationResult, Runtime,
        UpdateResult,
    },
    windows::{
        self, Hotkey,
        notifications::{Announcer, Priority},
    },
};

mod bindings;
mod bulk_dialog;
mod commands;
mod construction;
mod helpers;
mod history_dialog;
mod list;
mod model;
mod preferences_removal;
mod repository_dialogs;
mod runtime_events;

use helpers::{
    branch_load_message, format_copied_rows, format_time, hotkey_exits, progress_phase,
    should_announce_status, should_show_sync_balloon, startup_mode, tray_summary,
};
use model::{
    ABOUT, ADD, BranchSelectionState, BulkView, CHECK_UPDATES, COLUMNS, COPY_DIAGNOSTICS,
    COPY_PATH, COPY_ROWS, ContextList, DialogState, EXIT, EXPORT_REPOSITORIES, FIND_REPOSITORIES,
    ForegroundState, GroupFilter, HIDE, HISTORY, HistoryView, HotkeyChord, IMPORT_REPOSITORIES,
    LOGS, Modal, OPEN_FOLDER, PAUSE, PREFERENCES, PROPERTIES, PendingBranches, PendingExit,
    PendingPreview, PendingRegistration, PendingSearch, PreparedPreferences, PreviewAction, REMOVE,
    RESTORE, RETRY_SELECTED, SYNC_ALL, SYNC_GROUP, SYNC_SELECTED, SaveKind, StartupPreference,
    SyncAttention, SyncOrigin, TRAY_SUMMARY, is_in_progress,
};
pub(crate) use model::{Application, LaunchMode};
