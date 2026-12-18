use super::{Application, Priority, RuntimeEvent, UpdateResult};

fn opens_dialog(event: &RuntimeEvent, modal_open: bool) -> bool {
    matches!(
        event,
        RuntimeEvent::PreviewReady(_)
            | RuntimeEvent::Update {
                automatic: false,
                result: UpdateResult::Available { .. }
                    | UpdateResult::Current
                    | UpdateResult::Unmanaged
                    | UpdateResult::Busy
                    | UpdateResult::Failed(_)
            }
    ) || (!modal_open && matches!(event, RuntimeEvent::Error { .. }))
}

impl Application {
    pub(super) fn dispatch_events(&self, events: Vec<RuntimeEvent>) {
        for event in events {
            if opens_dialog(&event, self.modal.get().is_some()) {
                self.deferred_dialogs.borrow_mut().push_back(event);
            } else {
                self.handle_event(event);
            }
        }
        if !self.deferred_dialogs.borrow().is_empty()
            && self.modal.get().is_none()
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
            false,
        ));
        assert!(!opens_dialog(
            &RuntimeEvent::Update {
                automatic: true,
                result: failure,
            },
            false,
        ));
    }
}
