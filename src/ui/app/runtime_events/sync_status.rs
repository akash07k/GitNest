use std::fmt::Write as _;

use gitnest::git::Outcome;

use super::{
    Application, NotificationPolicy, Priority, Status, SyncAttention, SyncOrigin,
    should_announce_status, should_show_sync_balloon,
};

impl Application {
    pub(super) fn handle_sync_status(&self, id: u64, outcome: Outcome, origin: SyncOrigin) {
        let attention = if outcome.incoming_blocked {
            SyncAttention::IncomingBlocked
        } else {
            SyncAttention::Ordinary
        };
        let policy = self
            .config
            .borrow()
            .repositories
            .iter()
            .find(|repository| repository.id == id)
            .map_or(NotificationPolicy::Attention, |repository| {
                self.config
                    .borrow()
                    .effective_notification_policy(repository)
            });
        let mut result_message = format!(
            "{}: {}. {}",
            self.repository_name(id),
            outcome.status,
            outcome.message
        );
        if let Some(failure) = &outcome.failure {
            let _ = write!(
                result_message,
                " {}. {}",
                failure.category.label(),
                failure.action
            );
        }
        if should_announce_status(origin, outcome.status, policy, attention) {
            self.announce(
                &result_message,
                "gitnest.sync",
                if matches!(outcome.status, Status::Failed | Status::Missing) {
                    Priority::Important
                } else {
                    Priority::Ordered
                },
            );
        }
        let notify = should_show_sync_balloon(origin, outcome.status, policy, attention);
        if notify {
            let name = self
                .config
                .borrow()
                .repositories
                .iter()
                .find(|repository| repository.id == id)
                .map_or_else(
                    || format!("Repository {id}"),
                    |repository| repository.name.clone(),
                );
            let (title, icon) = balloon_presentation(&outcome);
            if !self.tray.as_ref().is_some_and(|tray| {
                tray.show_balloon(
                    title,
                    &result_message,
                    10000,
                    // wxDragon forwards this fixed FFI flag into an i32 balloon-icon field.
                    icon,
                    None,
                )
            }) {
                log::error!("Could not show the automatic-failure notification for {name}");
            }
        }

        self.statuses
            .borrow_mut()
            .entry(id)
            .or_default()
            .apply(outcome);
        self.refresh();
    }
}

fn balloon_presentation(outcome: &Outcome) -> (&'static str, i32) {
    if outcome.incoming_blocked {
        return (
            "GitNest incoming updates blocked",
            i32::try_from(wxdragon::ffi::WXD_ICON_ERROR)
                .expect("the wxWidgets error-icon flag fits its i32 API"),
        );
    }
    match outcome.status {
        Status::Updated => (
            "GitNest synchronization completed",
            i32::try_from(wxdragon::ffi::WXD_ICON_INFORMATION)
                .expect("the wxWidgets information-icon flag fits i32"),
        ),
        Status::UpToDate => (
            "GitNest repository is up to date",
            i32::try_from(wxdragon::ffi::WXD_ICON_INFORMATION)
                .expect("the wxWidgets information-icon flag fits i32"),
        ),
        _ => (
            "GitNest synchronization needs attention",
            i32::try_from(wxdragon::ffi::WXD_ICON_ERROR)
                .expect("the wxWidgets error-icon flag fits its i32 API"),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    #[test]
    fn successful_balloon_uses_information_presentation() {
        for status in [Status::Updated, Status::UpToDate] {
            let (title, icon) = balloon_presentation(&outcome(status, SyncAttention::Ordinary));
            assert!(title.contains("completed") || title.contains("up to date"));
            assert_eq!(
                icon,
                i32::try_from(wxdragon::ffi::WXD_ICON_INFORMATION)
                    .expect("information icon flag fits i32")
            );
        }
    }

    #[test]
    fn blocked_incoming_balloon_uses_error_presentation() {
        let (title, icon) =
            balloon_presentation(&outcome(Status::Partial, SyncAttention::IncomingBlocked));
        assert_eq!(title, "GitNest incoming updates blocked");
        assert_eq!(
            icon,
            i32::try_from(wxdragon::ffi::WXD_ICON_ERROR).expect("error icon flag fits i32")
        );
    }

    fn outcome(status: Status, attention: SyncAttention) -> Outcome {
        Outcome {
            status,
            message: "test".into(),
            failure: None,
            branch: None,
            upstream: None,
            push_target: None,
            incoming_blocked: attention == SyncAttention::IncomingBlocked,
            last_attempt: SystemTime::now(),
            last_success: None,
            duration: Duration::ZERO,
        }
    }
}
