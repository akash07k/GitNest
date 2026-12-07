//! Validated portable configuration with atomic replacement and resolved repository paths.

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// Portable settings and registered repositories; runtime results are not persisted.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub settings: Settings,
    pub repositories: Vec<Repository>,
    #[serde(default)]
    pub last_repository_id: u64,
}

/// Global preferences, with automatic synchronization initially enabled every thirty minutes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each boolean is an independently persisted user preference"
)]
pub struct Settings {
    pub automatic: bool,
    pub interval_minutes: u64,
    pub hotkey: String,
    pub startup: bool,
    pub push: bool,
    pub automatic_updates: bool,
    pub max_parallel: u8,
    #[serde(default, skip_serializing_if = "is_disabled")]
    pub announce_automatic_success: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notification_policy: Option<NotificationPolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync_window: Option<SyncWindow>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            automatic: true,
            interval_minutes: 30,
            hotkey: "Ctrl+Alt+G".into(),
            startup: false,
            push: true,
            automatic_updates: true,
            max_parallel: 16,
            announce_automatic_success: false,
            notification_policy: None,
            sync_window: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationPolicy {
    All,
    Attention,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncWeekday {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

impl SyncWeekday {
    pub const ALL: [Self; 7] = [
        Self::Monday,
        Self::Tuesday,
        Self::Wednesday,
        Self::Thursday,
        Self::Friday,
        Self::Saturday,
        Self::Sunday,
    ];

    #[must_use]
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Monday => "Mon",
            Self::Tuesday => "Tue",
            Self::Wednesday => "Wed",
            Self::Thursday => "Thu",
            Self::Friday => "Fri",
            Self::Saturday => "Sat",
            Self::Sunday => "Sun",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncWindow {
    pub days: Vec<SyncWeekday>,
    pub start_minute: u16,
    pub end_minute: u16,
}

impl SyncWindow {
    /// # Errors
    /// Rejects empty/duplicate weekdays, invalid clock values, and equal boundaries.
    pub fn validate(&self) -> Result<()> {
        validate_sync_window(Some(self))
    }
}

/// A stable repository identity and its scheduling preferences.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Repository {
    pub id: u64,
    pub name: String,
    pub path: PathBuf,
    #[serde(default = "enabled")]
    pub automatic: bool,
    #[serde(default)]
    pub interval_minutes: Option<u64>,
    #[serde(default = "enabled")]
    pub push: bool,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notification_policy: Option<NotificationPolicy>,
    #[serde(default = "enabled")]
    pub inherit_sync_window: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync_window: Option<SyncWindow>,
}

fn enabled() -> bool {
    true
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if callback requires &bool"
)]
fn is_disabled(value: &bool) -> bool {
    !value
}

impl Config {
    /// Reads config.toml, creating defaults only when that file does not exist.
    ///
    /// # Errors
    /// Reports malformed configuration, invalid settings, and inaccessible portable storage.
    pub fn load(root: &Path) -> Result<Self> {
        let path = root.join("config.toml");
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let config = Self::default();
                config.save(root)?;
                return Ok(config);
            }
            Err(error) => return Err(error).with_context(|| format!("reading {}", path.display())),
        };
        let mut config: Self = toml::from_str(&text).with_context(|| {
            format!(
                "invalid {}; correct it before starting GitNest",
                path.display()
            )
        })?;
        config.last_repository_id = config.last_repository_id.max(
            config
                .repositories
                .iter()
                .map(|repository| repository.id)
                .max()
                .unwrap_or(0),
        );
        for repository in &mut config.repositories {
            repository.path = resolve_path(root, &repository.path)?;
        }
        config.validate(root)?;
        Ok(config)
    }

