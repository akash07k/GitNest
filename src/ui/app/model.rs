use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, VecDeque},
    fmt::Write as _,
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};

use ::windows::Win32::Foundation::HWND;
use wxdragon::{
    event::{MenuEvents, WxEvtHandler},
    prelude::{
        Bitmap, Button, CheckBox, Choice, Dialog, Frame, ListCtrl, Menu, MenuBar, Notebook,
        TaskBarIcon, TextCtrl, Timer,
    },
};

use super::{
    Announcer, BranchPicker, BranchSource, Cancellation, Config, FailureDetail, HistoryRecord,
    Hotkey, Outcome, Runtime, RuntimeEvent, windows,
};

pub(super) const ADD: i32 = 2001;
pub(super) const SYNC_SELECTED: i32 = 2002;
pub(super) const SYNC_ALL: i32 = 2003;
pub(super) const PROPERTIES: i32 = 2004;
pub(super) const REMOVE: i32 = 2005;
pub(super) const PREFERENCES: i32 = 2006;
pub(super) const OPEN_FOLDER: i32 = 2007;
pub(super) const COPY_PATH: i32 = 2008;
pub(super) const HIDE: i32 = 2009;
pub(super) const EXIT: i32 = 2010;
pub(super) const LOGS: i32 = 2011;
pub(super) const ABOUT: i32 = 2012;
pub(super) const RESTORE: i32 = 2013;
pub(super) const PAUSE: i32 = 2014;
pub(super) const COPY_ROWS: i32 = 2015;
pub(super) const CHECK_UPDATES: i32 = 2016;
pub(super) const SYNC_GROUP: i32 = 2017;
pub(super) const RETRY_SELECTED: i32 = 2018;
pub(super) const TRAY_SUMMARY: i32 = 2019;
pub(super) const HISTORY: i32 = 2020;
pub(super) const COPY_DIAGNOSTICS: i32 = 2021;
pub(super) const FIND_REPOSITORIES: i32 = 2022;
pub(super) const IMPORT_REPOSITORIES: i32 = 2023;
pub(super) const EXPORT_REPOSITORIES: i32 = 2024;
pub(super) const COLUMNS: [&str; 7] = [
    "Repository",
    "Group",
    "Status",
    "Branch",
    "Schedule",
    "Last Success",
    "Path",
];

#[derive(Default)]
pub(super) struct DisplayStatus {
    pub(super) status: String,
    pub(super) branch: String,
    pub(super) upstream: String,
    pub(super) push_target: String,
    pub(super) detail: String,
    pub(super) failure: Option<FailureDetail>,
    pub(super) progress_phase: String,
    pub(super) in_progress: bool,
    pub(super) last_attempt: Option<SystemTime>,
    pub(super) last_success: Option<SystemTime>,
    pub(super) next_due: Option<SystemTime>,
}

#[derive(Clone, Copy)]
pub(super) struct Modal {
    pub(super) dialog: Dialog,
    pub(super) message: TextCtrl,
    pub(super) accept: Button,
    pub(super) cancel: Button,
}

pub(super) struct PreparedPreferences {
    pub(super) previous_startup: bool,
    pub(super) candidate: Option<Hotkey>,
}

pub(super) enum SaveKind {
    Configuration,
    Removal,
    Preferences(PreparedPreferences),
}

pub(super) struct PendingRegistration {
    pub(super) operation: Cancellation,
    pub(super) notebook: Notebook,
    pub(super) progress_phase: String,
}

pub(super) struct BulkView {
    pub(super) dialog: Dialog,
    pub(super) list: ListCtrl,
    pub(super) message: TextCtrl,
    pub(super) accept: Button,
    pub(super) cancel: Button,
    pub(super) automatic: Option<CheckBox>,
    pub(super) rows: Vec<Option<gitnest::repository_list::RepositoryEntry>>,
    pub(super) operation: Option<Cancellation>,
    pub(super) status: BulkStatus,
}

impl BulkView {
    pub(super) fn set_status(&mut self, message: &str) {
        message.clone_into(&mut self.status.message);
        self.message.change_value(&self.status.text());
    }

    pub(super) fn add_background_error(&mut self, message: &str) {
        self.status.add_error(message);
        self.message.change_value(&self.status.text());
    }
}

pub(super) struct BulkStatus {
    message: String,
    errors: String,
}

