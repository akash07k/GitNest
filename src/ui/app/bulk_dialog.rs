use std::{path::PathBuf, rc::Rc};

use gitnest::{
    discovery::{CandidateStatus, ScanReport},
    repository_list::{RepositoryEntry, RepositoryList},
    runtime::BulkReport,
};
use wxdragon::{
    event::{EventType, WxEvtHandler},
    prelude::{
        BoxSizer, Button, ButtonEvents, CheckBox, Dialog, DirDialog, FileDialog, FileDialogStyle,
        ID_CANCEL, ID_OK, ListColumnFormat, ListCtrl, ListCtrlStyle, ListItemState,
        ListNextItemFlag, Orientation, Size, SizerFlag, TextCtrl, TextCtrlStyle, WxWidget,
    },
};

use super::{Application, BulkView, Cancellation, Command, Modal, Priority};

impl Application {
    pub(super) fn find_repositories(self: &Rc<Self>) {
        let picker = DirDialog::builder(&self.frame, "Choose a folder to search", "").build();
        if picker.show_modal() == ID_OK
            && let Some(path) = picker.get_path()
        {
            self.open_bulk_dialog(Some(PathBuf::from(path)), None);
        }
    }

    pub(super) fn import_repositories(self: &Rc<Self>) {
        let picker = FileDialog::builder(&self.frame)
            .with_message("Import repository list")
            .with_wildcard("TOML files (*.toml)|*.toml")
            .with_style(FileDialogStyle::Open | FileDialogStyle::FileMustExist)
            .build();
        if picker.show_modal() != ID_OK {
            return;
        }
        if let Some(path) = picker.get_path() {
            match RepositoryList::read(&PathBuf::from(path)) {
                Ok(list) => self.open_bulk_dialog(None, Some(list.repositories)),
                Err(error) => self.report_error(&format!("{error:#}")),
            }
        }
    }

    pub(super) fn export_repositories(&self) {
        let picker = FileDialog::builder(&self.frame)
            .with_message("Export repository list")
            .with_default_file("gitnest-repositories.toml")
            .with_wildcard("TOML files (*.toml)|*.toml")
            .with_style(FileDialogStyle::Save | FileDialogStyle::OverwritePrompt)
            .build();
        if picker.show_modal() != ID_OK {
            return;
        }
        if let Some(path) = picker.get_path() {
            let list = RepositoryList::from_config(&self.config.borrow());
            match list.write(&self.root, &PathBuf::from(path)) {
                Ok(()) => {
                    self.frame.set_status_text("Repository list exported.", 0);
                    self.announce(
                        "Repository list exported.",
                        "gitnest.export",
                        Priority::Ordered,
                    );
                }
                Err(error) => self.report_error(&format!("{error:#}")),
            }
        }
    }

