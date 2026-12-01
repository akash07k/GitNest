use std::{collections::BTreeSet, rc::Rc};

use ::windows::Win32::Foundation::HWND;
use wxdragon::prelude::{
    ID_CANCEL, ID_OK, ID_YES, ListItemState, MessageDialog, MessageDialogStyle, WxWidget,
};

use super::{
    Application, BranchSelectionState, BranchSource, Command, DialogState, EXIT, ErrorSource,
    ForegroundState, HotkeyChord, Instant, Phase, Priority, RegistrationResult, Runtime,
    RuntimeEvent, SaveKind, Status, SuccessAnnouncements, SyncAttention, SyncOrigin, UpdateResult,
    branch_load_message, dialogs, hotkey_exits, progress_phase, should_announce_status, windows,
};

impl Application {
    pub(super) fn report_error(&self, message: &str) {
        log::error!("{message}");
        self.display_error(message);
    }

    pub(super) fn display_error(&self, message: &str) {
        self.announce(message, "gitnest.error", Priority::Important);
        if let Some(modal) = self.modal.get() {
            modal.message.change_value(message);
            if self.pending_save.borrow().is_none() && self.pending_registration.borrow().is_none()
            {
                modal.accept.enable(true);
                modal.cancel.enable(true);
            }
        } else {
            dialogs::error(&self.frame, message);
        }
    }

    pub(super) fn poll(self: &Rc<Self>) {
        if self.closing.get() {
            return;
        }
        if self.restore_signal.requested() {
            self.restore();
        }
        if self.exit_signal.requested() {
            if let Some(modal) = self.modal.get() {
                modal.dialog.end_modal(ID_CANCEL);
            }
            self.exit_application();
            return;
        }
        let hotkey = self.hotkey.borrow().as_ref().and_then(|hotkey| {
            hotkey
                .activated()
                .map(|foreground| (hotkey.matches("Ctrl+Alt+X"), foreground))
        });
        if let Some((exit_chord, foreground)) = hotkey {
            let frame = HWND(self.frame.get_handle());
            let was_foreground =
                isize::try_from(frame.0.addr()).is_ok_and(|address| foreground == address);
            if hotkey_exits(
                if exit_chord {
                    HotkeyChord::Exit
                } else {
                    HotkeyChord::Other
                },
                if was_foreground {
                    ForegroundState::Foreground
                } else {
                    ForegroundState::Background
                },
                if windows::is_foreground(frame) {
                    ForegroundState::Foreground
                } else {
                    ForegroundState::Background
                },
                if self.modal.get().is_some() {
                    DialogState::Open
                } else {
                    DialogState::Closed
                },
            ) {
                self.command(EXIT);
                return;
            }
            self.restore();
        }
        let events = self
            .runtime
            .borrow()
            .as_ref()
            .map_or_default(Runtime::try_events);
        for event in events {
            self.handle_event(event);
        }
        if self
            .pending_exit
            .take_ready(self.pending_save.borrow().as_ref())
        {
            self.exit_application();
            return;
        }
        if self.search_due.borrow_mut().take_due(
            Instant::now(),
            if windows::owns_foreground() {
                ForegroundState::Foreground
            } else {
                ForegroundState::Background
            },
        ) {
            let shown = self.rows.borrow().len();
            let total = self.config.borrow().repositories.len();
            self.announce(
                &format!("{shown} of {total} repositories shown."),
                "gitnest.search",
                Priority::Latest,
            );
        }
    }

    pub(super) fn schedule_search_announcement(&self) {
        self.search_due.borrow_mut().changed(
            Instant::now(),
            if windows::owns_foreground() {
                ForegroundState::Foreground
            } else {
                ForegroundState::Background
            },
        );
    }

    pub(super) fn announce(&self, message: &str, activity: &str, priority: Priority) {
        if self.closing.get() || !windows::owns_foreground() || self.announcer_failed.get() {
            return;
        }
        if let Some(announcer) = &self.announcer {
            let message = message.split_whitespace().collect::<Vec<_>>().join(" ");
            if !message.is_empty()
                && let Err(error) = announcer.announce(&message, activity, priority)
            {
                self.announcer_failed.set(true);
                log::error!("UIA announcements disabled after error: {error:#}");
            }
        }
    }

