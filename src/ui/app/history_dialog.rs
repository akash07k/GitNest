use std::rc::Rc;
use std::time::{Duration, SystemTime};

use wxdragon::{
    event::{EventType, WxEvtHandler},
    prelude::{
        BoxSizer, ButtonEvents, Choice, Dialog, ID_CANCEL, ListColumnFormat, ListCtrl,
        ListCtrlStyle, Orientation, Size, SizerFlag, TextCtrl, TextCtrlStyle, WxWidget,
    },
};

use super::{Application, HistoryView, Priority};
use gitnest::history::HistoryRecord;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Announcement {
    Speak,
    Silent,
}

impl Application {
    pub(super) fn open_history(self: &Rc<Self>, repository_id: Option<u64>) {
        if self.modal.get().is_some() {
            self.restore();
            return;
        }
        let dialog = Dialog::builder(&self.frame, "Synchronization History")
            .with_size(980, 680)
            .build();
        let layout = BoxSizer::builder(Orientation::Vertical).build();
        let filters = BoxSizer::builder(Orientation::Horizontal).build();

        let repositories = Choice::builder(&dialog).build();
        repositories.append("All repositories");
        let mut repository_ids = vec![None];
        let mut configured: Vec<_> = self
            .config
            .borrow()
            .repositories
            .iter()
            .map(|repository| (repository.name.clone(), repository.id))
            .collect();
        configured.sort_by_key(|(name, _)| name.to_lowercase());
        for (name, id) in configured {
            repositories.append(&name);
            repository_ids.push(Some(id));
        }
        let repository_selection = repository_id.and_then(|id| {
            repository_ids
                .iter()
                .position(|candidate| *candidate == Some(id))
        });
        repositories.set_selection(
            u32::try_from(repository_selection.unwrap_or(0))
                .expect("history repository choice index fits u32"),
        );
        repositories.set_accessibility_label("History repository filter");
        filters.add(&repositories, 1, SizerFlag::All, 8);

        let groups = choice(dialog, "History group filter", &["All groups", "Ungrouped"]);
        let group_names = self
            .history
            .borrow()
            .iter()
            .filter_map(|record| record.group.clone())
            .collect::<std::collections::BTreeSet<_>>();
        for group in group_names {
            groups.append(&group);
        }
        filters.add(&groups, 1, SizerFlag::All, 8);

        let statuses = choice(
            dialog,
            "History status filter",
            &[
                "All statuses",
                "Needs attention",
                "Up to date",
                "Updated",
                "Failed",
                "Missing folder",
                "Partially synced",
                "Skipped",
                "Cancelled",
            ],
        );
        filters.add(&statuses, 1, SizerFlag::All, 8);

        let origins = choice(
            dialog,
            "History origin filter",
            &["All origins", "Manual", "Automatic"],
        );
        filters.add(&origins, 1, SizerFlag::All, 8);
        layout.add_sizer(&filters, 0, SizerFlag::Expand, 0);

        let list = ListCtrl::builder(&dialog)
            .with_style(ListCtrlStyle::Report)
            .build();
        list.set_accessibility_label("Synchronization history records");
        for (column, (label, width)) in [
            ("Time", 180),
            ("Repository", 180),
            ("Group", 110),
            ("Status", 130),
            ("Origin", 100),
            ("Duration", 90),
            ("Branch", 110),
        ]
        .into_iter()
        .enumerate()
        {
            list.insert_column(
                i64::try_from(column).expect("history column index fits i64"),
                label,
                ListColumnFormat::Left,
                dialog.from_dip_int(width),
            );
        }
        layout.add(&list, 1, SizerFlag::Expand | SizerFlag::All, 8);
        let details = TextCtrl::builder(&dialog)
            .with_style(TextCtrlStyle::MultiLine | TextCtrlStyle::ReadOnly)
            .with_size(Size::new(-1, dialog.from_dip_int(150)))
            .build();
        details.set_accessibility_label("Selected history record details");
        layout.add(&details, 0, SizerFlag::Expand | SizerFlag::All, 8);
        let (copy, close) = crate::ui::dialogs::footer(dialog, layout, "Copy &diagnostics");
        close.set_label("&Close");
        dialog.set_sizer(layout, true);
        dialog.centre();

        self.history_view.replace(Some(HistoryView {
            list,
            repositories,
            repository_ids,
            groups,
            statuses,
            origins,
            details,
            selected: std::cell::Cell::new(None),
        }));
        self.modal.set(Some(super::Modal {
            dialog,
            message: details,
            accept: copy,
            cancel: close,
        }));

        let weak = Rc::downgrade(self);
        repositories.on_selection_changed(move |_| {
            if let Some(app) = weak.upgrade() {
                app.refresh_history_dialog(Announcement::Speak);
            }
        });
        let weak = Rc::downgrade(self);
        groups.on_selection_changed(move |_| {
            if let Some(app) = weak.upgrade() {
                app.refresh_history_dialog(Announcement::Speak);
            }
        });
        let weak = Rc::downgrade(self);
        statuses.on_selection_changed(move |_| {
            if let Some(app) = weak.upgrade() {
                app.refresh_history_dialog(Announcement::Speak);
            }
        });
        let weak = Rc::downgrade(self);
        origins.on_selection_changed(move |_| {
            if let Some(app) = weak.upgrade() {
                app.refresh_history_dialog(Announcement::Speak);
            }
        });
        let weak = Rc::downgrade(self);
        list.bind_internal(EventType::LIST_ITEM_SELECTED, move |_| {
            if let Some(app) = weak.upgrade() {
                app.refresh_history_details(Announcement::Speak);
            }
        });
        let weak = Rc::downgrade(self);
        copy.on_click(move |_| {
            if let Some(app) = weak.upgrade() {
                app.copy_history_diagnostics();
            }
        });
        close.on_click(move |_| {
            dialog.end_modal(ID_CANCEL);
        });
        let weak = Rc::downgrade(self);
        dialog.bind_internal(EventType::CLOSE_WINDOW, move |event| {
            if event.can_veto() {
                event.veto();
            }
            if let Some(app) = weak.upgrade() {
                dialog.end_modal(ID_CANCEL);
                app.announce(
                    "Synchronization history closed.",
                    "gitnest.history",
                    Priority::Ordered,
                );
            }
        });

        self.refresh_history_dialog(Announcement::Speak);
        dialog.show_modal();
        self.history_view.borrow_mut().take();
        self.modal.set(None);
        dialog.destroy();
        self.restore();
    }

