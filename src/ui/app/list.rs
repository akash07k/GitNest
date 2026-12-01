use ::windows::Win32::Foundation::HWND;
use wxdragon::prelude::{ListItemState, ListNextItemFlag, Menu, Point, WxWidget};

use super::{
    Application, COPY_PATH, COPY_ROWS, OPEN_FOLDER, PROPERTIES, REMOVE, Repository, SYNC_ALL,
    SYNC_SELECTED, format_time, is_in_progress, windows,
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
        let selected = self.selected();
        let previous_index = self.list.get_first_selected_item().max(0);
        let query = self.search.get_value().to_lowercase();
        let filter = self.filter.get_selection().unwrap_or(0);
        let config = self.config.borrow();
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
        self.updating.set(true);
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
                status.map_or_else(|| "Not checked".into(), |value| value.status.clone()),
                status.map_or_else(String::new, |value| value.branch.clone()),
                schedule,
                status
                    .and_then(|value| value.last_success)
                    .map_or_else(|| "Not synced this session".into(), format_time),
                super::super::display_path(&repository.path),
            ];
            for (column, value) in values.into_iter().enumerate() {
                // The application has a fixed six-column UI.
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
                    "{}\r\nPath: {}\r\nSelected branch: {}\r\nChecked-out branch: {}\r\nUpstream: {}\r\nPush target: {}\r\nSync mode: {}\r\nLast attempt: {}\r\nLast success: {}\r\nSchedule: {}\r\nNext attempt: {}\r\n{}",
                    repository.name,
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
        for id in [PROPERTIES, OPEN_FOLDER] {
            self.menu.enable_item(id, selected.len() == 1);
        }
        for id in [SYNC_SELECTED, REMOVE, COPY_PATH, COPY_ROWS] {
            self.menu.enable_item(id, !selected.is_empty());
        }
        self.sync_all.enable(!config.repositories.is_empty());
        self.menu
            .enable_item(SYNC_ALL, !config.repositories.is_empty());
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
            .append_item(PROPERTIES, "&Properties...", "")
            .append_item(OPEN_FOLDER, "&Open Folder", "")
            .append_item(COPY_ROWS, "&Copy", "")
            .append_item(COPY_PATH, "&Copy Path", "")
            .append_separator()
            .append_item(REMOVE, "&Remove from GitNest...", "")
            .build();
        menu.enable_item(PROPERTIES, selected.len() == 1);
        menu.enable_item(OPEN_FOLDER, selected.len() == 1);
        self.list.popup_menu(&mut menu, Some(position));
    }
}
