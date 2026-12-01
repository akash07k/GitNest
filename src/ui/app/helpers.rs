use std::time::SystemTime;

use super::{
    BranchSelectionState, BranchSource, COLUMNS, DialogState, ForegroundState, HotkeyChord,
    StartupPreference, Status, SuccessAnnouncements, SyncAttention, SyncOrigin, windows,
};

#[cfg(test)]
use super::model::DisplayStatus;

pub(super) fn format_time(time: SystemTime) -> String {
    let local: chrono::DateTime<chrono::Local> = time.into();
    format_local_time(local.naive_local())
}

pub(super) fn should_announce_status(
    origin: SyncOrigin,
    status: Status,
    success_opt_in: SuccessAnnouncements,
    attention: SyncAttention,
) -> bool {
    origin == SyncOrigin::Manual
        || matches!(status, Status::Failed | Status::Missing)
        || attention == SyncAttention::IncomingBlocked
        || (success_opt_in == SuccessAnnouncements::Enabled
            && matches!(status, Status::Updated | Status::UpToDate))
}

pub(super) fn progress_phase(detail: &str) -> &str {
    detail.split(':').next().unwrap_or(detail).trim()
}

pub(super) fn branch_load_message(
    branch_count: usize,
    default_branch: Option<&str>,
    remote: BranchSource,
    selection: BranchSelectionState,
) -> String {
    if selection == BranchSelectionState::Missing {
        return "The saved branch no longer exists; choose an existing branch or Current branch."
            .into();
    }
    let available = if branch_count == 1 {
        "1 branch available.".to_owned()
    } else {
        format!("{branch_count} branches available.")
    };
    match (remote, default_branch) {
        (BranchSource::Remote, None) => {
            format!("{available} The remote did not advertise a default; select a branch.")
        }
        (BranchSource::Remote, Some(default)) => {
            format!("{available} Default branch: {default}.")
        }
        (BranchSource::Local, _) => format!("{available} Select Current branch or a local branch."),
    }
}

pub(super) fn hotkey_exits(
    chord: HotkeyChord,
    was_foreground: ForegroundState,
    is_foreground: ForegroundState,
    dialog: DialogState,
) -> bool {
    chord == HotkeyChord::Exit
        && was_foreground == ForegroundState::Foreground
        && is_foreground == ForegroundState::Foreground
        && dialog == DialogState::Closed
}

pub(super) fn format_copied_rows(rows: &[Vec<String>]) -> String {
    rows.iter()
        .map(|row| {
            COLUMNS
                .iter()
                .zip(row)
                .map(|(label, value)| format!("{label}: {value}"))
                .collect::<Vec<_>>()
                .join("\r\n")
        })
        .collect::<Vec<_>>()
        .join("\r\n\r\n")
}

pub(super) fn format_local_time(local: chrono::NaiveDateTime) -> String {
    use chrono::Datelike;
    let day = local.day();
    let suffix = match day % 100 {
        11..=13 => "th",
        _ => match day % 10 {
            1 => "st",
            2 => "nd",
            3 => "rd",
            _ => "th",
        },
    };
    format!("{day}{suffix} {}", local.format("%B, %Y, %-I:%M:%S %p"))
}