    pub(super) fn refresh_history_dialog(&self, announcement: Announcement) {
        let records = self.filtered_history();
        let view_guard = self.history_view.borrow();
        let Some(view) = view_guard.as_ref() else {
            return;
        };
        view.list.delete_all_items();
        for (row, record) in records.iter().enumerate() {
            let row = i64::try_from(row).expect("history row index fits i64");
            let values = [
                history_time(record.attempted_at),
                record.repository_name.clone(),
                record.group.clone().unwrap_or_else(|| "Ungrouped".into()),
                record.status.clone(),
                if record.automatic {
                    "Automatic"
                } else {
                    "Manual"
                }
                .into(),
                format!("{} ms", record.duration_ms),
                record.branch.clone().unwrap_or_default(),
            ];
            view.list.insert_item(row, &values[0], None);
            for (column, value) in values.iter().enumerate().skip(1) {
                view.list.set_item_text_by_column(
                    row,
                    i32::try_from(column).expect("history column index fits i32"),
                    value,
                );
            }
        }
        let selected_index = view.selected.get().and_then(|selected| {
            records
                .iter()
                .position(|record| (record.repository_id, record.attempted_at) == selected)
        });
        if !records.is_empty() {
            let row = i64::try_from(selected_index.unwrap_or(0))
                .expect("history selection index fits i64");
            view.list.set_item_state(
                row,
                wxdragon::prelude::ListItemState::Selected
                    | wxdragon::prelude::ListItemState::Focused,
                wxdragon::prelude::ListItemState::Selected
                    | wxdragon::prelude::ListItemState::Focused,
            );
        }
        self.refresh_history_details(Announcement::Silent);
        if announcement == Announcement::Speak {
            self.announce(
                &format!("{} history records shown.", records.len()),
                "gitnest.history",
                Priority::Latest,
            );
        }
    }

    fn filtered_history(&self) -> Vec<HistoryRecord> {
        let view_guard = self.history_view.borrow();
        let Some(view) = view_guard.as_ref() else {
            return Vec::new();
        };
        let repository = view.repositories.get_selection().and_then(|index| {
            view.repository_ids
                .get(usize::try_from(index).ok()?)
                .copied()
                .flatten()
        });
        let group = view.groups.get_string_selection();
        let status = view.statuses.get_string_selection();
        let origin = view.origins.get_string_selection();
        let mut records: Vec<_> = self
            .history
            .borrow()
            .iter()
            .filter(|record| {
                repository.is_none_or(|id| record.repository_id == id)
                    && group.as_deref().is_none_or(|group| {
                        group == "All groups"
                            || (group == "Ungrouped" && record.group.is_none())
                            || record.group.as_deref() == Some(group)
                    })
                    && status.as_deref().is_none_or(|status| {
                        status == "All statuses"
                            || (status == "Needs attention"
                                && matches!(
                                    record.status.as_str(),
                                    "Failed" | "Missing folder" | "Partially synced" | "Skipped"
                                ))
                            || record.status == status
                    })
                    && origin.as_deref().is_none_or(|origin| {
                        origin == "All origins"
                            || (origin == "Automatic" && record.automatic)
                            || (origin == "Manual" && !record.automatic)
                    })
            })
            .cloned()
            .collect();
        records.sort_by_key(|record| std::cmp::Reverse(record.attempted_at));
        records
    }