    fn open_bulk_dialog(
        self: &Rc<Self>,
        root: Option<PathBuf>,
        imported: Option<Vec<RepositoryEntry>>,
    ) {
        let importing = imported.is_some();
        let dialog = Dialog::builder(
            &self.frame,
            if importing {
                "Import repositories"
            } else {
                "Find repositories"
            },
        )
        .with_size(820, 600)
        .build();
        let layout = BoxSizer::builder(Orientation::Vertical).build();
        let list = ListCtrl::builder(&dialog)
            .with_style(ListCtrlStyle::Report)
            .build();
        list.set_accessibility_label("Repositories to add");
        for (index, (name, width)) in [("Repository", 180), ("Path", 360), ("Status", 220)]
            .into_iter()
            .enumerate()
        {
            list.insert_column(
                index as i64,
                name,
                ListColumnFormat::Left,
                dialog.from_dip_int(width),
            );
        }
        layout.add(&list, 1, SizerFlag::Expand | SizerFlag::All, 8);
        let buttons = BoxSizer::builder(Orientation::Horizontal).build();
        let select = Button::builder(&dialog)
            .with_label("Select &all available")
            .build();
        let clear = Button::builder(&dialog)
            .with_label("C&lear selection")
            .build();
        buttons.add(&select, 0, SizerFlag::All, 4);
        buttons.add(&clear, 0, SizerFlag::All, 4);
        layout.add_sizer(&buttons, 0, SizerFlag::All, 4);
        let automatic = if importing {
            None
        } else {
            let checkbox = CheckBox::builder(&dialog)
                .with_label("&Automatically synchronize added repositories")
                .build();
            checkbox.set_value(false);
            layout.add(&checkbox, 0, SizerFlag::All, 8);
            Some(checkbox)
        };
        let message = TextCtrl::builder(&dialog)
            .with_style(TextCtrlStyle::MultiLine | TextCtrlStyle::ReadOnly)
            .with_size(Size::new(-1, 100))
            .build();
        message.set_accessibility_label("Repository discovery and import status");
        message.change_value(if importing {
            "Select repositories to import. Saved automatic-sync settings will be restored; enabled repositories can later synchronize or push."
        } else {
            "Searching for repositories..."
        });
        layout.add(&message, 0, SizerFlag::Expand | SizerFlag::All, 8);
        // Standard dialog IDs would close the window before asynchronous work finishes.
        let footer = BoxSizer::builder(Orientation::Horizontal).build();
        let accept = Button::builder(&dialog).with_label("&Add selected").build();
        let cancel = Button::builder(&dialog).with_label("Cancel").build();
        accept.set_default();
        footer.add_stretch_spacer(1);
        footer.add(&accept, 0, SizerFlag::All, 8);
        footer.add(&cancel, 0, SizerFlag::All, 8);
        layout.add_sizer(&footer, 0, SizerFlag::Expand, 0);
        accept.enable(importing);
        let operation = root.as_ref().map(|_| Cancellation::new());
        *self.bulk_view.borrow_mut() = Some(BulkView {
            dialog,
            list,
            message,
            accept,
            cancel,
            automatic,
            rows: Vec::new(),
            operation: operation.clone(),
        });
        self.modal.set(Some(Modal {
            dialog,
            message,
            accept,
            cancel,
        }));
        let weak = Rc::downgrade(self);
        select.on_click(move |_| {
            if let Some(app) = weak.upgrade()
                && let Some(view) = app.bulk_view.borrow().as_ref()
            {
                for (index, entry) in view.rows.iter().enumerate() {
                    if entry.is_some() {
                        view.list.set_item_state(
                            index as i64,
                            ListItemState::Selected,
                            ListItemState::Selected,
                        );
                    }
                }
            }
        });
        clear.on_click(move |_| {
            list.set_item_state(-1, ListItemState::default(), ListItemState::Selected);
        });
        let weak = Rc::downgrade(self);
        accept.on_click(move |_| {
            if let Some(app) = weak.upgrade() {
                app.add_bulk_selection();
            }
        });
        let weak = Rc::downgrade(self);
        cancel.on_click(move |_| {
            if let Some(app) = weak.upgrade() {
                app.cancel_bulk();
            }
        });
        let weak = Rc::downgrade(self);
        dialog.bind_internal(EventType::CLOSE_WINDOW, move |event| {
            if event.can_veto() {
                event.veto();
            }
            if let Some(app) = weak.upgrade() {
                app.cancel_bulk();
            }
        });
        if let Some(entries) = imported {
            let registered = self.config.borrow();
            let rows = entries
                .into_iter()
                .map(|entry| {
                    let path = crate::config::resolve_path(&self.root, &entry.path);
                    let duplicate = path.as_ref().is_ok_and(|path| {
                        registered.repositories.iter().any(|r| {
                            r.path
                                .to_string_lossy()
                                .eq_ignore_ascii_case(&path.to_string_lossy())
                        })
                    });
                    if duplicate {
                        (entry, "Already registered".to_owned(), false)
                    } else if !entry.path.is_dir() {
                        (entry, "Folder missing or inaccessible".to_owned(), false)
                    } else {
                        (entry, "Ready to validate".to_owned(), true)
                    }
                })
                .collect();
            drop(registered);
            self.set_bulk_rows(rows);
        }
        if let (Some(root), Some(cancellation)) = (root, operation)
            && let Err(error) = self.send_result(Command::Discover { root, cancellation })
        {
            self.bulk_error(&format!("{error:#}"));
        }
        dialog.set_sizer(layout, true);
        dialog.centre();
        dialog.show_modal();
        if let Some(view) = self.bulk_view.borrow_mut().take()
            && let Some(operation) = view.operation
        {
            let _ = operation.cancel();
        }
        self.modal.set(None);
        dialog.destroy();
        self.restore();
    }

    fn set_bulk_rows(&self, rows: Vec<(RepositoryEntry, String, bool)>) {
        let mut state = self.bulk_view.borrow_mut();
        let Some(view) = state.as_mut() else { return };
        view.list.delete_all_items();
        view.rows.clear();
        for (index, (entry, status, available)) in rows.into_iter().enumerate() {
            let row = index as i64;
            view.list.insert_item(row, &entry.name, None);
            view.list
                .set_item_text_by_column(row, 1, &super::super::display_path(&entry.path));
            view.list.set_item_text_by_column(row, 2, &status);
            view.rows.push(available.then_some(entry));
        }
    }