    pub(super) fn handle_event(&self, event: RuntimeEvent) {
        match event {
            RuntimeEvent::ConfigChanged(config) => {
                let retained: BTreeSet<u64> = config
                    .repositories
                    .iter()
                    .map(|repository| repository.id)
                    .collect();
                self.statuses
                    .borrow_mut()
                    .retain(|id, _| retained.contains(id));
                *self.config.borrow_mut() = config;
                self.refresh();
                let pending = self.pending_save.borrow_mut().take();
                if let Some(kind) = pending {
                    let announcement = match &kind {
                        SaveKind::Removal => "Repositories removed from GitNest.",
                        SaveKind::Preferences(_) => "Preferences saved.",
                        SaveKind::Configuration => "Settings saved.",
                    };
                    self.announce(announcement, "gitnest.settings", Priority::Ordered);
                    if matches!(kind, SaveKind::Removal) {
                        if self.list.get_item_count() > 0 {
                            self.list.set_focus();
                        } else {
                            self.add.set_focus();
                        }
                    }
                    if let SaveKind::Preferences(change) = kind
                        && let Some(candidate) = change.candidate
                        && let Some(old) = self.hotkey.replace(Some(candidate))
                        && let Err(error) = old.close()
                    {
                        log::error!(
                            "settings saved, but the previous hotkey did not close: {error:#}"
                        );
                        if let Some(modal) = self.modal.get() {
                            dialogs::error(
                                &modal.dialog,
                                &format!(
                                    "Settings were saved, but releasing the previous hotkey failed: {error:#}"
                                ),
                            );
                        }
                    }
                    if let Some(modal) = self.modal.get() {
                        modal.dialog.end_modal(ID_OK);
                    }
                }
                self.selection_changed();
            }
            RuntimeEvent::Added { id } => {
                self.search.change_value("");
                self.filter.set_selection(0);
                self.refresh();
                if let Some(index) = self.rows.borrow().iter().position(|row| *row == id) {
                    self.list
                        .set_item_state(-1, ListItemState::default(), ListItemState::Selected);
                    // The row came from the repository list backed by wx ListCtrl's i32 index.
                    let index =
                        i32::try_from(index).expect("visible repository row index fits i32");
                    self.select_row(index);
                }
            }
            RuntimeEvent::Error { source, message } => {
                let message = if source == ErrorSource::Configuration {
                    self.failed_save(&message)
                } else {
                    message
                };
                if source == ErrorSource::Logging {
                    self.display_error(&message);
                } else {
                    self.report_error(&message);
                }
            }
            RuntimeEvent::Busy { active } => {
                self.busy.set(active);
                self.selection_changed();
            }
            RuntimeEvent::Progress {
                id,
                phase,
                automatic,
            } => {
                {
                    let mut statuses = self.statuses.borrow_mut();
                    let status = statuses.entry(id).or_default();
                    status.in_progress = true;
                    status.status = String::from(match phase {
                        Phase::Queued => "Queued",
                        Phase::Syncing => "Syncing",
                    });
                }
                self.refresh();
                if !automatic {
                    let message = match phase {
                        Phase::Queued => {
                            format!("Queued {} for synchronization.", self.repository_name(id))
                        }
                        Phase::Syncing => {
                            format!("Synchronizing {}.", self.repository_name(id))
                        }
                    };
                    self.announce(&message, "gitnest.sync", Priority::Ordered);
                }
            }
            RuntimeEvent::Transfer {
                id,
                detail,
                automatic,
            } => {
                let phase = progress_phase(&detail).to_owned();
                let changed = {
                    let mut statuses = self.statuses.borrow_mut();
                    let status = statuses.entry(id).or_default();
                    let changed = status.progress_phase != phase;
                    status.progress_phase.clone_from(&phase);
                    status.status = detail;
                    changed
                };
                self.refresh();
                if !automatic && changed {
                    self.announce(
                        &format!("{}: {}.", self.repository_name(id), phase),
                        "gitnest.sync",
                        Priority::Ordered,
                    );
                }
            }
            RuntimeEvent::Schedule { id, next_due } => {
                self.statuses.borrow_mut().entry(id).or_default().next_due = next_due;
                self.selection_changed();
            }
            RuntimeEvent::RegistrationFinished { operation, result } => {
                let matches = self
                    .pending_registration
                    .borrow()
                    .as_ref()
                    .is_some_and(|pending| pending.operation == operation);
                if !matches {
                    log::warn!("received completion for a registration without its owning dialog");
                    return;
                }
                let pending = self.pending_registration.borrow_mut().take();
                if let Some(pending) = pending {
                    pending.notebook.enable(true);
                }
                if let Some(modal) = self.modal.get() {
                    match result {
                        RegistrationResult::Added { id } => {
                            self.announce(
                                &format!("{} added.", self.repository_name(id)),
                                "gitnest.registration",
                                Priority::Ordered,
                            );
                            modal.dialog.end_modal(ID_OK);
                        }
                        RegistrationResult::Cancelled => {
                            self.announce(
                                "Repository operation cancelled.",
                                "gitnest.registration",
                                Priority::Ordered,
                            );
                            modal.dialog.end_modal(ID_CANCEL);
                        }
                        RegistrationResult::Failed { message } => self.report_error(&message),
                    }
                }
            }
            RuntimeEvent::RegistrationProgress { operation, detail } => {
                let phase = progress_phase(&detail).to_owned();
                let changed = {
                    let mut pending = self.pending_registration.borrow_mut();
                    let Some(pending) = pending.as_mut() else {
                        return;
                    };
                    if pending.operation != operation {
                        return;
                    }
                    let changed = pending.progress_phase != phase;
                    if changed {
                        pending.progress_phase.clone_from(&phase);
                    }
                    changed
                };
                if let Some(modal) = self.modal.get() {
                    modal.message.change_value(&detail);
                }
                if changed {
                    self.announce(
                        &format!("Repository operation: {phase}."),
                        "gitnest.registration",
                        Priority::Ordered,
                    );
                }
            }
            RuntimeEvent::Branches { operation, result } => {
                let matches = self
                    .pending_branches
                    .borrow()
                    .as_ref()
                    .is_some_and(|pending| pending.operation == operation);
                if !matches {
                    return;
                }
                let Some(pending) = self.pending_branches.borrow_mut().take() else {
                    return;
                };
                if let Some(modal) = self.modal.get() {
                    modal.accept.enable(true);
                }
                if pending.source.get_value().trim() != pending.expected {
                    return;
                }
                match result {
                    Ok(list) => {
                        let selected = if pending.remote == BranchSource::Remote {
                            None
                        } else {
                            pending.picker.selected()
                        };
                        let missing = selected
                            .as_ref()
                            .is_some_and(|name| !list.branches.contains(name));
                        let branch_count = list.branches.len();
                        let message = branch_load_message(
                            branch_count,
                            list.default.as_deref(),
                            pending.remote,
                            if missing {
                                BranchSelectionState::Missing
                            } else {
                                BranchSelectionState::Available
                            },
                        );
                        pending
                            .picker
                            .set_branches(list.branches, selected, list.default);
                        if let Some(modal) = self.modal.get() {
                            modal.message.change_value(&message);
                        }
                        self.announce(&message, "gitnest.branches", Priority::Ordered);
                    }
                    Err(message) => self.report_error(&message),
                }
            }
            RuntimeEvent::Update { automatic, result } => match result {
                UpdateResult::Available(version) if automatic => {
                    self.announce(
                        &format!("GitNest {version} is available."),
                        "gitnest.update",
                        Priority::Ordered,
                    );
                    if !self.tray.as_ref().is_some_and(|tray| {
                        tray.show_balloon(
                            "GitNest update available",
                            &format!("Version {version} is ready to download."),
                            10000,
                            // wxDragon forwards this fixed FFI flag into an i32 balloon-icon field.
                            i32::try_from(wxdragon::ffi::WXD_ICON_INFORMATION)
                                .expect("the wxWidgets information-icon flag fits i32"),
                            None,
                        )
                    }) {
                        log::info!(
                            "update available version={version}; tray notification unavailable"
                        );
                    }
                }
                UpdateResult::Available(version) => {
                    self.announce(
                        &format!("GitNest {version} is available."),
                        "gitnest.update",
                        Priority::Ordered,
                    );
                    let dialog = MessageDialog::builder(
                        &self.frame,
                        &format!("GitNest {version} is available. Download it and restart now?"),
                        "Update GitNest",
                    )
                    .with_style(
                        MessageDialogStyle::YesNo
                            | MessageDialogStyle::NoDefault
                            | MessageDialogStyle::IconQuestion,
                    )
                    .build();
                    dialog.set_yes_no_labels("Download && restart", "Later");
                    if dialog.show_modal() == ID_YES {
                        self.send(Command::InstallUpdate);
                    }
                }
                UpdateResult::Current if !automatic => {
                    self.announce(
                        &format!("GitNest {} is up to date.", env!("CARGO_PKG_VERSION")),
                        "gitnest.update",
                        Priority::Ordered,
                    );
                    MessageDialog::builder(
                        &self.frame,
                        &format!("GitNest {} is up to date.", env!("CARGO_PKG_VERSION")),
                        "Update GitNest",
                    )
                    .with_style(MessageDialogStyle::OK | MessageDialogStyle::IconInformation)
                    .build()
                    .show_modal();
                }
                UpdateResult::Unmanaged if !automatic => {
                    self.announce(
                        "This build cannot self-update.",
                        "gitnest.update",
                        Priority::Ordered,
                    );
                    MessageDialog::builder(
                            &self.frame,
                            "This build is not inside a Velopack install or portable release, so it cannot self-update. Use a GitNest Setup or Velopack Portable release.",
                            "Update GitNest",
                        )
                        .with_style(
                            MessageDialogStyle::OK | MessageDialogStyle::IconInformation,
                        )
                        .build()
                        .show_modal();
                }
                UpdateResult::Downloading => {
                    self.frame.set_status_text("Downloading update...", 0);
                    self.announce(
                        "Downloading GitNest update.",
                        "gitnest.update",
                        Priority::Ordered,
                    );
                }
                UpdateResult::Restarting(version) => {
                    self.announce(
                        &format!("GitNest {version} downloaded. Closing to apply the update."),
                        "gitnest.update",
                        Priority::Important,
                    );
                    self.exit_application();
                }
                UpdateResult::Busy if !automatic => {
                    self.report_error("An update check is already running.");
                }
                UpdateResult::Failed(message) if automatic => {
                    log::warn!("automatic update check failed: {message}");
                    self.announce(
                        &format!("GitNest update check failed: {message}"),
                        "gitnest.update",
                        Priority::Important,
                    );
                }
                UpdateResult::Failed(message) => self.report_error(&message),
                UpdateResult::Current | UpdateResult::Unmanaged | UpdateResult::Busy => {}
            },
            RuntimeEvent::Status {
                id,
                outcome,
                automatic,
            } => {
                if should_announce_status(
                    if automatic {
                        SyncOrigin::Automatic
                    } else {
                        SyncOrigin::Manual
                    },
                    outcome.status,
                    if self.config.borrow().settings.announce_automatic_success {
                        SuccessAnnouncements::Enabled
                    } else {
                        SuccessAnnouncements::Disabled
                    },
                    if outcome.incoming_blocked {
                        SyncAttention::IncomingBlocked
                    } else {
                        SyncAttention::Ordinary
                    },
                ) {
                    self.announce(
                        &format!(
                            "{}: {}. {}",
                            self.repository_name(id),
                            outcome.status,
                            outcome.message
                        ),
                        "gitnest.sync",
                        if matches!(outcome.status, Status::Failed | Status::Missing) {
                            Priority::Important
                        } else {
                            Priority::Ordered
                        },
                    );
                }
                let notify = automatic
                    && (matches!(outcome.status, Status::Failed | Status::Missing)
                        || outcome.incoming_blocked);
                if notify {
                    let name = self
                        .config
                        .borrow()
                        .repositories
                        .iter()
                        .find(|repository| repository.id == id)
                        .map_or_else(
                            || format!("Repository {id}"),
                            |repository| repository.name.clone(),
                        );
                    if !self.tray.as_ref().is_some_and(|tray| {
                        tray.show_balloon(
                            if outcome.incoming_blocked {
                                "GitNest incoming updates blocked"
                            } else {
                                "GitNest synchronization failed"
                            },
                            &format!("{name}: {}", outcome.message),
                            10000,
                            // wxDragon forwards this fixed FFI flag into an i32 balloon-icon field.
                            i32::try_from(wxdragon::ffi::WXD_ICON_ERROR)
                                .expect("the wxWidgets error-icon flag fits its i32 API"),
                            None,
                        )
                    }) {
                        log::error!("Could not show the automatic-failure notification for {name}");
                    }
                }
                self.statuses
                    .borrow_mut()
                    .entry(id)
                    .or_default()
                    .apply(outcome);
                self.refresh();
            }
        }
    }

    pub(super) fn repository_name(&self, id: u64) -> String {
        self.config
            .borrow()
            .repositories
            .iter()
            .find(|repository| repository.id == id)
            .map_or_else(
                || format!("Repository {id}"),
                |repository| repository.name.clone(),
            )
    }
}
