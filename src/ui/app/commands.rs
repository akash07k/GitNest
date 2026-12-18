use std::{path::PathBuf, rc::Rc};

use ::windows::Win32::Foundation::HWND;
use anyhow::{Context, Result, ensure};
use wxdragon::{
    event::{EventType, WxEvtHandler},
    prelude::{
        Button, ButtonEvents, Clipboard, Dialog, ID_CANCEL, ListItemState, ListNextItemFlag,
        MessageDialog, MessageDialogStyle, Notebook, TextCtrl, WxWidget,
    },
};

use super::{
    ABOUT, ADD, Application, BranchPicker, BranchSource, CHECK_UPDATES, COLUMNS, COPY_DIAGNOSTICS,
    COPY_PATH, COPY_ROWS, Cancellation, Command, Config, EXIT, EXPORT_REPOSITORIES,
    FIND_REPOSITORIES, GroupFilter, HIDE, HISTORY, Hotkey, IMPORT_REPOSITORIES, LOGS, OPEN_FOLDER,
    PAUSE, PREFERENCES, PROPERTIES, PendingBranches, PendingPreview, PendingRegistration,
    PreviewAction, Priority, REMOVE, RESTORE, RETRY_SELECTED, SYNC_ALL, SYNC_GROUP, SYNC_SELECTED,
    SaveKind, StartupPreference, format_copied_rows, startup_mode, windows,
};

impl Application {
    pub(super) fn send(&self, command: Command) {
        if let Err(error) = self.send_result(command) {
            self.report_error(&format!("{error:#}"));
        }
    }

    pub(super) fn send_result(&self, command: Command) -> Result<()> {
        self.runtime
            .borrow()
            .as_ref()
            .context("GitNest is shutting down")
            .and_then(|runtime| runtime.send(command))
    }

    pub(super) fn save_config(&self, config: Config, kind: SaveKind) -> Result<()> {
        ensure!(
            self.pending_save.borrow().is_none(),
            "a configuration save is already pending"
        );
        *self.pending_save.borrow_mut() = Some(kind);
        let apply_startup = self.startup_registration.get()
            && matches!(*self.pending_save.borrow(), Some(SaveKind::Preferences(_)));
        if apply_startup {
            let startup = std::env::current_exe()
                .context("locating the executable")
                .and_then(|path| {
                    windows::set_startup(
                        &path,
                        startup_mode(if config.settings.startup {
                            StartupPreference::Enabled
                        } else {
                            StartupPreference::Disabled
                        }),
                    )
                });
            if let Err(error) = startup {
                anyhow::bail!("{}", self.failed_save(&format!("{error:#}")));
            }
        }
        if let Err(error) = self.send_result(Command::Update(config)) {
            anyhow::bail!("{}", self.failed_save(&format!("{error:#}")));
        }
        if let Some(modal) = self.modal.get() {
            modal.message.change_value("Saving settings...");
            modal.accept.enable(false);
            modal.cancel.enable(false);
        }
        self.announce("Saving settings.", "gitnest.settings", Priority::Ordered);
        Ok(())
    }

    pub(super) fn failed_save(&self, message: &str) -> String {
        let pending = self.pending_save.borrow_mut().take();
        if let Some(SaveKind::Preferences(change)) = pending {
            let hotkey = change.candidate.map(Hotkey::close).transpose();
            let startup = if self.startup_registration.get() {
                std::env::current_exe()
                    .context("locating the executable")
                    .and_then(|path| {
                        windows::set_startup(
                            &path,
                            startup_mode(if change.previous_startup {
                                StartupPreference::Enabled
                            } else {
                                StartupPreference::Disabled
                            }),
                        )
                    })
            } else {
                Ok(())
            };
            let mut message = message.to_owned();
            if let Err(error) = hotkey {
                let detail = format!("\r\nReleasing the candidate hotkey failed: {error:#}");
                message.push_str(&detail);
            }
            if let Err(error) = startup {
                let detail = format!("\r\nRestoring Windows startup settings failed: {error:#}");
                message.push_str(&detail);
            }
            return message;
        }
        message.to_owned()
    }

    pub(super) fn bind_save_close(self: &Rc<Self>, dialog: Dialog, cancel: Button) {
        let weak = Rc::downgrade(self);
        cancel.on_click(move |_| {
            if let Some(app) = weak.upgrade()
                && app.pending_save.borrow().is_none()
            {
                dialog.end_modal(ID_CANCEL);
            }
        });
        let weak = Rc::downgrade(self);
        dialog.bind_internal(EventType::CLOSE_WINDOW, move |event| {
            if event.can_veto() {
                event.veto();
            }
            if let Some(app) = weak.upgrade()
                && app.pending_save.borrow().is_none()
            {
                dialog.end_modal(ID_CANCEL);
            }
        });
    }

