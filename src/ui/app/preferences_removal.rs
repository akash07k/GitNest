use std::rc::Rc;

use anyhow::{Context, Result, ensure};
use wxdragon::prelude::{
    BoxSizer, ButtonEvents, CheckBox, Dialog, ID_CANCEL, ID_OK, Orientation, SizerFlag, StaticText,
    TextCtrl, TextCtrlStyle, WxWidget,
};

use super::{
    Application, Command, Hotkey, Modal, PreparedPreferences, Priority, SaveKind, dialogs, windows,
};

fn app_config_policy(settings: &gitnest::config::Settings) -> gitnest::config::NotificationPolicy {
    settings
        .notification_policy
        .unwrap_or(if settings.announce_automatic_success {
            gitnest::config::NotificationPolicy::All
        } else {
            gitnest::config::NotificationPolicy::Attention
        })
}

fn app_config_sync_mode(settings: &gitnest::config::Settings) -> gitnest::config::SyncMode {
    settings.sync_mode.unwrap_or(if settings.push {
        gitnest::config::SyncMode::TwoWay
    } else {
        gitnest::config::SyncMode::PullOnly
    })
}

impl Application {
    pub(super) fn preferences(self: &Rc<Self>) {
        let settings = self.config.borrow().settings.clone();
        let dialog = Dialog::builder(&self.frame, "Preferences")
            .with_size(680, 760)
            .build();
        let sizer = BoxSizer::builder(Orientation::Vertical).build();
        let automatic = CheckBox::builder(&dialog)
            .with_label("&Enable automatic synchronization")
            .build();
        automatic.set_value(settings.automatic);
        sizer.add(&automatic, 0, SizerFlag::All, 8);
        let sync_mode = dialogs::sync_mode_choice(
            &dialog,
            sizer,
            dialogs::SyncModeScope::Global,
            Some(app_config_sync_mode(&settings)),
        );
        let minutes = dialogs::label_field(
            &dialog,
            sizer,
            "&Global interval (minutes):",
            &settings.interval_minutes.to_string(),
        );
        let hotkey = dialogs::label_field(&dialog, sizer, "&Global hotkey:", &settings.hotkey);
        let parallel = dialogs::label_field(
            &dialog,
            sizer,
            "Ma&ximum concurrent repositories (1–64):",
            &settings.max_parallel.to_string(),
        );
        let startup = CheckBox::builder(&dialog)
            .with_label("&Start GitNest with Windows (hidden)")
            .build();
        startup.set_value(settings.startup);
        sizer.add(&startup, 0, SizerFlag::All, 8);
        let automatic_updates = CheckBox::builder(&dialog)
            .with_label("Check for GitNest &updates at startup")
            .build();
        automatic_updates.set_value(settings.automatic_updates);
        sizer.add(&automatic_updates, 0, SizerFlag::All, 8);
        let startup_note = StaticText::builder(&dialog)
            .with_label("Windows may independently disable startup in Task Manager.")
            .build();
        sizer.add(&startup_note, 0, SizerFlag::All, 8);
        let notification = dialogs::notification_policy_choice(
            &dialog,
            sizer,
            dialogs::NotificationPolicyScope::Global,
            Some(app_config_policy(&settings)),
        );
        let sync_window = dialogs::SyncWindowForm::build(
            &dialog,
            sizer,
            dialogs::SyncWindowInitial::Global(settings.sync_window.as_ref()),
        );
        let note = TextCtrl::builder(&dialog)
            .with_style(TextCtrlStyle::ReadOnly)
            .build();
        sizer.add(&note, 0, SizerFlag::Expand | SizerFlag::All, 8);
        let (accept, cancel) = dialogs::footer(dialog, sizer, "&Save");
        let weak = Rc::downgrade(self);
        accept.on_click(move |_| {
            if let Some(app) = weak.upgrade() {
                let result = (|| -> Result<()> {
                    let interval: u64 = minutes
                        .get_value()
                        .parse()
                        .context("interval must be a positive whole number")?;
                    ensure!(
                        interval > 0 && interval.checked_mul(60).is_some(),
                        "interval is zero or too large"
                    );
                    let max_parallel: u8 = parallel
                        .get_value()
                        .trim()
                        .parse()
                        .context("maximum concurrent repositories must be between 1 and 64")?;
                    ensure!(
                        (1..=64).contains(&max_parallel),
                        "maximum concurrent repositories must be between 1 and 64"
                    );
                    windows::validate_hotkey(&hotkey.get_value())?;
                    let candidate = if app
                        .hotkey
                        .borrow()
                        .as_ref()
                        .is_some_and(|old| old.matches(&hotkey.get_value()))
                    {
                        None
                    } else {
                        Some(Hotkey::register(&hotkey.get_value())?)
                    };
                    let mut config = app.config.borrow().clone();
                    let previous_startup = config.settings.startup;
                    config.settings.interval_minutes = interval;
                    config.settings.automatic = automatic.is_checked();
                    let sync_mode =
                        dialogs::selected_sync_mode(sync_mode, dialogs::SyncModeScope::Global)
                            .expect("global synchronization policy always has a selection");
                    config.settings.sync_mode = Some(sync_mode);
                    config.settings.push = sync_mode.pushes();
                    config.settings.max_parallel = max_parallel;
                    config.settings.hotkey = hotkey.get_value();
                    config.settings.startup = startup.is_checked();
                    config.settings.automatic_updates = automatic_updates.is_checked();
                    let notification = dialogs::selected_notification_policy(
                        notification,
                        dialogs::NotificationPolicyScope::Global,
                    )
                    .expect("global notification policy always has a selection");
                    config.settings.announce_automatic_success =
                        notification == gitnest::config::NotificationPolicy::All;
                    config.settings.notification_policy = Some(notification);
                    config.settings.sync_window = sync_window.global_value()?;
                    app.save_config(
                        config,
                        SaveKind::Preferences(PreparedPreferences {
                            previous_startup,
                            candidate,
                        }),
                    )
                })();
                if let Err(error) = result {
                    note.change_value(&format!("{error:#}"));
                    app.announce(&format!("{error:#}"), "gitnest.error", Priority::Important);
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
        dialog.show_modal();
        self.modal.set(None);
        dialog.destroy();
        self.restore();
    }

    pub(super) fn remove(&self) {
        let selected = self.selected();
        if selected.is_empty() {
            return;
        }
        let paths = self
            .config
            .borrow()
            .repositories
            .iter()
            .filter(|repository| selected.contains(&repository.id))
            .map(|repository| {
                format!(
                    "{}: {}",
                    repository.name,
                    super::super::display_path(&repository.path)
                )
            })
            .collect::<Vec<_>>()
            .join("\r\n");
        let dialog = Dialog::builder(&self.frame, "Remove from GitNest")
            .with_size(600, 350)
            .build();
        let sizer = BoxSizer::builder(Orientation::Vertical).build();
        let message = TextCtrl::builder(&dialog).with_style(TextCtrlStyle::MultiLine | TextCtrlStyle::ReadOnly)
            .with_value(&format!("Remove {} repositories from GitNest?\r\n\r\n{paths}\r\n\r\nThis stops GitNest from managing these repositories. Local files and Git history will not be deleted.", selected.len())).build();
        sizer.add(&message, 1, SizerFlag::Expand | SizerFlag::All, 8);
        let (remove, cancel) = dialogs::footer(dialog, sizer, "&Remove");
        cancel.set_default();
        cancel.set_focus();
        remove.on_click(move |_| dialog.end_modal(ID_OK));
        cancel.on_click(move |_| dialog.end_modal(ID_CANCEL));
        dialog.set_sizer(sizer, true);
        dialog.centre();
        self.modal.set(Some(Modal {
            dialog,
            message,
            accept: remove,
            cancel,
        }));
        let result = dialog.show_modal();
        self.modal.set(None);
        if result == ID_OK {
            *self.pending_save.borrow_mut() = Some(SaveKind::Removal);
            if let Err(error) = self.send_result(Command::Remove(selected)) {
                let message = self.failed_save(&format!("{error:#}"));
                self.report_error(&message);
            }
            self.selection_changed();
        }
        dialog.destroy();
    }
}
