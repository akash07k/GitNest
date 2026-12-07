use ::windows::Win32::Foundation::HWND;
use wxdragon::prelude::{ListItemState, ListNextItemFlag, Menu, Point, WxWidget};

use super::{
    Application, COPY_DIAGNOSTICS, COPY_PATH, COPY_ROWS, GroupFilter, LOGS, OPEN_FOLDER,
    PROPERTIES, REMOVE, RETRY_SELECTED, Repository, SYNC_ALL, SYNC_GROUP, SYNC_SELECTED,
    TRAY_SUMMARY, format_time, is_in_progress, tray_summary, windows,
};

impl Application {
    pub(super) fn selected(&self) -> Vec<u64> {
        let rows = self.rows.borrow();
        let mut ids = Vec::new();
        let mut index = self.list.get_first_selected_item();
        while index >= 0 {
            let Ok(row) = usize::try_from(index) else {
                break;
            };
            if let Some(id) = rows.get(row) {
                ids.push(*id);
            }
            index = self.list.get_next_item(
                i64::from(index),
                ListNextItemFlag::All,
                ListItemState::Selected,
            );
        }
        ids
    }

    pub(super) fn select_row(&self, index: i32) {
        self.list.set_item_state(
            i64::from(index),
            ListItemState::Selected | ListItemState::Focused,
            ListItemState::Selected | ListItemState::Focused,
        );
        self.list.ensure_visible(i64::from(index));
    }

    pub(super) fn refresh(&self) {
        self.updating.set(true);
        let selected = self.selected();
        let previous_index = self.list.get_first_selected_item().max(0);
        let query = self.search.get_value().to_lowercase();
        let filter = self.filter.get_selection().unwrap_or(0);
        let config = self.config.borrow();
        self.refresh_group_filter(&config);
        let group_filter = self.selected_group();
        let statuses = self.statuses.borrow();
        let mut repositories: Vec<&Repository> = config
            .repositories
            .iter()
            .filter(|repository| {
                let text = format!(
                    "{} {}",
                    repository.name,
                    super::super::display_path(&repository.path)
                )
                .to_lowercase();
                let status = statuses
                    .get(&repository.id)
                    .map_or("Not checked", |value| value.status.as_str());
                text.contains(&query)
                    && match &group_filter {
                        GroupFilter::All => true,
                        GroupFilter::Ungrouped => repository.group.is_none(),
                        GroupFilter::Named(group) => repository
                            .group
                            .as_ref()
                            .is_some_and(|candidate| candidate == group),
                    }
                    && match filter {
                        1 => ["Failed", "Skipped", "Missing folder", "Partially synced"]
                            .contains(&status),
                        2 => is_in_progress(statuses.get(&repository.id)),
                        3 => !repository.automatic || !config.settings.automatic,
                        _ => true,
                    }
            })
            .collect();
        repositories.sort_by_key(|repository| repository.name.to_lowercase());
        let ids: Vec<u64> = repositories
            .iter()
            .map(|repository| repository.id)
            .collect();
        let rebuild = *self.rows.borrow() != ids;
        if rebuild {
            self.list.delete_all_items();
        }
        for (index, repository) in repositories.iter().enumerate() {
            // wx ListCtrl row indexes are i32-backed, so they are safely represented as i64.
            let index =
                i64::try_from(index).expect("visible repository row index fits wx ListCtrl");
            if rebuild {
                self.list.insert_item(index, &repository.name, None);
            }
            let status = statuses.get(&repository.id);
            let schedule = if !repository.automatic {
                "Off".to_owned()
            } else if !config.settings.automatic {
                "Paused globally".to_owned()
            } else if let Some(minutes) = repository.interval_minutes {
                format!("Every {minutes} minutes")
            } else {
                format!("Global: {} minutes", config.settings.interval_minutes)
            };
            let values = [
                repository.name.clone(),
                repository
                    .group
                    .clone()
                    .unwrap_or_else(|| "Ungrouped".into()),
                status.map_or_else(|| "Not checked".into(), |value| value.status.clone()),
                status.map_or_else(String::new, |value| value.branch.clone()),
                schedule,
                status
                    .and_then(|value| value.last_success)
                    .map_or_else(|| "Not synced this session".into(), format_time),
                super::super::display_path(&repository.path),
            ];
            for (column, value) in values.into_iter().enumerate() {
                // The application has a fixed seven-column UI.
                let column = i32::try_from(column).expect("fixed UI column index fits wx ListCtrl");
                if self.list.get_item_text(index, column) != value {
                    self.list.set_item_text_by_column(index, column, &value);
                }
            }
        }
        *self.rows.borrow_mut() = ids;
        if rebuild {
            for (index, id) in self.rows.borrow().iter().enumerate() {
                if selected.contains(id) {
                    // Rows were inserted through wx ListCtrl's i32-based index API.
                    let index =
                        i32::try_from(index).expect("visible repository row index fits i32");
                    self.select_row(index);
                }
            }
            if self.list.get_selected_item_count() == 0 && self.list.get_item_count() > 0 {
                self.select_row(previous_index.min(self.list.get_item_count() - 1));
            }
        }
        self.updating.set(false);
        drop(statuses);
        drop(config);
        self.selection_changed();
    }