    /// Validates the complete snapshot without checking whether worktrees still exist.
    ///
    /// # Errors
    /// Rejects invalid intervals, hotkeys, identities, names, or duplicate normalized paths.
    pub fn validate(&self, root: &Path) -> Result<()> {
        interval(self.settings.interval_minutes)?;
        ensure!(
            (1..=64).contains(&self.settings.max_parallel),
            "maximum concurrent repositories must be between 1 and 64"
        );
        validate_hotkey(&self.settings.hotkey)?;
        validate_sync_window(self.settings.sync_window.as_ref())?;
        ensure!(
            self.last_repository_id
                >= self
                    .repositories
                    .iter()
                    .map(|repository| repository.id)
                    .max()
                    .unwrap_or(0),
            "repository identity high-water mark is invalid"
        );
        let mut ids = HashSet::new();
        let mut paths = HashSet::new();
        for repository in &self.repositories {
            ensure!(
                repository.id != 0 && ids.insert(repository.id),
                "repository IDs must be unique and nonzero"
            );
            ensure!(
                !repository.name.trim().is_empty()
                    && !repository.name.chars().any(char::is_control),
                "repository {} needs a nonempty name without control characters",
                repository.id
            );
            if let Some(minutes) = repository.interval_minutes {
                interval(minutes)?;
            }
            if let Some(branch) = &repository.branch {
                ensure!(
                    !branch.trim().is_empty() && !branch.chars().any(char::is_control),
                    "repository {} has an invalid selected branch",
                    repository.id
                );
            }
            if let Some(group) = &repository.group {
                ensure!(
                    group.trim() == group
                        && (1..=64).contains(&group.chars().count())
                        && !group.chars().any(char::is_control)
                        && !matches!(
                            group.to_ascii_lowercase().as_str(),
                            "all groups" | "ungrouped"
                        ),
                    "repository {} has an invalid group name",
                    repository.id
                );
            }
            validate_sync_window(repository.sync_window.as_ref())?;
            let path = resolve_path(root, &repository.path)?;
            let text = path
                .to_str()
                .context("repository paths must be valid Unicode for config.toml")?;
            ensure!(
                paths.insert(text.to_lowercase()),
                "repository folder is already registered: {}",
                path.display()
            );
        }
        Ok(())
    }

    /// Writes a validated snapshot atomically, storing paths inside the root relatively.
    ///
    /// # Errors
    /// Leaves the old file intact when serialization, writing, or replacement fails.
    pub fn save(&self, root: &Path) -> Result<()> {
        self.save_with_check(root, || Ok(()))
    }

    pub(crate) fn save_with_check(
        &self,
        root: &Path,
        before_replace: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let mut stored = self.clone();
        stored.normalize_repository_groups();
        stored.last_repository_id = stored.last_repository_id.max(
            stored
                .repositories
                .iter()
                .map(|repository| repository.id)
                .max()
                .unwrap_or(0),
        );
        stored.validate(root)?;
        let root = fs::canonicalize(root)
            .with_context(|| format!("opening portable root {}", root.display()))?;
        let path = root.join("config.toml");
        for repository in &mut stored.repositories {
            let absolute = resolve_path(&root, &repository.path)?;
            repository.path = absolute
                .strip_prefix(&root)
                .unwrap_or(&absolute)
                .to_path_buf();
        }
        let text = toml::to_string_pretty(&stored).context("serializing config.toml")?;
        let mut temporary = tempfile::NamedTempFile::new_in(&root).with_context(|| {
            format!("creating temporary configuration beside {}", path.display())
        })?;
        temporary
            .write_all(text.as_bytes())
            .with_context(|| format!("writing {}", path.display()))?;
        temporary
            .as_file()
            .sync_all()
            .with_context(|| format!("flushing {}", path.display()))?;
        before_replace()?;
        temporary
            .persist(&path)
            .map_err(|error| error.error)
            .with_context(|| format!("atomically replacing {}", path.display()))?;
        Ok(())
    }