    fn add_bulk_selection(&self) {
        let (entries, operation) = {
            let mut state = self.bulk_view.borrow_mut();
            let Some(view) = state.as_mut() else { return };
            if view.operation.is_some() {
                return;
            }
            let mut entries = Vec::new();
            let mut index = view.list.get_first_selected_item();
            while index >= 0 {
                if let Ok(index) = usize::try_from(index)
                    && let Some(Some(entry)) = view.rows.get(index)
                {
                    let mut entry = entry.clone();
                    if let Some(automatic) = view.automatic {
                        entry.automatic = automatic.is_checked();
                    }
                    entries.push(entry);
                }
                index = view.list.get_next_item(
                    i64::from(index),
                    ListNextItemFlag::All,
                    ListItemState::Selected,
                );
            }
            if entries.is_empty() {
                view.message
                    .change_value("Select at least one available repository.");
                return;
            }
            let operation = Cancellation::new();
            view.operation = Some(operation.clone());
            view.accept.enable(false);
            view.message
                .change_value("Validating selected repositories...");
            (entries, operation)
        };
        if let Err(error) = self.send_result(Command::AddRepositories {
            repositories: entries,
            cancellation: operation,
        }) {
            self.bulk_error(&format!("{error:#}"));
        }
    }

    fn cancel_bulk(&self) {
        if let Some(view) = self.bulk_view.borrow().as_ref() {
            if let Some(operation) = &view.operation {
                let message = if operation.cancel() {
                    "Cancelling... waiting for the operation to stop."
                } else {
                    "The registration is being saved; waiting for the result."
                };
                view.cancel.enable(false);
                view.message.change_value(message);
            } else {
                view.dialog.end_modal(ID_CANCEL);
            }
        }
    }

    fn bulk_error(&self, message: &str) {
        if let Some(view) = self.bulk_view.borrow_mut().as_mut() {
            view.operation = None;
            view.cancel.enable(true);
            view.accept.enable(false);
            view.message.change_value(message);
        }
        log::error!("{message}");
        self.announce(message, "gitnest.bulk", Priority::Important);
    }

    pub(super) fn discovery_progress(&self, operation: &Cancellation, path: &std::path::Path) {
        if let Some(view) = self.bulk_view.borrow().as_ref()
            && view.operation.as_ref() == Some(operation)
        {
            view.message
                .change_value(&format!("Searching: {}", super::super::display_path(path)));
        }
    }

    pub(super) fn discovery_finished(
        &self,
        operation: &Cancellation,
        result: std::result::Result<ScanReport, String>,
    ) {
        if !self
            .bulk_view
            .borrow()
            .as_ref()
            .is_some_and(|view| view.operation.as_ref() == Some(operation))
        {
            return;
        }
        let report = match result {
            Ok(report) => report,
            Err(error) => {
                self.bulk_error(&error);
                return;
            }
        };
        let rows = report
            .repositories
            .into_iter()
            .map(|candidate| {
                let (status, available) = match candidate.status {
                    CandidateStatus::Available => ("Available".to_owned(), true),
                    CandidateStatus::AlreadyRegistered => ("Already registered".to_owned(), false),
                    CandidateStatus::Unsupported(reason) => (reason, false),
                };
                (
                    RepositoryEntry::discovered(candidate.path, false),
                    status,
                    available,
                )
            })
            .collect();
        self.set_bulk_rows(rows);
        if let Some(view) = self.bulk_view.borrow_mut().as_mut() {
            view.operation = None;
            view.cancel.enable(true);
            view.accept.enable(true);
            let mut message = if report.cancelled {
                "Search cancelled.".to_owned()
            } else {
                "Search complete. Select repositories to add.".to_owned()
            };
            if !report.issues.is_empty() {
                message.push_str(&format!("\r\n{}", report.issues.join("\r\n")));
            }
            view.message.change_value(&message);
            self.announce(&message, "gitnest.discovery", Priority::Ordered);
        }
    }

    pub(super) fn bulk_finished(
        &self,
        operation: &Cancellation,
        result: std::result::Result<BulkReport, String>,
    ) {
        if !self
            .bulk_view
            .borrow()
            .as_ref()
            .is_some_and(|view| view.operation.as_ref() == Some(operation))
        {
            return;
        }
        let report = match result {
            Ok(report) => report,
            Err(error) => {
                self.bulk_error(&error);
                return;
            }
        };
        let mut message = format!(
            "Added {} repositories; {} skipped or failed.",
            report.added.len(),
            report.skipped.len()
        );
        if report.cancelled {
            message.push_str(" Cancelled before saving; no repositories were added.");
        }
        for (path, reason) in report.skipped {
            message.push_str(&format!(
                "\r\n{}: {reason}",
                super::super::display_path(&path)
            ));
        }
        if let Some(view) = self.bulk_view.borrow_mut().as_mut() {
            view.operation = None;
            view.accept.enable(false);
            view.cancel.set_label("&Close");
            view.cancel.enable(true);
            view.message.change_value(&message);
        }
        self.announce(&message, "gitnest.bulk", Priority::Ordered);
    }
}
