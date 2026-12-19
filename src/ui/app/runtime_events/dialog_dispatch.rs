use std::collections::VecDeque;

use wxdragon::prelude::WxWidget;

use super::{
    Application, DialogState, ForegroundState, Priority, RuntimeEvent, UpdateResult, dialogs,
    windows,
};

fn requires_deferred_dispatch(event: &RuntimeEvent, dialog: DialogState) -> bool {
    matches!(
        event,
        RuntimeEvent::PreviewReady { .. }
            | RuntimeEvent::PreviewRejected { .. }
            | RuntimeEvent::Update {
                automatic: true,
                result: UpdateResult::Available { .. }
            }
            | RuntimeEvent::Update {
                automatic: false,
                result: UpdateResult::Available { .. }
                    | UpdateResult::Current
                    | UpdateResult::Unmanaged
                    | UpdateResult::Busy
                    | UpdateResult::Failed(_)
            }
    ) || (dialog == DialogState::Closed && matches!(event, RuntimeEvent::Error { .. }))
}

fn take_background_updates(
    deferred: &mut VecDeque<RuntimeEvent>,
    foreground: ForegroundState,
) -> Vec<String> {
    let mut updates = Vec::new();
    if foreground == ForegroundState::Background {
        deferred.retain(|event| {
            if let RuntimeEvent::Update {
                automatic: true,
                result: UpdateResult::Available { version, .. },
            } = event
            {
                updates.push(version.clone());
                false
            } else {
                true
            }
        });
    }
    updates
}

impl Application {
    pub(in crate::ui::app) fn has_open_dialog(&self) -> bool {
        self.modal.get().is_some() || self.native_modal.get() || self.bulk_view.borrow().is_some()
    }

    pub(super) fn display_error(&self, message: &str) {
        self.announce(message, "gitnest.error", Priority::Important);
        if let Some(view) = self.bulk_view.borrow_mut().as_mut() {
            self.frame.set_status_text(message, 0);
            view.add_background_error(message);
            return;
        }
        if let Some(modal) = self.modal.get() {
            modal.message.change_value(message);
            if !self.dispatching_dialog.get()
                && self.pending_save.borrow().is_none()
                && self.pending_registration.borrow().is_none()
            {
                modal.accept.enable(true);
                modal.cancel.enable(true);
            }
        } else {
            dialogs::error(&self.frame, message);
        }
    }

    pub(super) fn dispatch_events(&self, events: Vec<RuntimeEvent>) {
        for event in events {
            let dialog = if self.has_open_dialog() {
                DialogState::Open
            } else {
                DialogState::Closed
            };
            if requires_deferred_dispatch(&event, dialog) {
                self.deferred_dialogs.borrow_mut().push_back(event);
            } else {
                self.handle_event(event);
            }
        }
        let foreground = if windows::owns_foreground() {
            ForegroundState::Foreground
        } else {
            ForegroundState::Background
        };
        let updates = take_background_updates(&mut self.deferred_dialogs.borrow_mut(), foreground);
        for version in updates {
            self.notify_background_update(&version);
        }
        if !self.deferred_dialogs.borrow().is_empty()
            && !self.has_open_dialog()
            && !self.dispatching_dialog.get()
            && let Some(timer) = self.dialog_timer.borrow().as_ref()
            && !timer.is_running()
        {
            if timer.start(1, true) {
                self.dialog_timer_failed.set(false);
            } else if !self.dialog_timer_failed.replace(true) {
                let message = "Could not open a pending GitNest dialog; retrying.";
                log::error!("{message}");
                self.frame.set_status_text(message, 0);
                self.announce(message, "gitnest.dialog", Priority::Important);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_update_availability_is_deferred_until_dialog_dispatch() {
        let event = RuntimeEvent::Update {
            automatic: true,
            result: UpdateResult::Available {
                version: "1.2.3".into(),
                release_notes: "Notes".into(),
            },
        };
        assert!(requires_deferred_dispatch(&event, DialogState::Open));
        assert!(requires_deferred_dispatch(&event, DialogState::Closed));
    }

    #[test]
    fn background_updates_do_not_wait_for_dialogs_or_disturb_other_events() {
        let available = |automatic, version: &str| RuntimeEvent::Update {
            automatic,
            result: UpdateResult::Available {
                version: version.into(),
                release_notes: "Notes".into(),
            },
        };
        let mut deferred = VecDeque::from([
            available(true, "1.2.3"),
            available(false, "2.0.0"),
            available(true, "1.2.4"),
            RuntimeEvent::Update {
                automatic: true,
                result: UpdateResult::Current,
            },
        ]);

        assert!(take_background_updates(&mut deferred, ForegroundState::Foreground).is_empty());
        assert_eq!(deferred.len(), 4);
        assert_eq!(
            take_background_updates(&mut deferred, ForegroundState::Background),
            ["1.2.3", "1.2.4"]
        );
        assert!(take_background_updates(&mut deferred, ForegroundState::Background).is_empty());
        assert!(matches!(
            deferred.pop_front(),
            Some(RuntimeEvent::Update {
                automatic: false,
                result: UpdateResult::Available { .. }
            })
        ));
        assert!(matches!(
            deferred.pop_front(),
            Some(RuntimeEvent::Update {
                automatic: true,
                result: UpdateResult::Current
            })
        ));
        assert!(deferred.is_empty());
    }

    #[test]
    fn manual_update_failures_are_deferred_but_automatic_failures_are_not_modal() {
        let failure = UpdateResult::Failed("DNS resolution failed".into());
        assert!(requires_deferred_dispatch(
            &RuntimeEvent::Update {
                automatic: false,
                result: failure.clone(),
            },
            DialogState::Closed,
        ));
        assert!(!requires_deferred_dispatch(
            &RuntimeEvent::Update {
                automatic: true,
                result: failure,
            },
            DialogState::Closed,
        ));
    }

    #[test]
    fn preview_rejections_are_deferred_when_their_error_would_open_a_dialog() {
        assert!(requires_deferred_dispatch(
            &RuntimeEvent::PreviewRejected {
                operation: gitnest::git::Cancellation::new(),
                message: "selected repository disappeared".into(),
            },
            DialogState::Closed,
        ));
        assert!(requires_deferred_dispatch(
            &RuntimeEvent::PreviewRejected {
                operation: gitnest::git::Cancellation::new(),
                message: "selected repository disappeared".into(),
            },
            DialogState::Open,
        ));
    }
}