    /// Returns the automatic interval, or None when either automatic switch is off.
    #[must_use]
    pub fn effective_interval(&self, repository: &Repository) -> Option<Duration> {
        (self.settings.automatic && repository.automatic)
            .then(|| {
                interval(
                    repository
                        .interval_minutes
                        .unwrap_or(self.settings.interval_minutes),
                )
                .ok()
            })
            .flatten()
    }

    #[must_use]
    pub fn effective_sync_window<'a>(
        &'a self,
        repository: &'a Repository,
    ) -> Option<&'a SyncWindow> {
        if repository.inherit_sync_window {
            self.settings.sync_window.as_ref()
        } else {
            repository.sync_window.as_ref()
        }
    }

    #[must_use]
    pub fn effective_notification_policy(&self, repository: &Repository) -> NotificationPolicy {
        repository.notification_policy.unwrap_or_else(|| {
            self.settings.notification_policy.unwrap_or(
                if self.settings.announce_automatic_success {
                    NotificationPolicy::All
                } else {
                    NotificationPolicy::Attention
                },
            )
        })
    }

    #[must_use]
    pub fn global_notification_policy(&self) -> NotificationPolicy {
        self.settings
            .notification_policy
            .unwrap_or(if self.settings.announce_automatic_success {
                NotificationPolicy::All
            } else {
                NotificationPolicy::Attention
            })
    }

    #[must_use]
    pub fn group_names(&self) -> Vec<String> {
        let mut groups: Vec<_> = self
            .repositories
            .iter()
            .filter_map(|repository| repository.group.clone())
            .collect();
        groups.sort_by_key(|group| group.to_lowercase());
        groups.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
        groups
    }

    pub(crate) const fn next_repository_id(&self) -> Option<u64> {
        self.last_repository_id.checked_add(1)
    }

    pub(crate) fn normalize_repository_groups(&mut self) {
        let groups: Vec<String> = self
            .repositories
            .iter()
            .filter_map(|repository| repository.group.clone())
            .collect();
        for repository in &mut self.repositories {
            if let Some(group) = &repository.group
                && let Some(canonical) = groups
                    .iter()
                    .find(|candidate| candidate.eq_ignore_ascii_case(group))
            {
                repository.group = Some(canonical.clone());
            }
        }
    }
}

fn validate_sync_window(window: Option<&SyncWindow>) -> Result<()> {
    let Some(window) = window else {
        return Ok(());
    };
    ensure!(
        !window.days.is_empty()
            && window.days.iter().copied().collect::<HashSet<_>>().len() == window.days.len(),
        "sync windows need at least one unique weekday"
    );
    ensure!(
        window.start_minute < 1440
            && window.end_minute < 1440
            && window.start_minute != window.end_minute,
        "sync window times must be valid and different"
    );
    Ok(())
}

pub fn parse_clock_time(text: &str) -> Result<u16> {
    let (hour, minute) = text.trim().split_once(':').context("time must use HH:MM")?;
    ensure!(hour.len() == 2 && minute.len() == 2, "time must use HH:MM");
    let hour = hour.parse::<u16>().context("hour must be a number")?;
    let minute = minute.parse::<u16>().context("minute must be a number")?;
    ensure!(
        hour < 24 && minute < 60,
        "time must be between 00:00 and 23:59"
    );
    Ok(hour * 60 + minute)
}

#[must_use]
pub fn format_clock_time(minutes: u16) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// Converts whole positive minutes without imposing an arbitrary product limit.
///
/// # Errors
/// Rejects zero, arithmetic overflow, or a deadline outside the platform clock range.
pub fn interval(minutes: u64) -> Result<Duration> {
    ensure!(
        minutes > 0,
        "synchronization interval must be a positive whole number of minutes"
    );
    let seconds = minutes
        .checked_mul(60)
        .context("synchronization interval is too large")?;
    let duration = Duration::from_secs(seconds);
    ensure!(
        Instant::now().checked_add(duration).is_some()
            && SystemTime::now().checked_add(duration).is_some(),
        "synchronization interval exceeds the platform clock range"
    );
    Ok(duration)
}