impl BulkStatus {
    pub(super) fn new(message: &str) -> Self {
        Self {
            message: message.to_owned(),
            errors: String::new(),
        }
    }

    fn add_error(&mut self, message: &str) {
        write!(self.errors, "\r\nError: {message}").expect("writing to a String cannot fail");
    }

    fn text(&self) -> String {
        format!("{}{}", self.message, self.errors)
    }
}

pub(super) struct PendingBranches {
    pub(super) operation: Cancellation,
    pub(super) picker: BranchPicker,
    pub(super) source: TextCtrl,
    pub(super) expected: String,
    pub(super) remote: BranchSource,
}

pub(super) struct HistoryView {
    pub(super) list: ListCtrl,
    pub(super) repositories: Choice,
    pub(super) repository_ids: Vec<Option<u64>>,
    pub(super) groups: Choice,
    pub(super) statuses: Choice,
    pub(super) origins: Choice,
    pub(super) details: TextCtrl,
    pub(super) selected: Cell<Option<(u64, u64)>>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum PreviewAction {
    Sync,
    Retry,
}

#[derive(Clone)]
pub(super) struct PendingPreview {
    pub(super) operation: Cancellation,
    pub(super) ids: Vec<u64>,
    pub(super) action: PreviewAction,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum ForegroundState {
    Background,
    Foreground,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum HotkeyChord {
    Exit,
    Other,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum DialogState {
    Closed,
    Open,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum SyncOrigin {
    Automatic,
    Manual,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum SyncAttention {
    Ordinary,
    IncomingBlocked,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum BranchSelectionState {
    Available,
    Missing,
}

#[derive(Clone, Eq, PartialEq)]
pub(super) enum GroupFilter {
    All,
    Ungrouped,
    Named(String),
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum StartupPreference {
    Enabled,
    Disabled,
}

#[derive(Default)]
pub(super) struct PendingSearch {
    deadline: Option<Instant>,
}

#[derive(Default)]
pub(super) struct PendingExit {
    requested: Cell<bool>,
}

impl PendingExit {
    pub(super) fn request(&self, pending_save: Option<&SaveKind>) -> bool {
        if pending_save.is_some() {
            self.requested.set(true);
            false
        } else {
            self.requested.set(false);
            true
        }
    }

    pub(super) fn take_ready(&self, pending_save: Option<&SaveKind>) -> bool {
        if self.requested.get() && pending_save.is_none() {
            self.requested.set(false);
            true
        } else {
            false
        }
    }
}

impl PendingSearch {
    pub(super) fn changed(&mut self, now: Instant, foreground: ForegroundState) {
        self.deadline = (foreground == ForegroundState::Foreground)
            .then(|| now.checked_add(Duration::from_millis(400)))
            .flatten();
    }

    pub(super) fn take_due(&mut self, now: Instant, foreground: ForegroundState) -> bool {
        if foreground == ForegroundState::Background {
            self.deadline = None;
            return false;
        }
        if self.deadline.is_some_and(|deadline| now >= deadline) {
            self.deadline = None;
            true
        } else {
            false
        }
    }
}

impl DisplayStatus {
    pub(super) fn apply(&mut self, outcome: Outcome) {
        self.in_progress = false;
        self.status = outcome.status.to_string();
        self.branch = outcome.branch.unwrap_or_else(|| "Not checked".to_owned());
        self.upstream = outcome.upstream.unwrap_or_else(|| "Not checked".to_owned());
        self.push_target = outcome
            .push_target
            .unwrap_or_else(|| "Not checked".to_owned());
        self.last_attempt = Some(outcome.last_attempt);
        if let Some(success) = outcome.last_success {
            self.last_success = Some(success);
        }
        self.detail = format!(
            "{}\r\nDuration: {:.2} seconds",
            outcome.message,
            outcome.duration.as_secs_f64()
        );
        if let Some(failure) = outcome.failure.as_ref() {
            let _ = write!(
                self.detail,
                "\r\nFailure category: {:?}\r\nSuggested action: {}",
                failure.category, failure.action
            );
        }
        self.failure = outcome.failure;
        self.progress_phase.clear();
    }
}

pub(super) fn is_in_progress(status: Option<&DisplayStatus>) -> bool {
    status.is_some_and(|status| status.in_progress)
}

pub(super) struct ContextList(pub(super) ListCtrl);

impl WxEvtHandler for ContextList {
    /// # Safety
    /// Bind only while the wrapped native list is alive.
    unsafe fn get_event_handler_ptr(&self) -> *mut wxdragon::ffi::wxd_EvtHandler_t {
        // SAFETY: The wrapper delegates to the list's existing lifetime-aware handle.
        unsafe { self.0.get_event_handler_ptr() }
    }
}

impl MenuEvents for ContextList {}

pub(crate) struct Application {
    pub(super) frame: Frame,
    pub(super) config: RefCell<Config>,
    pub(super) root: PathBuf,
    pub(super) runtime: RefCell<Option<Runtime>>,
    pub(super) rows: RefCell<Vec<u64>>,
    pub(super) statuses: RefCell<BTreeMap<u64, DisplayStatus>>,
    pub(super) history: RefCell<Vec<HistoryRecord>>,
    pub(super) history_view: RefCell<Option<HistoryView>>,
    pub(super) list: ListCtrl,
    pub(super) search: TextCtrl,
    pub(super) filter: Choice,
    pub(super) group_filter: Choice,
    pub(super) details: TextCtrl,
    pub(super) add: Button,
    pub(super) sync_all: Button,
    pub(super) sync_group: Button,
    pub(super) retry_selected: Button,
    pub(super) menu: MenuBar,
    pub(super) tray: Option<TaskBarIcon>,
    pub(super) tray_icon: Option<Bitmap>,
    pub(super) tray_menu: RefCell<Option<Menu>>,
    pub(super) hotkey: RefCell<Option<Hotkey>>,
    pub(super) timer: RefCell<Option<Timer<Frame>>>,
    pub(super) dialog_timer: RefCell<Option<Timer<Frame>>>,
    pub(super) modal: Cell<Option<Modal>>,
    pub(super) pending_save: RefCell<Option<SaveKind>>,
    pub(super) pending_registration: RefCell<Option<PendingRegistration>>,
    pub(super) bulk_view: RefCell<Option<BulkView>>,
    pub(super) pending_branches: RefCell<Option<PendingBranches>>,
    pub(super) pending_preview: RefCell<Option<PendingPreview>>,
    pub(super) deferred_dialogs: RefCell<VecDeque<RuntimeEvent>>,
    pub(super) dispatching_dialog: Cell<bool>,
    pub(super) native_modal: Cell<bool>,
    pub(super) dialog_timer_failed: Cell<bool>,
    pub(super) exit_after_dialog: Cell<bool>,
    pub(super) last_focus: Cell<Option<HWND>>,
    pub(super) updating: Cell<bool>,
    pub(super) busy: Cell<bool>,
    pub(super) closing: Cell<bool>,
    pub(super) pending_exit: PendingExit,
    pub(super) startup_registration: Cell<bool>,
    pub(super) shutdown_complete: Cell<bool>,
    pub(super) restore_signal: windows::RestoreSignal,
    pub(super) exit_signal: windows::ExitSignal,
    pub(super) announcer: Option<Announcer>,
    pub(super) announcer_failure_reported: Cell<bool>,
    pub(super) search_due: RefCell<PendingSearch>,
}

#[derive(Clone, Copy)]
pub(crate) enum LaunchMode {
    Window,
    Background,
    UiTest,
}

#[cfg(test)]
mod tests {
    use super::{BulkStatus, PendingExit, SaveKind};

    #[test]
    fn bulk_status_keeps_background_errors_after_progress_and_completion() {
        let mut status = BulkStatus::new("Searching...");
        status.add_error("History could not be saved.");
        status.message = "Searching another folder...".into();
        status.add_error("Another operation failed.");
        status.message = "Search complete.".into();
        assert_eq!(
            status.text(),
            "Search complete.\r\nError: History could not be saved.\r\nError: Another operation failed."
        );
    }

    #[test]
    fn pending_exit_waits_for_configuration_transaction() {
        let exit = PendingExit::default();
        let pending = Some(&SaveKind::Configuration);
        assert!(!exit.request(pending), "a pending save must defer exit");
        assert!(
            !exit.take_ready(pending),
            "the deferred exit must wait for the save"
        );
        assert!(exit.take_ready(None), "the exit resumes after save outcome");
        assert!(!exit.take_ready(None), "the exit request is consumed once");
    }
}
