//! Native forms shared by repository registration and property editing.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
};

use anyhow::{Context, Result, ensure};
use gitnest::config::{
    NotificationPolicy, SyncWeekday, SyncWindow, format_clock_time, parse_clock_time,
};
use wxdragon::prelude::*;

const LOAD_LOCAL_BRANCHES_ID: i32 = 6200;
const LOAD_REMOTE_BRANCHES_ID: i32 = 6201;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum BranchSource {
    Local,
    Remote,
}

#[derive(Debug, Clone)]
pub(super) struct RepositoryInput {
    pub name: String,
    pub path: PathBuf,
    pub group: Option<String>,
    pub automatic: bool,
    pub interval_minutes: Option<u64>,
}

#[derive(Clone)]
pub(super) struct BranchPicker {
    choice: Choice,
    choices: Rc<RefCell<Vec<Option<String>>>>,
    changed: Rc<Cell<bool>>,
    needs_selection: Rc<Cell<bool>>,
    source: BranchSource,
}

impl BranchPicker {
    pub(super) fn build(
        parent: Panel,
        sizer: BoxSizer,
        source: BranchSource,
        selected: Option<String>,
    ) -> (Self, Button) {
        let label = StaticText::builder(&parent).with_label("&Branch:").build();
        let choice = Choice::builder(&parent).build();
        choice.set_accessibility_label("Branch");
        sizer.add(&label, 0, SizerFlag::All, 6);
        sizer.add(
            &choice,
            0,
            SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right,
            6,
        );
        let load = Button::builder(&parent)
            .with_id(if source == BranchSource::Remote {
                LOAD_REMOTE_BRANCHES_ID
            } else {
                LOAD_LOCAL_BRANCHES_ID
            })
            .with_label("&Load branches")
            .build();
        load.set_accessibility_label(if source == BranchSource::Remote {
            "Load remote branches"
        } else {
            "Load local branches"
        });
        sizer.add(&load, 0, SizerFlag::All, 6);
        let picker = Self {
            choice,
            choices: Rc::new(RefCell::new(Vec::new())),
            changed: Rc::new(Cell::new(false)),
            needs_selection: Rc::new(Cell::new(false)),
            source,
        };
        picker.set_branches(Vec::new(), selected, None);
        let changed = Rc::clone(&picker.changed);
        choice.on_selection_changed(move |_| changed.set(true));
        (picker, load)
    }

    pub(super) fn selected(&self) -> Option<String> {
        let index = usize::try_from(self.choice.get_selection()?).ok()?;
        self.choices.borrow().get(index).cloned().flatten()
    }

    pub(super) fn explicitly_selected(&self) -> bool {
        self.changed.get() && self.selected().is_some()
    }

    pub(super) fn set_branches(
        &self,
        branches: Vec<String>,
        selected: Option<String>,
        default: Option<String>,
    ) {
        self.needs_selection.set(
            self.source == BranchSource::Remote
                && !branches.is_empty()
                && default.is_none()
                && selected.is_none(),
        );
        self.choice.clear();
        self.choice.append(if self.source == BranchSource::Remote {
            "Use remote default"
        } else {
            "Current branch"
        });
        let mut choices = vec![None];
        let mut index = 0;
        for branch in branches {
            self.choice.append(&branch);
            choices.push(Some(branch));
        }
        let wanted = selected.or(default);
        if let Some(wanted) = wanted {
            if let Some(found) = choices
                .iter()
                .position(|choice| choice.as_ref() == Some(&wanted))
            {
                index = found;
            } else if self.source == BranchSource::Local {
                self.choice.append(&wanted);
                choices.push(Some(wanted));
                index = choices.len() - 1;
            }
        }
        // wx Choice indexes are u32; branch choices originate from this control's bounded vector.
        let selection =
            u32::try_from(index).expect("branch choice index is bounded by wx Choice's u32 index");
        self.choice.set_selection(selection);
        *self.choices.borrow_mut() = choices;
        self.changed.set(false);
    }