/// Formats ordinary Windows paths without changing their canonical filesystem representation.
#[must_use]
pub fn display_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    let ordinary = if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        Some(format!(r"\\{unc}"))
    } else if let Some(disk) = text.strip_prefix(r"\\?\") {
        let bytes = disk.as_bytes();
        (bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && bytes[2] == b'\\')
            .then(|| disk.to_owned())
    } else {
        None
    };
    ordinary
        .filter(|value| {
            value.encode_utf16().count() < 260
                && value.split('\\').all(|part| {
                    if part.is_empty() || part.ends_with(':') {
                        return true;
                    }
                    let stem = part.split('.').next().unwrap_or(part).to_ascii_uppercase();
                    !part.ends_with(['.', ' '])
                        && !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                        && !(stem.len() == 4
                            && (stem.starts_with("COM") || stem.starts_with("LPT"))
                            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
                })
        })
        .unwrap_or_else(|| text.into_owned())
}

/// Resolves existing ancestors so symlinks and linked-worktree folder aliases compare correctly.
///
/// # Errors
/// Rejects empty, ambiguous drive-relative paths and unreadable existing ancestors.
pub fn resolve_path(root: &Path, path: &Path) -> Result<PathBuf> {
    ensure!(
        !path.as_os_str().is_empty(),
        "repository folder must not be empty"
    );
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        ensure!(
            !path
                .components()
                .any(|part| matches!(part, Component::Prefix(_) | Component::RootDir)),
            "repository folder must be absolute or relative to the portable root"
        );
        root.join(path)
    };
    let mut normalized = PathBuf::new();
    for part in absolute.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                ensure!(
                    normalized.pop(),
                    "repository folder escapes its filesystem root"
                );
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    ensure!(
        normalized.is_absolute(),
        "portable root must be an absolute folder"
    );
    let mut ancestor = normalized.as_path();
    let mut missing = Vec::new();
    while !ancestor
        .try_exists()
        .with_context(|| format!("checking {}", ancestor.display()))?
    {
        missing.push(
            ancestor
                .file_name()
                .context("repository folder has no existing ancestor")?
                .to_os_string(),
        );
        ancestor = ancestor
            .parent()
            .context("repository folder has no existing ancestor")?;
    }
    let mut result =
        fs::canonicalize(ancestor).with_context(|| format!("resolving {}", ancestor.display()))?;
    for part in missing.iter().rev() {
        result.push(part);
    }
    Ok(result)
}

/// Validates a persisted global hotkey using the runtime's supported Windows chords.
///
/// # Errors
/// Rejects reserved keys, duplicate modifiers, and missing keys or modifiers.
pub fn validate_hotkey(text: &str) -> Result<()> {
    let mut pieces: Vec<_> = text.split('+').map(str::trim).collect();
    let key = pieces.pop().context("hotkey must contain a key")?;
    ensure!(!pieces.is_empty(), "hotkey needs at least one modifier");
    let mut modifiers = HashSet::new();
    for modifier in pieces {
        let modifier = match modifier.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => "ctrl",
            "alt" => "alt",
            "shift" => "shift",
            "win" => "win",
            _ => "",
        };
        ensure!(
            !modifier.is_empty() && modifiers.insert(modifier),
            "hotkey modifiers must be unique Ctrl, Control, Alt, Shift, or Win"
        );
    }
    if key.len() == 1 && key.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Ok(());
    }
    if key
        .to_ascii_uppercase()
        .strip_prefix('F')
        .and_then(|number| number.parse::<u8>().ok())
        .is_some_and(|number| (1..=24).contains(&number) && number != 12)
    {
        return Ok(());
    }
    bail!("hotkey key must be A–Z, 0–9, or F1–F24 except F12")
}

#[cfg(test)]
mod tests;
