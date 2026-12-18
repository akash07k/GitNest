use super::{Application, Command, PreviewAction, Priority, RuntimeEvent, dialogs};
use crate::runtime::PreviewItem;
use crate::ui::app::Modal;

impl Application {
    pub(super) fn handle_preview_event(&self, event: RuntimeEvent) {
        match event {
            RuntimeEvent::PreviewStarted { count } => {
                self.announce(
                    &format!("Preparing synchronization preview for {count} repositories."),
                    "gitnest.preview",
                    Priority::Ordered,
                );
            }
            RuntimeEvent::PreviewFailed {
                id: _,
                name,
                message,
            } => {
                if self.pending_preview.borrow().is_none() {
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
            RuntimeEvent::PreviewReady(previews) => {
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
}
