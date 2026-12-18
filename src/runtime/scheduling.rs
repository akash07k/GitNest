use super::{
    Config, Event, HashMap, Instant, Outcome, Path, PathBuf, Phase, Status, SyncPolicy,
    SyncWeekday, SyncWindow, SystemTime, Worker,
};
use chrono::{Datelike, Duration as ChronoDuration, LocalResult, TimeZone, Timelike};

const WINDOW_OPENING_MARGIN: std::time::Duration = std::time::Duration::from_secs(1);

impl Worker {
    pub(super) fn reschedule(&mut self) {
        let now = Instant::now();
        self.deadlines = deadlines(&self.config, now, SystemTime::now());
        self.emit_schedules();
    }

    pub(super) fn sync(&mut self, id: u64, attempt: Attempt) {
        let automatic = attempt.is_automatic();
        self.emit(Event::Progress {
            id,
            phase: Phase::Syncing,
            automatic,
        });
        #[cfg(test)]
        if let Some(gate) = &self.sync_gate {
            let _ = gate.started.send(());
            let _ = gate
                .release
                .lock()
                .expect("sync gate release channel poisoned")
                .recv();
        }
        let Some(repository) = self
            .config
            .repositories
            .iter()
            .find(|repository| repository.id == id)
        else {
            return;
        };
        let mode = self.config.effective_sync_mode(repository);
        let policy = SyncPolicy {
            pull: mode.pulls(),
            push: mode.pushes(),
            branch: repository.branch.clone(),
        };
        let mut outcome = self
            .git
            .synchronize_with(&repository.path, &policy, &self.cancellation);
        if let Some(success) = outcome.last_success {
            self.successes.insert(id, success);
        } else {
            outcome.last_success = self.successes.get(&id).copied();
        }
        if let Some(deadline) =
            next_automatic_deadline(&self.config, repository, Instant::now(), SystemTime::now())
        {
            self.deadlines.insert(id, deadline);
        }
        Self::log_sync(id, attempt, &outcome);
        self.last_status.insert(id, outcome.status);
        self.emit(Event::Status {
            id,
            outcome,
            automatic,
        });
        self.emit_schedule(id);
    }

    pub(super) fn log_sync(id: u64, attempt: Attempt, outcome: &Outcome) {
        let automatic = attempt.is_automatic();
        if matches!(outcome.status, Status::Failed | Status::Missing) {
            log::error!(
                "sync repository={id} automatic={automatic} status={} duration_ms={} detail={}",
                outcome.status,
                outcome.duration.as_millis(),
                outcome.message
            );
        } else {
            log::info!(
                "sync repository={id} automatic={automatic} status={} duration_ms={} detail={}",
                outcome.status,
                outcome.duration.as_millis(),
                outcome.message
            );
        }
    }

    pub(super) fn emit_schedules(&self) {
        for repository in &self.config.repositories {
            self.emit_schedule(repository.id);
        }
    }

