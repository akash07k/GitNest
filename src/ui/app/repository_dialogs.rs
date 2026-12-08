use std::{path::PathBuf, rc::Rc};

use gitnest::config::SyncMode;
use wxdragon::{
    event::{EventType, WxEvtHandler},
    prelude::{
        BoxSizer, ButtonEvents, Dialog, ID_OK, Notebook, Orientation, Panel, Size, SizerFlag,
        TextCtrl, TextCtrlStyle, WxWidget,
    },
};

use super::{
    AddInput, Application, BranchPicker, BranchSource, Cancellation, Command, Modal, Priority,
    RepositoryForm, RepositoryInput, SaveKind, dialogs,
};

impl Application {
    pub(super) fn add_dialog(self: &Rc<Self>) {
        if self.modal.get().is_some() {
            self.restore();
            return;
        }
        let dialog = Dialog::builder(&self.frame, "Add Repository")
            .with_size(600, 650)
            .build();
        let sizer = BoxSizer::builder(Orientation::Vertical).build();
        let notebook = Notebook::builder(&dialog).build();
        let existing_panel = Panel::builder(&notebook).build();
        let existing_layout = BoxSizer::builder(Orientation::Vertical).build();
        let initial = RepositoryInput {
            name: String::new(),
            path: PathBuf::new(),
            group: None,
            automatic: true,
            interval_minutes: None,
        };
        let groups = self.config.borrow().group_names();
        let existing = RepositoryForm::build(existing_panel, existing_layout, &initial, &groups);
        let (existing_branch, load_existing) =
            BranchPicker::build(existing_panel, existing_layout, BranchSource::Local, None);
        let existing_notification = dialogs::notification_policy_choice(
            &existing_panel,
            existing_layout,
            dialogs::NotificationPolicyScope::Repository,
            None,
        );
        let existing_window = dialogs::SyncWindowForm::build(
            &existing_panel,
            existing_layout,
            dialogs::SyncWindowInitial::Repository {
                inherit: true,
                window: None,
            },
        );
        let existing_path = existing.path_control();
        let weak = Rc::downgrade(self);
        let lookup = existing_branch.clone();
        load_existing.on_click(move |_| {
            if let Some(app) = weak.upgrade() {
                app.load_branches(lookup.clone(), existing_path, BranchSource::Local);
            }
        });
        let weak = Rc::downgrade(self);
        let changed_branch = existing_branch.clone();
        existing_path.on_text_changed(move |event| {
            if let Some(app) = weak.upgrade() {
                app.cancel_branch_lookup();
                changed_branch.set_branches(Vec::new(), None, None);
            }
            event.skip(true);
        });
        existing_panel.set_sizer(existing_layout, true);
        notebook.add_page(&existing_panel, "Existing Folder", true, None);
        let clone_panel = Panel::builder(&notebook).build();
        let clone_layout = BoxSizer::builder(Orientation::Vertical).build();
        let url = dialogs::label_field(&clone_panel, clone_layout, "&GitHub URL:", "");
        let cloning = RepositoryForm::build(clone_panel, clone_layout, &initial, &groups);
        let (clone_branch, load_remote) =
            BranchPicker::build(clone_panel, clone_layout, BranchSource::Remote, None);
        let clone_notification = dialogs::notification_policy_choice(
            &clone_panel,
            clone_layout,
            dialogs::NotificationPolicyScope::Repository,
            None,
        );
        let clone_window = dialogs::SyncWindowForm::build(
            &clone_panel,
            clone_layout,
            dialogs::SyncWindowInitial::Repository {
                inherit: true,
                window: None,
            },
        );
        let weak = Rc::downgrade(self);
        let lookup = clone_branch.clone();
        load_remote.on_click(move |_| {
            if let Some(app) = weak.upgrade() {
                app.load_branches(lookup.clone(), url, BranchSource::Remote);
            }
        });
        let weak = Rc::downgrade(self);
        let changed_branch = clone_branch.clone();
        url.on_text_changed(move |_| {
            if let Some(app) = weak.upgrade() {
                app.cancel_branch_lookup();
                changed_branch.set_branches(Vec::new(), None, None);
            }
        });
        clone_panel.set_sizer(clone_layout, true);
        notebook.add_page(&clone_panel, "Clone from GitHub", false, None);
        sizer.add(&notebook, 1, SizerFlag::Expand | SizerFlag::All, 8);
        let note = TextCtrl::builder(&dialog)
            .with_style(TextCtrlStyle::MultiLine | TextCtrlStyle::ReadOnly)
            .with_size(Size::new(-1, 80))
            .build();
        note.set_accessibility_label("Repository operation result");
        sizer.add(&note, 0, SizerFlag::Expand | SizerFlag::All, 8);
        let (accept, cancel) = dialogs::footer(dialog, sizer, "&Add");
        notebook.on_page_changed(move |event| {
            accept.set_label(if event.get_selection() == Some(1) {
                "&Clone"
            } else {
                "&Add"
            });
        });
        let weak = Rc::downgrade(self);
        let submitted_existing = existing.clone();
        accept.on_click(move |_| {
            if let Some(app) = weak.upgrade() {
                let request = if notebook.selection() == 1 {
                    cloning.input().map(|repository| AddInput::Clone {
                        url: url.get_value(),
                        repository,
                    })
                } else {
                    submitted_existing.input().map(AddInput::Existing)
                };
                match request {
                    Ok(AddInput::Existing(input)) => {
                        note.change_value("Validating repository...");
                        accept.enable(false);
                        let (inherit_sync_window, sync_window) =
                            match existing_window.repository_value() {
                                Ok(value) => value,
                                Err(error) => {
                                    note.change_value(&format!("{error:#}"));
                                    app.announce(
                                        &format!("{error:#}"),
                                        "gitnest.error",
                                        Priority::Important,
                                    );
                                    accept.enable(true);
                                    return;
                                }
                            };
                        let operation = Cancellation::new();
                        let command = Command::AddExisting {
                            path: input.path,
                            name: input.name,
                            automatic: input.automatic,
                            interval_minutes: input.interval_minutes,
                            group: input.group,
                            notification_policy: dialogs::selected_notification_policy(
                                existing_notification,
                                dialogs::NotificationPolicyScope::Repository,
                            ),
                            inherit_sync_window,
                            sync_window,
                            branch: existing_branch.selected(),
                            cancellation: operation.clone(),
                        };
                        app.begin_registration(operation, notebook, command);
                    }
                    Ok(AddInput::Clone { url, repository }) => {
                        if let Err(error) = clone_branch.require_selection() {
                            note.change_value(&format!("{error:#}"));
                            app.announce(
                                &format!("{error:#}"),
                                "gitnest.error",
                                Priority::Important,
                            );
                            return;
                        }
                        note.change_value(
                            "Cloning... Cancel stops this operation; partial files are preserved.",
                        );
                        accept.enable(false);
                        let (inherit_sync_window, sync_window) =
                            match clone_window.repository_value() {
                                Ok(value) => value,
                                Err(error) => {
                                    note.change_value(&format!("{error:#}"));
                                    app.announce(
                                        &format!("{error:#}"),
                                        "gitnest.error",
                                        Priority::Important,
                                    );
                                    accept.enable(true);
                                    return;
                                }
                            };
                        let operation = Cancellation::new();
                        let command = Command::Clone {
                            url,
                            path: repository.path,
                            name: repository.name,
                            automatic: repository.automatic,
                            interval_minutes: repository.interval_minutes,
                            group: repository.group,
                            notification_policy: dialogs::selected_notification_policy(
                                clone_notification,
                                dialogs::NotificationPolicyScope::Repository,
                            ),
                            inherit_sync_window,
                            sync_window,
                            branch: clone_branch.selected(),
                            pin_branch: clone_branch.explicitly_selected(),
                            cancellation: operation.clone(),
                        };
                        app.begin_registration(operation, notebook, command);
                    }
                    Err(error) => {
                        note.change_value(&format!("{error:#}"));
                        app.announce(&format!("{error:#}"), "gitnest.error", Priority::Important);
                        if notebook.selection() == 1 {
                            cloning.focus_path();
                        } else {
                            submitted_existing.focus_path();
                        }
                    }
                }
            }
        });
        let weak = Rc::downgrade(self);
        cancel.on_click(move |_| {
            if let Some(app) = weak.upgrade() {
                app.cancel_registration();
            }
        });
        let weak = Rc::downgrade(self);
        dialog.bind_internal(EventType::CLOSE_WINDOW, move |event| {
            if let Some(app) = weak.upgrade() {
                if event.can_veto() {
                    event.veto();
                }
                app.cancel_registration();
            }
        });
        dialog.set_sizer(sizer, true);
        dialog.centre();
        self.modal.set(Some(Modal {
            dialog,
            message: note,
            accept,
            cancel,
        }));
        existing.focus_path();
        let result = dialog.show_modal();
        self.cancel_branch_lookup();
        self.modal.set(None);
        dialog.destroy();
        self.restore();
        if result == ID_OK {
            self.list.set_focus();
        }
    }

