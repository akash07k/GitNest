use super::{Application, Command, PreviewAction, Priority, RuntimeEvent, dialogs};
use crate::runtime::PreviewItem;
use crate::ui::app::{Modal, model::PendingPreview};
use gitnest::git::Cancellation;

fn current_preview(pending: Option<&PendingPreview>, operation: &Cancellation) -> bool {
    pending.is_some_and(|pending| &pending.operation == operation)
}

impl Application {
    pub(super) fn handle_preview_event(&self, event: RuntimeEvent) {
        match event {
            RuntimeEvent::PreviewStarted { operation, count } => {
                if !current_preview(self.pending_preview.borrow().as_ref(), &operation) {
                    return;
                }
                self.announce(
                    &format!("Preparing synchronization preview for {count} repositories."),
                    "gitnest.preview",
                    Priority::Ordered,
                );
            }
            RuntimeEvent::PreviewFailed {
                operation,
                id: _,
                name,
                message,
            } => {
                if !current_preview(self.pending_preview.borrow().as_ref(), &operation) {
                    return;
                }
                self.frame
                    .set_status_text(&format!("{name} preview failed: {message}"), 0);
                self.announce(
                    &format!("{name} preview failed: {message}"),
                    "gitnest.preview",
                    Priority::Important,
                );
            }
            RuntimeEvent::PreviewReady {
                operation,
                previews,
            } => {
                if !current_preview(self.pending_preview.borrow().as_ref(), &operation) {
                    return;
                }
                let Some(pending) = self.pending_preview.borrow_mut().take() else {
                    return;
                };
                self.announce(
                    &preview_ready_message(&previews),
                    "gitnest.preview",
                    Priority::Ordered,
                );
                let confirmed = dialogs::confirm_sync_preview(
                    &self.frame,
                    &previews,
                    |dialog, message, accept, cancel| {
                        self.modal.set(Some(Modal {
                            dialog,
                            message,
                            accept,
                            cancel,
                        }));
                    },
                );
                self.modal.set(None);
                if self.closing.get() || self.exit_after_dialog.get() {
                    return;
                }
                if confirmed {
                    match pending.action {
                        PreviewAction::Sync => self.send(Command::Sync(pending.ids)),
                        PreviewAction::Retry => self.send(Command::Retry(pending.ids)),
                    }
                } else {
                    self.announce(
                        "Synchronization preview cancelled.",
                        "gitnest.preview",
                        Priority::Ordered,
                    );
                }
            }
            RuntimeEvent::PreviewRejected { operation, message } => {
                if !current_preview(self.pending_preview.borrow().as_ref(), &operation) {
                    return;
                }
                self.pending_preview.take();
                self.frame
                    .set_status_text(&format!("Preview failed: {message}"), 0);
                self.report_error(&format!("Synchronization preview failed: {message}"));
            }
            _ => {}
        }
    }
}

fn preview_ready_message(previews: &[PreviewItem]) -> String {
    let blocked = previews
        .iter()
        .filter(|item| item.preview.blocker.is_some())
        .count();
    let noun = if previews.len() == 1 {
        "repository"
    } else {
        "repositories"
    };
    if blocked == 0 {
        format!(
            "Synchronization preview ready for {} {noun}.",
            previews.len()
        )
    } else {
        format!(
            "Synchronization preview ready for {} {noun}. {} blocked.",
            previews.len(),
            blocked
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gitnest::git::SyncPreview;

    #[test]
    fn preview_ready_message_counts_blocked_repositories() {
        let previews = vec![PreviewItem {
            id: 1,
            name: "One".into(),
            preview: SyncPreview::default(),
        }];
        assert_eq!(
            preview_ready_message(&previews),
            "Synchronization preview ready for 1 repository."
        );
        let previews = vec![PreviewItem {
            id: 1,
            name: "One".into(),
            preview: SyncPreview {
                blocker: Some("Missing folder".into()),
                ..SyncPreview::default()
            },
        }];
        assert_eq!(
            preview_ready_message(&previews),
            "Synchronization preview ready for 1 repository. 1 blocked."
        );
    }

    #[test]
    fn stale_preview_results_do_not_match_newer_pending_requests() {
        let first = Cancellation::new();
        let pending = PendingPreview {
            operation: Cancellation::new(),
            ids: vec![2],
            action: PreviewAction::Sync,
        };
        assert!(!current_preview(Some(&pending), &first));
        assert!(current_preview(Some(&pending), &pending.operation));
    }
}