    pub(super) fn begin_registration(
        &self,
        operation: Cancellation,
        notebook: Notebook,
        command: Command,
    ) {
        let message = if matches!(command, Command::Clone { .. }) {
            "Cloning repository."
        } else {
            "Checking repository."
        };
        *self.pending_registration.borrow_mut() = Some(PendingRegistration {
            operation,
            notebook,
            progress_phase: String::new(),
        });
        notebook.enable(false);
        if let Err(error) = self.send_result(command) {
            self.pending_registration.borrow_mut().take();
            notebook.enable(true);
            self.report_error(&format!("{error:#}"));
        } else {
            self.announce(message, "gitnest.registration", Priority::Ordered);
        }
    }

    pub(super) fn cancel_registration(&self) {
        let pending = self.pending_registration.borrow();
        if let Some(pending) = pending.as_ref() {
            let accepted = pending.operation.cancel();
            let message = if accepted {
                "Cancelling... Waiting for this operation to stop; partial files are preserved."
            } else {
                "Registration is already being saved. Waiting for its final result."
            };
            if let Some(modal) = self.modal.get() {
                modal.cancel.enable(false);
                modal.message.change_value(message);
            }
            self.announce(message, "gitnest.registration", Priority::Ordered);
        } else if let Some(modal) = self.modal.get() {
            modal.dialog.end_modal(ID_CANCEL);
        }
    }

    pub(super) fn cancel_branch_lookup(&self) {
        if let Some(pending) = self.pending_branches.borrow_mut().take() {
            let _ = pending.operation.cancel();
            if self.pending_registration.borrow().is_none()
                && self.pending_save.borrow().is_none()
                && let Some(modal) = self.modal.get()
            {
                modal.accept.enable(true);
            }
        }
    }

    pub(super) fn load_branches(
        &self,
        picker: BranchPicker,
        source: TextCtrl,
        branch_source: BranchSource,
    ) {
        self.cancel_branch_lookup();
        let expected = source.get_value().trim().to_owned();
        if expected.is_empty() {
            self.report_error(if branch_source == BranchSource::Remote {
                "Enter a GitHub URL before loading branches."
            } else {
                "Choose a repository folder before loading branches."
            });
            return;
        }
        let operation = Cancellation::new();
        let command = if branch_source == BranchSource::Remote {
            Command::ListRemoteBranches {
                url: expected.clone(),
                cancellation: operation.clone(),
            }
        } else {
            Command::ListLocalBranches {
                path: PathBuf::from(&expected),
                cancellation: operation.clone(),
            }
        };
        *self.pending_branches.borrow_mut() = Some(PendingBranches {
            operation,
            picker,
            source,
            expected,
            remote: branch_source,
        });
        if let Err(error) = self.send_result(command) {
            self.pending_branches.borrow_mut().take();
            self.report_error(&format!("{error:#}"));
        } else {
            let message = if branch_source == BranchSource::Remote {
                "Loading remote branches."
            } else {
                "Loading local branches."
            };
            if let Some(modal) = self.modal.get() {
                modal.message.change_value(message);
                modal.accept.enable(false);
            }
            self.announce(message, "gitnest.branches", Priority::Ordered);
        }
    }