    pub(super) fn properties(self: &Rc<Self>) {
        let selected = self.selected();
        let [id] = selected.as_slice() else {
            return;
        };
        let repository = self
            .config
            .borrow()
            .repositories
            .iter()
            .find(|repository| repository.id == *id)
            .cloned();
        let Some(repository) = repository else {
            return;
        };
        let dialog = Dialog::builder(&self.frame, "Repository Properties")
            .with_size(600, 680)
            .build();
        let panel = Panel::builder(&dialog).build();
        let content = BoxSizer::builder(Orientation::Vertical).build();
        let input = RepositoryInput {
            name: repository.name.clone(),
            path: repository.path.clone(),
            group: repository.group.clone(),
            automatic: repository.automatic,
            interval_minutes: repository.interval_minutes,
        };
        let groups = self.config.borrow().group_names();
        let form = RepositoryForm::build(panel, content, &input, &groups);
        form.readonly_path();
        let (branch, load_branches) = BranchPicker::build(
            panel,
            content,
            BranchSource::Local,
            repository.branch.clone(),
        );
        let initial_lookup = branch.clone();
        let branch_source = form.path_control();
        let weak = Rc::downgrade(self);
        let lookup = branch.clone();
        load_branches.on_click(move |_| {
            if let Some(app) = weak.upgrade() {
                app.load_branches(lookup.clone(), branch_source, BranchSource::Local);
            }
        });
        let sync_mode = dialogs::sync_mode_choice(
            &panel,
            content,
            dialogs::SyncModeScope::Repository,
            repository.sync_mode,
        );
        let notification = dialogs::notification_policy_choice(
            &panel,
            content,
            dialogs::NotificationPolicyScope::Repository,
            repository.notification_policy,
        );
        let sync_window = dialogs::SyncWindowForm::build(
            &panel,
            content,
            dialogs::SyncWindowInitial::Repository {
                inherit: repository.inherit_sync_window,
                window: repository.sync_window.as_ref(),
            },
        );
        let state = self.statuses.borrow().get(id).map_or_else(
            || "Not inspected this session".to_owned(),
            |status| {
                format!(
                    "Branch: {}; upstream: {}",
                    if status.branch.is_empty() {
                        "Not checked"
                    } else {
                        &status.branch
                    },
                    if status.upstream.is_empty() {
                        "Not checked"
                    } else {
                        &status.upstream
                    },
                )
            },
        );
        let detected = dialogs::label_field(&panel, content, "&Detected branch/upstream:", &state);
        detected.set_editable(false);
        panel.set_sizer(content, true);
        let sizer = BoxSizer::builder(Orientation::Vertical).build();
        sizer.add(&panel, 1, SizerFlag::Expand, 0);
        let note = TextCtrl::builder(&dialog)
            .with_style(TextCtrlStyle::ReadOnly)
            .build();
        sizer.add(&note, 0, SizerFlag::Expand | SizerFlag::All, 8);
        let (accept, cancel) = dialogs::footer(dialog, sizer, "&Save");
        let weak = Rc::downgrade(self);
        accept.on_click(move |_| {
            if let Some(app) = weak.upgrade() {
                match form.input() {
                    Ok(input) => {
                        let (inherit_sync_window, window) = match sync_window.repository_value() {
                            Ok(value) => value,
                            Err(error) => {
                                note.change_value(&format!("{error:#}"));
                                app.announce(
                                    &format!("{error:#}"),
                                    "gitnest.error",
                                    Priority::Important,
                                );
                                return;
                            }
                        };
                        let mut config = app.config.borrow().clone();
                        if let Some(entry) = config
                            .repositories
                            .iter_mut()
                            .find(|entry| entry.id == repository.id)
                        {
                            entry.name = if input.name.is_empty() {
                                repository.name.clone()
                            } else {
                                input.name
                            };
                            entry.automatic = input.automatic;
                            entry.interval_minutes = input.interval_minutes;
                            entry.group = input.group;
                            entry.notification_policy = dialogs::selected_notification_policy(
                                notification,
                                dialogs::NotificationPolicyScope::Repository,
                            );
                            entry.inherit_sync_window = inherit_sync_window;
                            entry.sync_window = window;
                            entry.sync_mode = dialogs::selected_sync_mode(
                                sync_mode,
                                dialogs::SyncModeScope::Repository,
                            );
                            entry.push = entry.sync_mode.map_or(repository.push, SyncMode::pushes);
                            entry.branch = branch.selected();
                            if let Err(error) = app.save_config(config, SaveKind::Configuration) {
                                app.report_error(&format!("{error:#}"));
                            }
                        }
                    }
                    Err(error) => {
                        note.change_value(&format!("{error:#}"));
                        app.announce(&format!("{error:#}"), "gitnest.error", Priority::Important);
                    }
                }
            }
        });
        self.bind_save_close(dialog, cancel);
        dialog.set_sizer(sizer, true);
        dialog.centre();
        self.modal.set(Some(Modal {
            dialog,
            message: note,
            accept,
            cancel,
        }));
        self.load_branches(initial_lookup, branch_source, BranchSource::Local);
        dialog.show_modal();
        self.cancel_branch_lookup();
        self.modal.set(None);
        dialog.destroy();
        self.restore();
    }
}
