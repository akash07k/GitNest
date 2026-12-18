use wxdragon::prelude::WxWidget;

use super::{Application, DialogState, Priority, RuntimeEvent, UpdateResult, dialogs};

fn opens_dialog(event: &RuntimeEvent, dialog: DialogState) -> bool {
    matches!(
        event,
        RuntimeEvent::PreviewReady { .. }
            | RuntimeEvent::PreviewRejected { .. }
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
            if opens_dialog(&event, dialog) {
                self.deferred_dialogs.borrow_mut().push_back(event);
            } else {
                self.handle_event(event);
            }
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
    fn manual_update_failures_are_deferred_but_automatic_failures_are_not_modal() {
        let failure = UpdateResult::Failed("DNS resolution failed".into());
        assert!(opens_dialog(
            &RuntimeEvent::Update {
                automatic: false,
                result: failure.clone(),
            },
            DialogState::Closed,
        ));
        assert!(!opens_dialog(
            &RuntimeEvent::Update {
                automatic: true,
                result: failure,
            },
            DialogState::Closed,
        ));
    }

    #[test]
    fn preview_rejections_are_deferred_when_their_error_would_open_a_dialog() {
        assert!(opens_dialog(
            &RuntimeEvent::PreviewRejected {
                operation: gitnest::git::Cancellation::new(),
                message: "selected repository disappeared".into(),
            },
            DialogState::Closed,
        ));
        assert!(opens_dialog(
            &RuntimeEvent::PreviewRejected {
                operation: gitnest::git::Cancellation::new(),
                message: "selected repository disappeared".into(),
            },
            DialogState::Open,
        ));
    }
}