    pub(super) fn command(self: &Rc<Self>, id: i32) {
        if self.closing.get() {
            return;
        }
        if (self.modal.get().is_some() || !self.frame.is_enabled()) && !matches!(id, RESTORE) {
            self.restore();
            return;
        }
        if self.pending_save.borrow().is_some() && !matches!(id, RESTORE | EXIT) {
            let message = "Wait for the current configuration change to finish.";
            self.frame.set_status_text(message, 0);
            self.announce(message, "gitnest.settings", Priority::Ordered);
            return;
        }
        if matches!(id, ADD | PROPERTIES | PREFERENCES | REMOVE | HISTORY) {
            self.last_focus
                .set(windows::focused_child(HWND(self.frame.get_handle())));
        }
        match id {
            ADD => self.add_dialog(),
            FIND_REPOSITORIES => self.find_repositories(),
            IMPORT_REPOSITORIES => self.import_repositories(),
            EXPORT_REPOSITORIES => self.export_repositories(),
            SYNC_SELECTED => {
                let selected = self.selected();
                if !selected.is_empty() {
                    self.preview_sync(selected, PreviewAction::Sync);
                }
            }
            RETRY_SELECTED => {
                let selected = self.retry_repository_ids();
                if selected.is_empty() {
                    self.announce(
                        "Select a repository that needs attention before retrying.",
                        "gitnest.sync",
                        Priority::Ordered,
                    );
                } else {
                    self.preview_sync(selected, PreviewAction::Retry);
                }
            }
            SYNC_ALL => {
                let ids = self
                    .config
                    .borrow()
                    .repositories
                    .iter()
                    .map(|repository| repository.id)
                    .collect();
                self.preview_sync(ids, PreviewAction::Sync);
            }
            SYNC_GROUP => {
                if self.group_repository_ids().is_empty() {
                    self.announce(
                        "The selected group has no repositories.",
                        "gitnest.sync",
                        Priority::Ordered,
                    );
                } else {
                    let group = match self.selected_group() {
                        GroupFilter::All => None,
                        GroupFilter::Ungrouped => Some(None),
                        GroupFilter::Named(group) => Some(Some(group)),
                    };
                    if let Some(_group) = group {
                        let ids = self.group_repository_ids();
                        self.preview_sync(ids, PreviewAction::Sync);
                    }
                }
            }
            PROPERTIES => self.properties(),
            REMOVE => self.remove(),
            PREFERENCES => self.preferences(),
            OPEN_FOLDER => {
                if let [id] = self.selected().as_slice() {
                    let path = self
                        .config
                        .borrow()
                        .repositories
                        .iter()
                        .find(|repository| repository.id == *id)
                        .map(|repository| repository.path.clone());
                    if let Some(path) = path
                        && let Err(error) = windows::open_path(&path)
                    {
                        self.report_error(&format!("{error:#}"));
                    }
                }
            }
            COPY_ROWS => {
                let mut index = self.list.get_first_selected_item();
                let mut rows = Vec::new();
                while index >= 0 {
                    rows.push(
                        (0..COLUMNS.len())
                            .map(|column| {
                                // The application has exactly seven wxDragon columns.
                                let column =
                                    i32::try_from(column).expect("fixed UI column index fits i32");
                                self.list.get_item_text(i64::from(index), column)
                            })
                            .collect::<Vec<_>>(),
                    );
                    index = self.list.get_next_item(
                        i64::from(index),
                        ListNextItemFlag::All,
                        ListItemState::Selected,
                    );
                }
                if !rows.is_empty() {
                    if Clipboard::get().set_text(&format_copied_rows(&rows)) {
                        self.announce(
                            &format!("Copied {} repository rows.", rows.len()),
                            "gitnest.clipboard",
                            Priority::Ordered,
                        );
                    } else {
                        self.report_error("Windows clipboard is unavailable.");
                    }
                }
            }
            COPY_DIAGNOSTICS => self.copy_selected_diagnostics(),
            COPY_PATH => {
                let selected = self.selected();
                let text = self
                    .config
                    .borrow()
                    .repositories
                    .iter()
                    .filter(|repository| selected.contains(&repository.id))
                    .map(|repository| super::super::display_path(&repository.path))
                    .collect::<Vec<_>>()
                    .join("\r\n");
                if selected.is_empty() {
                    return;
                }
                if Clipboard::get().set_text(&text) {
                    self.announce(
                        &format!("Copied {} repository paths.", selected.len()),
                        "gitnest.clipboard",
                        Priority::Ordered,
                    );
                } else {
                    self.report_error("Windows clipboard is unavailable.");
                }
            }
            HIDE => self.hide(),
            RESTORE => self.restore(),
            PAUSE => {
                let mut config = self.config.borrow().clone();
                config.settings.automatic = !config.settings.automatic;
                if let Err(error) = self.save_config(config, SaveKind::Configuration) {
                    self.report_error(&format!("{error:#}"));
                }
            }
            LOGS => {
                if let Err(error) = windows::open_path(&self.root.join("logs")) {
                    self.report_error(&format!("{error:#}"));
                }
            }
            HISTORY => {
                self.open_history(self.selected().first().copied());
            }
            CHECK_UPDATES => {
                if let Err(error) = self.send_result(Command::CheckUpdates { automatic: false }) {
                    self.report_error(&format!("{error:#}"));
                } else {
                    self.announce(
                        "Checking for GitNest updates.",
                        "gitnest.update",
                        Priority::Ordered,
                    );
                }
            }
            ABOUT => {
                self.native_modal.set(true);
                MessageDialog::builder(&self.frame,
                    &format!("GitNest {}\r\nAccessible GitHub synchronization for Windows 11.\r\nFast-forward pulls and guarded pushes of existing commits.\r\nAGPL-3.0-only. Uses wxDragon, wxWidgets, and Velopack.", env!("CARGO_PKG_VERSION")),
                    "About GitNest").with_style(MessageDialogStyle::OK | MessageDialogStyle::IconInformation).build().show_modal();
                self.native_modal.set(false);
            }
            EXIT => {
                if self.modal.get().is_some() || self.dispatching_dialog.get() {
                    self.restore();
                    return;
                }
                self.exit_application();
            }
            _ => {}
        }
    }

    pub(super) fn preview_sync(&self, ids: Vec<u64>, action: PreviewAction) {
        if ids.is_empty() {
            self.announce(
                "No repositories are eligible for a sync preview.",
                "gitnest.preview",
                Priority::Ordered,
            );
            return;
        }
        if self.pending_preview.borrow().is_some() {
            self.announce(
                "Wait for the current synchronization preview to finish.",
                "gitnest.preview",
                Priority::Ordered,
            );
            return;
        }
        let operation = Cancellation::new();
        self.pending_preview.replace(Some(PendingPreview {
            operation: operation.clone(),
            ids: ids.clone(),
            action,
        }));
        if let Err(error) = self.send_result(Command::Preview { operation, ids }) {
            self.pending_preview.take();
            self.report_error(&format!("{error:#}"));
        } else {
            self.announce(
                "Preparing synchronization preview.",
                "gitnest.preview",
                Priority::Ordered,
            );
        }
    }
}