    pub(super) fn selection_changed(&self) {
        let selected = self.selected();
        let config = self.config.borrow();
        let statuses = self.statuses.borrow();
        let text = if let [id] = selected.as_slice() {
            if let Some(repository) = config
                .repositories
                .iter()
                .find(|repository| repository.id == *id)
            {
                let status = statuses.get(id);
                format!(
                    "{}\r\nGroup: {}\r\nPath: {}\r\nSelected branch: {}\r\nChecked-out branch: {}\r\nUpstream: {}\r\nPush target: {}\r\nSync mode: {}\r\nLast attempt: {}\r\nLast success: {}\r\nSchedule: {}\r\nNext attempt: {}\r\n{}",
                    repository.name,
                    repository.group.as_deref().unwrap_or("Ungrouped"),
                    super::super::display_path(&repository.path),
                    repository.branch.as_deref().unwrap_or("Current branch"),
                    status.map_or("Not checked", |value| value.branch.as_str()),
                    status.map_or("Not checked", |value| value.upstream.as_str()),
                    status.map_or("Not checked", |value| value.push_target.as_str()),
                    if config.settings.push && repository.push {
                        "Two-way"
                    } else {
                        "Pull-only"
                    },
                    status
                        .and_then(|value| value.last_attempt)
                        .map_or_else(|| "Not checked".into(), format_time),
                    status
                        .and_then(|value| value.last_success)
                        .map_or_else(|| "Not synced this session".into(), format_time),
                    if !repository.automatic {
                        "Off".to_owned()
                    } else if !config.settings.automatic {
                        "Paused globally".to_owned()
                    } else {
                        format!(
                            "Every {} minutes",
                            repository
                                .interval_minutes
                                .unwrap_or(config.settings.interval_minutes)
                        )
                    },
                    status
                        .and_then(|value| value.next_due)
                        .map_or_else(|| "Not scheduled".into(), format_time),
                    status.map_or("No synchronization attempted this session.", |value| {
                        value.detail.as_str()
                    })
                )
            } else {
                String::new()
            }
        } else if selected.is_empty() {
            if config.repositories.is_empty() {
                "No repositories. Use Add Repository to register a folder or clone from GitHub."
                    .into()
            } else {
                "No matching repositories.".into()
            }
        } else {
            format!(
                "{} repositories selected. Properties requires one selection.",
                selected.len()
            )
        };
        if self.details.get_value() != text {
            self.details.change_value(&text);
        }
        for id in [PROPERTIES, OPEN_FOLDER, COPY_DIAGNOSTICS] {
            self.menu.enable_item(id, selected.len() == 1);
        }
        for id in [SYNC_SELECTED, REMOVE, COPY_PATH, COPY_ROWS] {
            self.menu.enable_item(id, !selected.is_empty());
        }
        let retry_available = !self.retry_repository_ids().is_empty();
        self.retry_selected.enable(retry_available);
        self.menu.enable_item(RETRY_SELECTED, retry_available);
        self.sync_all.enable(!config.repositories.is_empty());
        self.menu
            .enable_item(SYNC_ALL, !config.repositories.is_empty());
        let group_available =
            self.selected_group() != GroupFilter::All && !self.group_repository_ids().is_empty();
        self.sync_group.enable(group_available);
        self.menu.enable_item(SYNC_GROUP, group_available);
        self.frame.set_status_text(
            &format!(
                "{} repositories; {} shown; {} selected | Automatic sync {} | Startup configured {} | {}",
                config.repositories.len(),
                self.rows.borrow().len(),
                selected.len(),
                if config.settings.automatic {
                    "enabled"
                } else {
                    "paused"
                },
                if config.settings.startup { "on" } else { "off" },
                if self.pending_save.borrow().is_some() {
                    "Saving configuration"
                } else if self.busy.get() {
                    "Working"
                } else {
                    "Idle"
                }
            ),
            0,
        );
        self.update_tray_summary();
    }