    fn refresh_history_details(&self, announcement: Announcement) {
        let view_guard = self.history_view.borrow();
        let Some(view) = view_guard.as_ref() else {
            return;
        };
        let records = self.filtered_history();
        let selected = view.list.get_first_selected_item();
        let detail = usize::try_from(selected)
            .ok()
            .and_then(|index| records.get(index))
            .map_or_else(|| "No history record selected.".to_owned(), history_details);
        if let Some(record) = records.get(usize::try_from(selected).unwrap_or(records.len())) {
            view.selected
                .set(Some((record.repository_id, record.attempted_at)));
        }
        view.details.change_value(&detail);
        if announcement == Announcement::Speak && selected >= 0 {
            self.announce(
                "Synchronization history details updated.",
                "gitnest.history",
                Priority::Ordered,
            );
        }
    }

    fn copy_history_diagnostics(&self) {
        let view_guard = self.history_view.borrow();
        let Some(view) = view_guard.as_ref() else {
            return;
        };
        let records = self.filtered_history();
        let Some(record) = usize::try_from(view.list.get_first_selected_item())
            .ok()
            .and_then(|index| records.get(index))
        else {
            self.announce(
                "Select a history record before copying diagnostics.",
                "gitnest.history",
                Priority::Ordered,
            );
            return;
        };
        if wxdragon::prelude::Clipboard::get().set_text(&history_details(record)) {
            self.announce(
                "Copied synchronization diagnostics.",
                "gitnest.clipboard",
                Priority::Ordered,
            );
        } else {
            self.report_error("Windows clipboard is unavailable.");
        }
    }

    pub(super) fn copy_selected_diagnostics(&self) {
        let selected = self.selected();
        let [id] = selected.as_slice() else {
            self.announce(
                "Select one repository before copying diagnostics.",
                "gitnest.clipboard",
                Priority::Ordered,
            );
            return;
        };
        let record = self
            .history
            .borrow()
            .iter()
            .rev()
            .find(|record| record.repository_id == *id)
            .cloned();
        let Some(record) = record else {
            self.announce(
                "No synchronization history is available for this repository.",
                "gitnest.history",
                Priority::Ordered,
            );
            return;
        };
        if wxdragon::prelude::Clipboard::get().set_text(&history_details(&record)) {
            self.announce(
                "Copied synchronization diagnostics.",
                "gitnest.clipboard",
                Priority::Ordered,
            );
        } else {
            self.report_error("Windows clipboard is unavailable.");
        }
    }
}

fn choice(dialog: Dialog, label: &str, values: &[&str]) -> Choice {
    let choice = Choice::builder(&dialog).build();
    for value in values {
        choice.append(value);
    }
    choice.set_selection(0);
    choice.set_accessibility_label(label);
    choice
}

fn history_time(seconds: u64) -> String {
    SystemTime::UNIX_EPOCH
        .checked_add(Duration::from_secs(seconds))
        .map_or_else(|| "Unknown".into(), super::format_time)
}

fn history_details(record: &HistoryRecord) -> String {
    let mut lines = vec![
        format!("Time: {}", history_time(record.attempted_at)),
        format!("Repository: {}", record.repository_name),
        format!("Group: {}", record.group.as_deref().unwrap_or("Ungrouped")),
        format!("Status: {}", record.status),
        format!(
            "Origin: {}",
            if record.automatic {
                "Automatic"
            } else {
                "Manual"
            }
        ),
        format!("Duration: {} ms", record.duration_ms),
    ];
    if let Some(branch) = &record.branch {
        lines.push(format!("Branch: {branch}"));
    }
    if let Some(upstream) = &record.upstream {
        lines.push(format!("Upstream: {upstream}"));
    }
    if let Some(push_target) = &record.push_target {
        lines.push(format!("Push target: {push_target}"));
    }
    lines.push(format!("Result: {}", record.message));
    if let Some(category) = &record.failure_category {
        lines.push(format!("Failure category: {category}"));
    }
    if let Some(action) = &record.suggested_action {
        lines.push(format!("Suggested action: {action}"));
    }
    if let Some(technical) = &record.technical {
        lines.push(format!("Technical detail: {technical}"));
    }
    lines.join("\r\n")
}
