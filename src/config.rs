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
        }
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
        self.validate(root)?;
        let root = fs::canonicalize(root)
            .with_context(|| format!("opening portable root {}", root.display()))?;
        let path = root.join("config.toml");
        let mut stored = self.clone();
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
mod tests {
    use super::*;

    #[test]
    fn display_paths_preserves_nonstandard_windows_paths() {
        for (path, expected) in [
            (r"\\?\D:\tmp\hello", r"D:\tmp\hello"),
            (r"\\?\UNC\server\share\repo", r"\\server\share\repo"),
            (r"\\?\D:\資料\hello", r"D:\資料\hello"),
            (r"D:\tmp\hello", r"D:\tmp\hello"),
            (r"\\?\D:\tmp\name. ", r"\\?\D:\tmp\name. "),
            (r"\\?\D:\tmp\NUL.txt", r"\\?\D:\tmp\NUL.txt"),
            (r"\\?\Volume{abc}\repo", r"\\?\Volume{abc}\repo"),
        ] {
            assert_eq!(display_path(Path::new(path)), expected, "{path}");
        }
        let long = format!(r"\\?\D:\{}", "a".repeat(260));
        assert_eq!(display_path(Path::new(&long)), long);
    }

    #[test]
    fn portable_roundtrip_and_failed_save_preserve_file() -> Result<()> {
        let root = tempfile::tempdir_in(std::env::current_dir()?)?;
        let inside = root.path().join("repo");
        fs::create_dir(&inside)?;
        let mut config = Config::load(root.path())?;
        config.repositories.push(Repository {
            id: 1,
            name: "Repo".into(),
            path: fs::canonicalize(inside)?,
            automatic: false,
            interval_minutes: Some(12),
            push: true,
            branch: None,
        });
        config.save(root.path())?;
        let before = fs::read(root.path().join("config.toml"))?;
        assert!(String::from_utf8_lossy(&before).contains("path = \"repo\""));
        assert_eq!(Config::load(root.path())?, config);
        config.settings.interval_minutes = 0;
        assert!(config.save(root.path()).is_err());
        assert_eq!(fs::read(root.path().join("config.toml"))?, before);
        Ok(())
    }

    #[test]
    fn announcement_preference_defaults_off_and_roundtrips() -> Result<()> {
        let root = tempfile::tempdir_in(std::env::current_dir()?)?;
        let mut config = Config::load(root.path())?;
        let path = root.path().join("config.toml");
        assert!(!config.settings.announce_automatic_success);
        assert!(!fs::read_to_string(&path)?.contains("announce_automatic_success"));
        config.settings.announce_automatic_success = true;
        config.save(root.path())?;
        assert!(fs::read_to_string(&path)?.contains("announce_automatic_success = true"));
        assert!(
            Config::load(root.path())?
                .settings
                .announce_automatic_success
        );
        config.settings.announce_automatic_success = false;
        config.save(root.path())?;
        assert!(!fs::read_to_string(path)?.contains("announce_automatic_success"));
        Ok(())
    }

    #[test]
    fn two_way_and_parallel_defaults_are_configurable_and_bounded() -> Result<()> {
        let root = tempfile::tempdir_in(std::env::current_dir()?)?;
        let mut config = Config::load(root.path())?;
        assert!(!config.settings.startup);
        assert!(config.settings.push);
        assert!(config.settings.automatic_updates);
        assert_eq!(config.settings.max_parallel, 16);
        config.repositories.push(Repository {
            id: 1,
            name: "Fixture".into(),
            path: root.path().join("missing"),
            automatic: false,
            interval_minutes: None,
            push: false,
            branch: Some("feature/例".into()),
        });
        config.settings.push = false;
        config.settings.automatic_updates = false;
        config.settings.max_parallel = 64;
        config.save(root.path())?;
        let saved = Config::load(root.path())?;
        assert!(!saved.settings.push);
        assert!(!saved.settings.automatic_updates);
        assert_eq!(saved.settings.max_parallel, 64);
        assert!(!saved.repositories[0].push);
        assert_eq!(saved.repositories[0].branch.as_deref(), Some("feature/例"));
        for invalid in [0, 65] {
            config.settings.max_parallel = invalid;
            assert!(config.validate(root.path()).is_err());
        }
        Ok(())
    }

    #[test]
    fn persisted_hotkey_matches_runtime_validation() -> Result<()> {
        let root = tempfile::tempdir_in(std::env::current_dir()?)?;
        let mut config = Config::default();
        for hotkey in ["Ctrl+Alt+F12", "Ctrl+Ctrl+G", "Ctrl+Control+G", "Ctrl+F25"] {
            config.settings.hotkey = hotkey.into();
            assert!(config.validate(root.path()).is_err(), "{hotkey}");
        }
        for hotkey in ["Ctrl+Alt+G", "Control+Shift+F24"] {
            config.settings.hotkey = hotkey.into();
            assert!(config.validate(root.path()).is_ok(), "{hotkey}");
        }
        Ok(())
    }

    #[test]
    fn malformed_config_is_not_replaced_and_paths_cannot_duplicate() -> Result<()> {
        let root = tempfile::tempdir_in(std::env::current_dir()?)?;
        let path = root.path().join("config.toml");
        fs::write(&path, "not valid = [")?;
        assert!(Config::load(root.path()).is_err());
        assert_eq!(fs::read_to_string(&path)?, "not valid = [");
        let mut config = Config::default();
        for (id, path) in [(1, "."), (2, "x\\..")] {
            config.repositories.push(Repository {
                id,
                name: "Repo".into(),
                path: PathBuf::from(path),
                automatic: true,
                interval_minutes: None,
                push: true,
                branch: None,
            });
        }
        assert!(config.validate(root.path()).is_err());
        assert!(interval(u64::MAX).is_err());
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn readonly_destination_preserves_the_previous_configuration() -> Result<()> {
        let root = tempfile::tempdir_in(std::env::current_dir()?)?;
        let config = Config::load(root.path())?;
        let path = root.path().join("config.toml");
        let before = fs::read(&path)?;
        let original_permissions = fs::metadata(&path)?.permissions();
        let mut readonly = original_permissions.clone();
        readonly.set_readonly(true);
        fs::set_permissions(&path, readonly)?;
        let mut edited = config;
        edited.settings.automatic = false;
        let result = edited.save(root.path());
        fs::set_permissions(&path, original_permissions)?;
        assert!(
            result.is_err(),
            "atomic replacement must not bypass read-only storage"
        );
        assert_eq!(fs::read(&path)?, before);
        Ok(())
    }
}