    pub(super) fn update_tray_summary(&self) {
        let config = self.config.borrow();
        let statuses = self.statuses.borrow();
        let queued = statuses
            .values()
            .filter(|status| status.in_progress && status.status == "Queued")
            .count();
        let syncing = statuses
            .values()
            .filter(|status| status.in_progress && status.status != "Queued")
            .count();
        let attention = statuses
            .values()
            .filter(|status| {
                matches!(
                    status.status.as_str(),
                    "Failed" | "Missing folder" | "Partially synced" | "Skipped"
                )
            })
            .count();
        let summary = tray_summary(config.repositories.len(), syncing, queued, attention);
        if let (Some(tray), Some(icon)) = (&self.tray, &self.tray_icon) {
            let _ = tray.set_icon(icon, &summary);
        }
        if let Some(item) = self
            .tray_menu
            .borrow()
            .as_ref()
            .and_then(|menu| menu.find_item(TRAY_SUMMARY))
        {
            item.set_label(&summary);
        }
    }

    pub(super) fn selected_group(&self) -> GroupFilter {
        match self.group_filter.get_selection().unwrap_or(0) {
            0 => GroupFilter::All,
            1 => GroupFilter::Ungrouped,
            index => GroupFilter::Named(
                self.group_filter
                    .get_string(index)
                    .unwrap_or_else(|| "Ungrouped".into()),
            ),
        }
    }

    pub(super) fn group_repository_ids(&self) -> Vec<u64> {
        let filter = self.selected_group();
        let config = self.config.borrow();
        config
            .repositories
            .iter()
            .filter(|repository| match &filter {
                GroupFilter::All => false,
                GroupFilter::Ungrouped => repository.group.is_none(),
                GroupFilter::Named(group) => repository.group.as_ref() == Some(group),
            })
            .map(|repository| repository.id)
            .collect()
    }

    pub(super) fn retry_repository_ids(&self) -> Vec<u64> {
        let statuses = self.statuses.borrow();
        self.selected()
            .into_iter()
            .filter(|id| {
                statuses.get(id).is_some_and(|status| {
                    matches!(
                        status.status.as_str(),
                        "Failed" | "Missing folder" | "Partially synced" | "Skipped"
                    )
                })
            })
            .collect()
    }

    fn refresh_group_filter(&self, config: &gitnest::config::Config) {
        let selected = self.group_filter.get_string_selection();
        let mut items = vec!["All groups".to_owned(), "Ungrouped".to_owned()];
        items.extend(config.group_names());
        let current: Vec<_> = (0..self.group_filter.get_count())
            .filter_map(|index| self.group_filter.get_string(index))
            .collect();
        if current == items {
            return;
        }
        self.group_filter.clear();
        for item in &items {
            self.group_filter.append(item);
        }
        let selection = selected
            .and_then(|selected| items.iter().position(|item| item == &selected))
            .unwrap_or(0);
        self.group_filter
            .set_selection(u32::try_from(selection).expect("group filter choice index fits u32"));
    }

    pub(super) fn context_menu(&self, position: Option<Point>) {
        let position = if let Some(screen) = position {
            self.list.screen_to_client(screen)
        } else {
            let row = self
                .list
                .get_next_item(-1, ListNextItemFlag::All, ListItemState::Focused);
            if row < 0 {
                return;
            }
            if !self
                .list
                .get_item_state(i64::from(row), ListItemState::Selected)
            {
                self.list
                    .set_item_state(-1, ListItemState::default(), ListItemState::Selected);
                self.select_row(row);
            }
            match windows::list_row_bounds(HWND(self.list.get_handle()), row) {
                Ok(bounds) => Point::new(bounds.left, bounds.bottom),
                Err(error) => {
                    self.report_error(&format!("{error:#}"));
                    return;
                }
            }
        };
        let selected = self.selected();
        if selected.is_empty() {
            return;
        }
        let mut menu = Menu::builder()
            .append_item(SYNC_SELECTED, "Sync &Selected", "")
            .append_item(RETRY_SELECTED, "&Retry Needs Attention", "")
            .append_item(PROPERTIES, "&Properties...", "")
            .append_item(OPEN_FOLDER, "&Open Folder", "")
            .append_item(COPY_ROWS, "&Copy", "")
            .append_item(COPY_PATH, "&Copy Path", "")
            .append_item(COPY_DIAGNOSTICS, "Copy &Diagnostics", "")
            .append_item(LOGS, "Open &Logs", "")
            .append_separator()
            .append_item(REMOVE, "&Remove from GitNest...", "")
            .build();
        menu.enable_item(PROPERTIES, selected.len() == 1);
        menu.enable_item(OPEN_FOLDER, selected.len() == 1);
        menu.enable_item(COPY_DIAGNOSTICS, selected.len() == 1);
        menu.enable_item(RETRY_SELECTED, !self.retry_repository_ids().is_empty());
        self.list.popup_menu(&mut menu, Some(position));
    }
}