    pub(super) fn require_selection(&self) -> Result<()> {
        ensure!(
            !self.needs_selection.get() || self.selected().is_some(),
            "remote did not advertise a default; select a branch"
        );
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub(super) enum AddInput {
    Existing(RepositoryInput),
    Clone {
        url: String,
        repository: RepositoryInput,
    },
}

#[derive(Clone)]
pub(super) struct RepositoryForm {
    name: TextCtrl,
    path: TextCtrl,
    group: ComboBox,
    browse: Button,
    automatic: CheckBox,
    schedule: Choice,
    minutes: TextCtrl,
    name_edited: Rc<Cell<bool>>,
}

pub(super) fn label_field(
    parent: &impl WxWidget,
    sizer: BoxSizer,
    label: &str,
    value: &str,
) -> TextCtrl {
    let text = StaticText::builder(parent).with_label(label).build();
    let field = TextCtrl::builder(parent).with_value(value).build();
    field.set_accessibility_label(label.replace('&', "").trim_end_matches(':'));
    sizer.add(&text, 0, SizerFlag::All, 6);
    sizer.add(
        &field,
        0,
        SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right,
        6,
    );
    field
}

impl RepositoryForm {
    pub(super) fn build(
        parent: Panel,
        sizer: BoxSizer,
        initial: &RepositoryInput,
        groups: &[String],
    ) -> Self {
        let path = label_field(
            &parent,
            sizer,
            "&Local folder:",
            &super::display_path(&initial.path),
        );
        let browse = Button::builder(&parent).with_label("&Browse...").build();
        sizer.add(&browse, 0, SizerFlag::All, 6);
        browse.on_click(move |_| {
            let picker =
                DirDialog::builder(&parent, "Choose repository folder", &path.get_value()).build();
            if picker.show_modal() == ID_OK
                && let Some(value) = picker.get_path()
            {
                path.set_value(&value);
            }
        });
        let name = label_field(&parent, sizer, "&Display name (optional):", &initial.name);
        let group_label = StaticText::builder(&parent)
            .with_label("&Group (optional):")
            .build();
        let group = ComboBox::builder(&parent).build();
        group.append_items(&groups.iter().map(String::as_str).collect::<Vec<_>>());
        group.set_value(initial.group.as_deref().unwrap_or_default());
        group.set_accessibility_label("Group");
        sizer.add(&group_label, 0, SizerFlag::All, 6);
        sizer.add(
            &group,
            0,
            SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right,
            6,
        );
        let name_edited = Rc::new(Cell::new(!initial.name.is_empty()));
        let edited = Rc::clone(&name_edited);
        name.on_text_changed(move |_| edited.set(true));
        let edited = Rc::clone(&name_edited);
        path.on_text_changed(move |event| {
            if !edited.get()
                && let Some(folder) = PathBuf::from(path.get_value().trim()).file_name()
            {
                name.change_value(&folder.to_string_lossy());
            }
            event.skip(true);
        });
        let automatic = CheckBox::builder(&parent)
            .with_label("&Automatically synchronize")
            .build();
        automatic.set_value(initial.automatic);
        sizer.add(&automatic, 0, SizerFlag::All, 6);
        let label = StaticText::builder(&parent)
            .with_label("&Schedule:")
            .build();
        let schedule = Choice::builder(&parent).build();
        schedule.append("Use global interval");
        schedule.append("Custom interval");
        schedule.set_selection(u32::from(initial.interval_minutes.is_some()));
        sizer.add(&label, 0, SizerFlag::All, 6);
        sizer.add(
            &schedule,
            0,
            SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right,
            6,
        );
        let minutes = label_field(
            &parent,
            sizer,
            "&Interval (minutes):",
            &initial.interval_minutes.unwrap_or(30).to_string(),
        );
        let form = Self {
            name,
            path,
            group,
            browse,
            automatic,
            schedule,
            minutes,
            name_edited,
        };
        form.update_enabled();
        let schedule_form = form.clone();
        schedule.on_selection_changed(move |_| schedule_form.update_enabled());
        let automatic_form = form.clone();
        automatic.on_toggled(move |_| automatic_form.update_enabled());
        form
    }

    fn update_enabled(&self) {
        self.schedule.enable(self.automatic.is_checked());
        self.minutes
            .enable(self.automatic.is_checked() && self.schedule.get_selection() == Some(1));
    }

    pub(super) fn input(&self) -> Result<RepositoryInput> {
        let path = self.path.get_value();
        ensure!(!path.trim().is_empty(), "choose a local folder");
        let interval_minutes = if self.schedule.get_selection() == Some(1) {
            let value: u64 = self
                .minutes
                .get_value()
                .trim()
                .parse()
                .context("interval must be a positive whole number of minutes")?;
            ensure!(
                value > 0 && value.checked_mul(60).is_some(),
                "interval is zero or too large"
            );
            Some(value)
        } else {
            None
        };
        Ok(RepositoryInput {
            name: if self.name_edited.get() {
                self.name.get_value().trim().to_owned()
            } else {
                // Suggestions are provisional until the worker resolves the actual repository root.
                String::new()
            },
            path: PathBuf::from(path.trim()),
            group: (!self.group.get_value().trim().is_empty())
                .then(|| self.group.get_value().trim().to_owned()),
            automatic: self.automatic.is_checked(),
            interval_minutes,
        })
    }

    pub(super) fn focus_path(&self) {
        self.path.set_focus();
    }

    pub(super) fn readonly_path(&self) {
        self.path.set_editable(false);
        self.browse.show(false);
    }

    pub(super) fn path_control(&self) -> TextCtrl {
        self.path
    }
}

pub(super) fn footer(dialog: Dialog, sizer: BoxSizer, label: &str) -> (Button, Button) {
    let row = BoxSizer::builder(Orientation::Horizontal).build();
    let accept = Button::builder(&dialog)
        .with_id(ID_OK)
        .with_label(label)
        .build();
    let cancel = Button::builder(&dialog)
        .with_id(ID_CANCEL)
        .with_label("Cancel")
        .build();
    accept.set_default();
    row.add_stretch_spacer(1);
    row.add(&accept, 0, SizerFlag::All, 8);
    row.add(&cancel, 0, SizerFlag::All, 8);
    sizer.add_sizer(&row, 0, SizerFlag::Expand, 0);
    (accept, cancel)
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum NotificationPolicyScope {
    Global,
    Repository,
}

pub(super) fn notification_policy_choice(
    parent: &impl WxWidget,
    sizer: BoxSizer,
    scope: NotificationPolicyScope,
    current: Option<NotificationPolicy>,
) -> Choice {
    let label = StaticText::builder(parent)
        .with_label("&Automatic sync notifications:")
        .build();
    let choice = Choice::builder(parent).build();
    if scope == NotificationPolicyScope::Repository {
        choice.append("Use global policy");
    }
    choice.append("Attention only");
    choice.append("All results");
    choice.append("Off");
    let offset = usize::from(scope == NotificationPolicyScope::Repository);
    let index = match current {
        None if scope == NotificationPolicyScope::Repository => 0,
        Some(NotificationPolicy::Attention) | None => offset,
        Some(NotificationPolicy::All) => offset + 1,
        Some(NotificationPolicy::Off) => offset + 2,
    };
    choice.set_selection(u32::try_from(index).expect("notification policy index fits u32"));
    choice.set_accessibility_label("Automatic sync notifications");
    sizer.add(&label, 0, SizerFlag::All, 6);
    sizer.add(
        &choice,
        0,
        SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right,
        6,
    );
    choice
}

pub(super) fn selected_notification_policy(
    choice: Choice,
    scope: NotificationPolicyScope,
) -> Option<NotificationPolicy> {
    let selected = choice.get_selection().unwrap_or_default();
    match (scope, selected) {
        (NotificationPolicyScope::Repository, 0) => None,
        (NotificationPolicyScope::Repository, 1) | (NotificationPolicyScope::Global, 0) => {
            Some(NotificationPolicy::Attention)
        }
        (NotificationPolicyScope::Repository, 2) | (NotificationPolicyScope::Global, 1) => {
            Some(NotificationPolicy::All)
        }
        _ => Some(NotificationPolicy::Off),
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum SyncWindowScope {
    Global,
    Repository,
}

#[derive(Clone, Copy)]
pub(super) enum SyncWindowInitial<'a> {
    Global(Option<&'a SyncWindow>),
    Repository {
        inherit: bool,
        window: Option<&'a SyncWindow>,
    },
}

#[derive(Clone)]
pub(super) struct SyncWindowForm {
    mode: Choice,
    start: TextCtrl,
    end: TextCtrl,
    days: Vec<(SyncWeekday, CheckBox)>,
    scope: SyncWindowScope,
}

impl SyncWindowForm {
    pub(super) fn build(
        parent: &impl WxWidget,
        sizer: BoxSizer,
        initial: SyncWindowInitial<'_>,
    ) -> Self {
        let (scope, inherit, current) = match initial {
            SyncWindowInitial::Global(current) => (SyncWindowScope::Global, true, current),
            SyncWindowInitial::Repository { inherit, window } => {
                (SyncWindowScope::Repository, inherit, window)
            }
        };
        let mode_label = StaticText::builder(parent)
            .with_label("&Automatic sync window:")
            .build();
        let mode = Choice::builder(parent).build();
        if scope == SyncWindowScope::Repository {
            mode.append("Use global window");
            mode.append("Always allow automatic sync");
            mode.append("Custom window");
        } else {
            mode.append("Allow automatic sync at any time");
            mode.append("Use sync window");
        }
        let mode_index = match (scope, inherit, current) {
            (SyncWindowScope::Global, _, None) | (SyncWindowScope::Repository, true, _) => 0,
            (SyncWindowScope::Global, _, Some(_)) | (SyncWindowScope::Repository, false, None) => 1,
            (SyncWindowScope::Repository, false, Some(_)) => 2,
        };
        mode.set_selection(mode_index);
        mode.set_accessibility_label("Automatic sync window");
        sizer.add(&mode_label, 0, SizerFlag::All, 6);
        sizer.add(
            &mode,
            0,
            SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right,
            6,
        );
        let start = label_field(
            parent,
            sizer,
            "&Window start (HH:MM):",
            &current.map_or_else(
                || "09:00".into(),
                |window| format_clock_time(window.start_minute),
            ),
        );
        let end = label_field(
            parent,
            sizer,
            "&Window end (HH:MM):",
            &current.map_or_else(
                || "17:00".into(),
                |window| format_clock_time(window.end_minute),
            ),
        );
        let day_label = StaticText::builder(parent)
            .with_label("Allowed days:")
            .build();
        sizer.add(&day_label, 0, SizerFlag::All, 6);
        let day_layout = BoxSizer::builder(Orientation::Horizontal).build();
        let days: Vec<_> = SyncWeekday::ALL
            .into_iter()
            .map(|day| {
                let check = CheckBox::builder(parent)
                    .with_label(day.short_label())
                    .build();
                check.set_value(match current {
                    Some(window) => window.days.contains(&day),
                    None => matches!(
                        day,
                        SyncWeekday::Monday
                            | SyncWeekday::Tuesday
                            | SyncWeekday::Wednesday
                            | SyncWeekday::Thursday
                            | SyncWeekday::Friday
                    ),
                });
                day_layout.add(&check, 0, SizerFlag::All, 4);
                (day, check)
            })
            .collect();
        sizer.add_sizer(&day_layout, 0, SizerFlag::Expand, 0);
        let form = Self {
            mode,
            start,
            end,
            days,
            scope,
        };
        form.update_enabled();
        let changed = form.clone();
        form.mode
            .on_selection_changed(move |_| changed.update_enabled());
        form
    }

    pub(super) fn global_value(&self) -> Result<Option<SyncWindow>> {
        if self.mode.get_selection() == Some(0) {
            Ok(None)
        } else {
            self.custom_value().map(Some)
        }
    }

    pub(super) fn repository_value(&self) -> Result<(bool, Option<SyncWindow>)> {
        match self.mode.get_selection().unwrap_or(0) {
            0 => Ok((true, None)),
            1 => Ok((false, None)),
            _ => self.custom_value().map(|window| (false, Some(window))),
        }
    }

    fn custom_value(&self) -> Result<SyncWindow> {
        let days = self
            .days
            .iter()
            .filter(|(_, check)| check.is_checked())
            .map(|(day, _)| *day)
            .collect();
        let window = SyncWindow {
            days,
            start_minute: parse_clock_time(&self.start.get_value())?,
            end_minute: parse_clock_time(&self.end.get_value())?,
        };
        window.validate()?;
        Ok(window)
    }

    fn update_enabled(&self) {
        let custom = if self.scope == SyncWindowScope::Global {
            self.mode.get_selection() == Some(1)
        } else {
            self.mode.get_selection() == Some(2)
        };
        self.start.enable(custom);
        self.end.enable(custom);
        for (_, day) in &self.days {
            day.enable(custom);
        }
    }
}

pub(super) fn error(parent: &dyn WxWidget, message: &str) {
    let dialog = MessageDialog::builder(parent, message, "GitNest")
        .with_style(MessageDialogStyle::OK | MessageDialogStyle::IconError)
        .build();
    dialog.show_modal();
}

const DOWNLOAD_UPDATE_LABEL: &str = "&Download && restart";
const LATER_UPDATE_LABEL: &str = "&Later";

pub(super) fn confirm_update(parent: &impl WxWidget, version: &str, release_notes: &str) -> bool {
    let dialog = Dialog::builder(parent, "Update GitNest")
        .with_size(640, 480)
        .build();
    let layout = BoxSizer::builder(Orientation::Vertical).build();
    let summary = StaticText::builder(&dialog)
        .with_label(&format!(
            "GitNest {version} is available. Download it and restart now?"
        ))
        .build();
    layout.add(&summary, 0, SizerFlag::All, 8);
    let label = StaticText::builder(&dialog)
        .with_label("What's new")
        .build();
    layout.add(&label, 0, SizerFlag::All, 8);
    let notes = TextCtrl::builder(&dialog)
        .with_style(TextCtrlStyle::MultiLine | TextCtrlStyle::ReadOnly)
        .with_value(release_notes)
        .build();
    notes.set_accessibility_label("GitNest release notes");
    layout.add(
        &notes,
        1,
        SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right,
        8,
    );
    let (download, later) = footer(dialog, layout, DOWNLOAD_UPDATE_LABEL);
    download.set_accessibility_label("Download and restart");
    later.set_label(LATER_UPDATE_LABEL);
    later.set_accessibility_label("Later");
    dialog.set_sizer(layout, true);
    dialog.centre();
    let confirmed = dialog.show_modal() == ID_OK;
    dialog.destroy();
    confirmed
}

#[cfg(test)]
mod tests {
    use super::{DOWNLOAD_UPDATE_LABEL, LATER_UPDATE_LABEL};

    #[test]
    fn update_dialog_buttons_have_mnemonics() {
        assert!(DOWNLOAD_UPDATE_LABEL.starts_with('&'));
        assert!(DOWNLOAD_UPDATE_LABEL.contains("&&"));
        assert!(LATER_UPDATE_LABEL.starts_with('&'));
    }
}