    pub(super) fn emit_schedule(&self, id: u64) {
        let next_due = self.deadlines.get(&id).and_then(|deadline| {
            SystemTime::now().checked_add(deadline.saturating_duration_since(Instant::now()))
        });
        self.emit(Event::Schedule { id, next_due });
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Attempt {
    Automatic,
    Manual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum QueueResult {
    Queued,
    Active,
    AlreadyQueued,
}

impl Attempt {
    pub(super) const fn is_automatic(self) -> bool {
        matches!(self, Self::Automatic)
    }
}

pub(super) fn canonical_key(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

pub(super) fn deadlines(
    config: &Config,
    now: Instant,
    system_now: SystemTime,
) -> HashMap<u64, Instant> {
    config
        .repositories
        .iter()
        .filter_map(|repository| {
            Some((
                repository.id,
                next_automatic_deadline(config, repository, now, system_now)?,
            ))
        })
        .collect()
}

pub(super) fn changed_deadlines(
    previous: &Config,
    next: &Config,
    existing: &HashMap<u64, Instant>,
    now: Instant,
    system_now: SystemTime,
) -> HashMap<u64, Instant> {
    next.repositories
        .iter()
        .filter_map(|repository| {
            let interval = next.effective_interval(repository)?;
            let unchanged = previous
                .repositories
                .iter()
                .find(|old| old.id == repository.id)
                .is_some_and(|old| {
                    previous.effective_interval(old) == Some(interval)
                        && previous.effective_sync_window(old)
                            == next.effective_sync_window(repository)
                });
            let deadline = if unchanged {
                existing
                    .get(&repository.id)
                    .copied()
                    .or_else(|| next_automatic_deadline(next, repository, now, system_now))
            } else {
                next_automatic_deadline(next, repository, now, system_now)
            }?;
            Some((repository.id, deadline))
        })
        .collect()
}

pub(super) fn window_allows_now(window: &SyncWindow, now: SystemTime) -> bool {
    let local = chrono::DateTime::<chrono::Local>::from(now);
    window_allows(window, local.naive_local())
}

pub(super) fn deferred_deadline(
    config: &Config,
    repository: &crate::config::Repository,
    now: Instant,
    system_now: SystemTime,
) -> Option<(Instant, SystemTime)> {
    let window = config.effective_sync_window(repository)?;
    if window_allows_now(window, system_now) {
        return None;
    }
    let opening = next_window_open(window, system_now)?;
    let opening = opening.checked_add(WINDOW_OPENING_MARGIN)?;
    let delay = opening.duration_since(system_now).ok()?;
    Some((now.checked_add(delay)?, opening))
}

pub(super) fn next_automatic_deadline(
    config: &Config,
    repository: &crate::config::Repository,
    now: Instant,
    system_now: SystemTime,
) -> Option<Instant> {
    let interval = config.effective_interval(repository)?;
    let due = now.checked_add(interval)?;
    let system_due = system_now.checked_add(interval)?;
    let Some(window) = config.effective_sync_window(repository) else {
        return Some(due);
    };
    if window_allows_now(window, system_due) {
        return Some(due);
    }
    let opening = next_window_open(window, system_due)?;
    let delay = opening
        .checked_add(WINDOW_OPENING_MARGIN)?
        .duration_since(system_due)
        .ok()?;
    due.checked_add(delay)
}

fn window_allows(window: &SyncWindow, now: chrono::NaiveDateTime) -> bool {
    let minute = u16::try_from(now.hour() * 60 + now.minute()).unwrap_or(u16::MAX);
    if window.start_minute < window.end_minute {
        selected(window, chrono_weekday(now.weekday()))
            && minute >= window.start_minute
            && minute < window.end_minute
    } else if minute >= window.start_minute {
        selected(window, chrono_weekday(now.weekday()))
    } else if minute < window.end_minute {
        selected(window, previous_weekday(now.weekday()))
    } else {
        false
    }
}

fn next_window_open(window: &SyncWindow, now: SystemTime) -> Option<SystemTime> {
    let local = chrono::DateTime::<chrono::Local>::from(now);
    let naive = next_window_open_naive(window, local.naive_local());
    localize(naive).map(Into::into)
}

fn next_window_open_naive(
    window: &SyncWindow,
    now: chrono::NaiveDateTime,
) -> chrono::NaiveDateTime {
    let start = chrono::NaiveTime::from_num_seconds_from_midnight_opt(
        u32::from(window.start_minute) * 60,
        0,
    )
    .expect("validated sync window minute fits one day");
    for offset in 0_i64..=7 {
        let date = now.date() + ChronoDuration::days(offset);
        if !selected(window, chrono_weekday(date.weekday())) {
            continue;
        }
        let candidate = date.and_time(start);
        if candidate > now {
            return candidate;
        }
    }
    now
}

fn localize(naive: chrono::NaiveDateTime) -> Option<chrono::DateTime<chrono::Local>> {
    for offset in 0..=180 {
        let candidate = naive + ChronoDuration::minutes(offset);
        match chrono::Local.from_local_datetime(&candidate) {
            LocalResult::Single(value) => return Some(value),
            LocalResult::Ambiguous(first, second) => return Some(first.min(second)),
            LocalResult::None => {}
        }
    }
    None
}

fn selected(window: &SyncWindow, day: SyncWeekday) -> bool {
    window.days.contains(&day)
}

const fn chrono_weekday(day: chrono::Weekday) -> SyncWeekday {
    match day {
        chrono::Weekday::Mon => SyncWeekday::Monday,
        chrono::Weekday::Tue => SyncWeekday::Tuesday,
        chrono::Weekday::Wed => SyncWeekday::Wednesday,
        chrono::Weekday::Thu => SyncWeekday::Thursday,
        chrono::Weekday::Fri => SyncWeekday::Friday,
        chrono::Weekday::Sat => SyncWeekday::Saturday,
        chrono::Weekday::Sun => SyncWeekday::Sunday,
    }
}

const fn previous_weekday(day: chrono::Weekday) -> SyncWeekday {
    match day {
        chrono::Weekday::Mon => SyncWeekday::Sunday,
        chrono::Weekday::Tue => SyncWeekday::Monday,
        chrono::Weekday::Wed => SyncWeekday::Tuesday,
        chrono::Weekday::Thu => SyncWeekday::Wednesday,
        chrono::Weekday::Fri => SyncWeekday::Thursday,
        chrono::Weekday::Sat => SyncWeekday::Friday,
        chrono::Weekday::Sun => SyncWeekday::Saturday,
    }
}

#[cfg(test)]
pub(super) fn due_repository(
    config: &Config,
    deadlines: &HashMap<u64, Instant>,
    now: Instant,
) -> Option<u64> {
    config
        .repositories
        .iter()
        .filter_map(|repository| {
            let deadline = *deadlines.get(&repository.id)?;
            (deadline <= now).then_some((repository.id, deadline))
        })
        .min_by_key(|(_, deadline)| *deadline)
        .map(|(id, _)| id)
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;

    #[test]
    fn same_day_and_overnight_windows_respect_start_weekday() {
        let daytime = SyncWindow {
            days: vec![SyncWeekday::Monday],
            start_minute: 9 * 60,
            end_minute: 17 * 60,
        };
        assert!(window_allows(&daytime, naive(2026, 12, 7, 9, 0)));
        assert!(!window_allows(&daytime, naive(2026, 12, 7, 17, 0)));

        let overnight = SyncWindow {
            days: vec![SyncWeekday::Monday],
            start_minute: 22 * 60,
            end_minute: 2 * 60,
        };
        assert!(window_allows(&overnight, naive(2026, 12, 7, 22, 0)));
        assert!(window_allows(&overnight, naive(2026, 12, 8, 1, 59)));
        assert!(!window_allows(&overnight, naive(2026, 12, 8, 2, 0)));
    }

    #[test]
    fn next_window_open_skips_closed_days() {
        let window = SyncWindow {
            days: vec![SyncWeekday::Wednesday, SyncWeekday::Friday],
            start_minute: 9 * 60,
            end_minute: 17 * 60,
        };
        let next = next_window_open_naive(&window, naive(2026, 12, 2, 18, 0));
        assert_eq!(next, naive(2026, 12, 4, 9, 0));
    }

    fn naive(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> chrono::NaiveDateTime {
        NaiveDate::from_ymd_opt(year, month, day)
            .and_then(|date| date.and_hms_opt(hour, minute, 0))
            .expect("fixture date and time are valid")
    }
}