pub(super) fn startup_mode(preference: StartupPreference) -> windows::Startup {
    if preference == StartupPreference::Enabled {
        windows::Startup::Enabled
    } else {
        windows::Startup::Disabled
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant, UNIX_EPOCH};

    use super::super::{Outcome, PendingSearch, is_in_progress};
    use super::{
        BranchSelectionState, BranchSource, DialogState, DisplayStatus, ForegroundState,
        HotkeyChord, Status, SuccessAnnouncements, SyncAttention, SyncOrigin, branch_load_message,
        format_copied_rows, format_local_time, hotkey_exits, progress_phase,
        should_announce_status,
    };

    #[test]
    fn dates_use_ordinal_days_and_twelve_hour_time() {
        for (day, hour, expected) in [
            (1, 0, "1st November, 2026, 12:48:10 AM"),
            (2, 12, "2nd November, 2026, 12:48:10 PM"),
            (3, 17, "3rd November, 2026, 5:48:10 PM"),
            (11, 17, "11th November, 2026, 5:48:10 PM"),
            (12, 17, "12th November, 2026, 5:48:10 PM"),
            (13, 17, "13th November, 2026, 5:48:10 PM"),
            (21, 17, "21st November, 2026, 5:48:10 PM"),
            (22, 17, "22nd November, 2026, 5:48:10 PM"),
            (23, 17, "23rd November, 2026, 5:48:10 PM"),
            (30, 17, "30th November, 2026, 5:48:10 PM"),
        ] {
            let local = chrono::NaiveDate::from_ymd_opt(2026, 11, day)
                .and_then(|date| date.and_hms_opt(hour, 48, 10))
                .map(format_local_time);
            assert_eq!(local.as_deref(), Some(expected));
        }
    }

    #[test]
    fn copied_rows_use_displayed_values_and_labels() {
        let rows = vec![
            vec!["One", "Updated", "main", "Off", "Never", r"D:\One"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            vec!["Two", "Failed", "dev", "Daily", "Today", r"D:\Two"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
        ];
        assert_eq!(
            format_copied_rows(&rows),
            "Repository: One\r\nStatus: Updated\r\nBranch: main\r\nSchedule: Off\r\nLast Success: Never\r\nPath: D:\\One\r\n\r\nRepository: Two\r\nStatus: Failed\r\nBranch: dev\r\nSchedule: Daily\r\nLast Success: Today\r\nPath: D:\\Two"
        );
        assert_eq!(format_copied_rows(&[]), "");
    }

    #[test]
    fn automatic_announcements_require_failure_or_success_opt_in() {
        for status in [
            Status::Updated,
            Status::UpToDate,
            Status::Skipped,
            Status::Failed,
            Status::Missing,
            Status::Cancelled,
        ] {
            assert!(should_announce_status(
                SyncOrigin::Manual,
                status,
                SuccessAnnouncements::Disabled,
                SyncAttention::Ordinary
            ));
        }
        assert!(should_announce_status(
            SyncOrigin::Automatic,
            Status::Failed,
            SuccessAnnouncements::Disabled,
            SyncAttention::Ordinary
        ));
        assert!(should_announce_status(
            SyncOrigin::Automatic,
            Status::Missing,
            SuccessAnnouncements::Disabled,
            SyncAttention::Ordinary
        ));
        assert!(!should_announce_status(
            SyncOrigin::Automatic,
            Status::Updated,
            SuccessAnnouncements::Disabled,
            SyncAttention::Ordinary
        ));
        assert!(should_announce_status(
            SyncOrigin::Automatic,
            Status::Updated,
            SuccessAnnouncements::Enabled,
            SyncAttention::Ordinary
        ));
        assert!(should_announce_status(
            SyncOrigin::Automatic,
            Status::UpToDate,
            SuccessAnnouncements::Enabled,
            SyncAttention::Ordinary
        ));
        assert!(!should_announce_status(
            SyncOrigin::Automatic,
            Status::Skipped,
            SuccessAnnouncements::Enabled,
            SyncAttention::Ordinary
        ));
        assert!(!should_announce_status(
            SyncOrigin::Automatic,
            Status::Cancelled,
            SuccessAnnouncements::Enabled,
            SyncAttention::Ordinary
        ));
        assert!(should_announce_status(
            SyncOrigin::Automatic,
            Status::Partial,
            SuccessAnnouncements::Disabled,
            SyncAttention::IncomingBlocked
        ));
    }

    #[test]
    fn progress_and_branch_load_messages_are_notification_ready() {
        assert_eq!(
            progress_phase("Receiving objects: 42% (1/2)"),
            "Receiving objects"
        );
        assert_eq!(
            branch_load_message(
                2,
                Some("main"),
                BranchSource::Remote,
                BranchSelectionState::Available
            ),
            "2 branches available. Default branch: main."
        );
        assert_eq!(
            branch_load_message(
                1,
                None,
                BranchSource::Local,
                BranchSelectionState::Available
            ),
            "1 branch available. Select Current branch or a local branch."
        );
        assert_eq!(
            branch_load_message(0, None, BranchSource::Local, BranchSelectionState::Missing),
            "The saved branch no longer exists; choose an existing branch or Current branch."
        );
    }

    #[test]
    fn exit_hotkey_requires_main_window_foreground_at_both_points() {
        assert!(hotkey_exits(
            HotkeyChord::Exit,
            ForegroundState::Foreground,
            ForegroundState::Foreground,
            DialogState::Closed
        ));
        assert!(!hotkey_exits(
            HotkeyChord::Exit,
            ForegroundState::Background,
            ForegroundState::Foreground,
            DialogState::Closed
        ));
        assert!(!hotkey_exits(
            HotkeyChord::Exit,
            ForegroundState::Foreground,
            ForegroundState::Background,
            DialogState::Closed
        ));
        assert!(!hotkey_exits(
            HotkeyChord::Exit,
            ForegroundState::Foreground,
            ForegroundState::Foreground,
            DialogState::Open
        ));
        assert!(!hotkey_exits(
            HotkeyChord::Other,
            ForegroundState::Foreground,
            ForegroundState::Foreground,
            DialogState::Closed
        ));
    }

    #[test]
    fn search_announcements_coalesce_and_do_not_replay_after_focus_loss() {
        let start = Instant::now();
        let mut pending = PendingSearch::default();
        pending.changed(start, ForegroundState::Foreground);
        pending.changed(
            start + Duration::from_millis(200),
            ForegroundState::Foreground,
        );
        assert!(!pending.take_due(
            start + Duration::from_millis(400),
            ForegroundState::Foreground
        ));
        assert!(pending.take_due(
            start + Duration::from_millis(600),
            ForegroundState::Foreground
        ));
        assert!(!pending.take_due(
            start + Duration::from_millis(700),
            ForegroundState::Foreground
        ));
        pending.changed(start, ForegroundState::Foreground);
        assert!(!pending.take_due(
            start + Duration::from_millis(100),
            ForegroundState::Background
        ));
        assert!(!pending.take_due(
            start + Duration::from_millis(900),
            ForegroundState::Foreground
        ));
        pending.changed(start, ForegroundState::Background);
        assert!(!pending.take_due(
            start + Duration::from_millis(900),
            ForegroundState::Foreground
        ));
    }

    #[test]
    fn failed_attempt_retains_last_success() {
        let success = UNIX_EPOCH + Duration::from_secs(100);
        let mut display = DisplayStatus {
            in_progress: true,
            ..DisplayStatus::default()
        };
        assert!(is_in_progress(Some(&display)));
        display.apply(Outcome {
            status: Status::Updated,
            message: "updated".to_owned(),
            branch: Some("main".to_owned()),
            upstream: Some("origin/main".to_owned()),
            push_target: None,
            incoming_blocked: false,
            last_attempt: success,
            last_success: Some(success),
            duration: Duration::from_secs(1),
        });
        let attempt = success + Duration::from_secs(60);
        display.apply(Outcome {
            status: Status::Failed,
            message: "network unavailable".to_owned(),
            branch: Some("main".to_owned()),
            upstream: Some("origin/main".to_owned()),
            push_target: None,
            incoming_blocked: false,
            last_attempt: attempt,
            last_success: None,
            duration: Duration::from_secs(2),
        });
        assert_eq!(
            display.last_success,
            Some(success),
            "failure must not erase session history"
        );
        assert_eq!(
            display.last_attempt,
            Some(attempt),
            "the failed attempt must still be shown"
        );
        assert_eq!(display.status, "Failed");
        assert!(display.detail.contains("network unavailable"));
        assert!(
            !display.in_progress,
            "terminal outcomes must leave the In progress filter"
        );
        assert!(!is_in_progress(Some(&display)));
    }
}
