//! Portable TOML lists of existing repository registrations.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::config::{Config, NotificationPolicy, Repository, SyncMode, SyncWindow};

const FORMAT_VERSION: u32 = 1;
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepositoryEntry {
    pub name: String,
    pub path: PathBuf,
    pub automatic: bool,
    pub interval_minutes: Option<u64>,
    pub push: bool,
    pub sync_mode: Option<SyncMode>,
    pub branch: Option<String>,
    pub group: Option<String>,
    pub notification_policy: Option<NotificationPolicy>,
    pub inherit_sync_window: bool,
    pub sync_window: Option<SyncWindow>,
}

impl From<&Repository> for RepositoryEntry {
    fn from(repository: &Repository) -> Self {
        Self {
            name: repository.name.clone(),
            path: repository.path.clone(),
            automatic: repository.automatic,
            interval_minutes: repository.interval_minutes,
            push: repository.push,
            sync_mode: repository.sync_mode,
            branch: repository.branch.clone(),
            group: repository.group.clone(),
            notification_policy: repository.notification_policy,
            inherit_sync_window: repository.inherit_sync_window,
            sync_window: repository.sync_window.clone(),
        }
    }
}

impl RepositoryEntry {
    #[must_use]
    pub fn discovered(path: PathBuf) -> Self {
        let name = path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("Repository")
            .to_owned();
        Self {
            name,
            path,
            automatic: false,
            interval_minutes: None,
            push: true,
            sync_mode: None,
            branch: None,
            group: None,
            notification_policy: None,
            inherit_sync_window: true,
            sync_window: None,
        }
    }

    #[must_use]
    pub fn into_repository(self, id: u64) -> Repository {
        Repository {
            id,
            name: self.name,
            path: self.path,
            automatic: self.automatic,
            interval_minutes: self.interval_minutes,
            push: self.push,
            sync_mode: self.sync_mode,
            branch: self.branch,
            group: self.group,
            notification_policy: self.notification_policy,
            inherit_sync_window: self.inherit_sync_window,
            sync_window: self.sync_window,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepositoryList {
    pub version: u32,
    pub repositories: Vec<RepositoryEntry>,
}

impl RepositoryList {
    #[must_use]
    pub fn from_config(config: &Config) -> Self {
        Self {
            version: FORMAT_VERSION,
            repositories: config
                .repositories
                .iter()
                .map(RepositoryEntry::from)
                .collect(),
        }
    }

    /// Reads a bounded, versioned list without changing `GitNest` or repository files.
    ///
    /// # Errors
    /// Reports invalid, unsupported, oversized, or unreadable lists.
    pub fn read(path: &Path) -> Result<Self> {
        let file = std::fs::File::open(path)
            .with_context(|| format!("opening repository list {}", path.display()))?;
        let mut bytes = Vec::new();
        file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= MAX_FILE_BYTES,
            "repository list is too large"
        );
        let text = std::str::from_utf8(&bytes).context("repository list is not UTF-8")?;
        let list: Self = toml::from_str(text).context("parsing repository list")?;
        ensure!(
            list.version == FORMAT_VERSION,
            "unsupported repository list version {}",
            list.version
        );
        ensure!(
            list.repositories
                .iter()
                .all(|repository| repository.path.is_absolute()),
            "repository list paths must be absolute"
        );
        Ok(list)
    }

    /// Atomically writes the list without replacing `GitNest`'s own configuration or history.
    ///
    /// # Errors
    /// Reports invalid destinations or file I/O failures.
    pub fn write(&self, root: &Path, path: &Path) -> Result<()> {
        let destination = crate::config::resolve_path(root, path)?;
        for protected in ["config.toml", "history.toml"] {
            let protected = crate::config::resolve_path(root, &root.join(protected))?;
            ensure!(
                !destination
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&protected.to_string_lossy()),
                "cannot export over GitNest configuration or history"
            );
        }
        let parent = destination.parent().context("export path has no parent")?;
        let text = toml::to_string_pretty(self).context("serializing repository list")?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)
            .with_context(|| format!("creating export in {}", parent.display()))?;
        temp.write_all(text.as_bytes())
            .context("writing repository list")?;
        temp.as_file()
            .sync_all()
            .context("flushing repository list")?;
        temp.persist(&destination)
            .map_err(|error| error.error)
            .with_context(|| format!("saving repository list {}", destination.display()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_round_trips_settings_and_protects_application_files() -> Result<()> {
        let root = tempfile::tempdir_in(std::env::current_dir()?)?;
        let mut entry = RepositoryEntry::discovered(root.path().join("repo"));
        entry.automatic = true;
        entry.name = "Example".into();
        entry.push = false;
        entry.interval_minutes = Some(30);
        entry.branch = Some("main".into());
        let list = RepositoryList {
            version: FORMAT_VERSION,
            repositories: vec![entry],
        };
        let destination = root.path().join("list.toml");
        list.write(root.path(), &destination)?;
        assert_eq!(RepositoryList::read(&destination)?, list);
        for protected in ["config.toml", "history.toml"] {
            let path = root.path().join(protected);
            std::fs::write(&path, "original")?;
            assert!(list.write(root.path(), &path).is_err());
            assert_eq!(std::fs::read_to_string(path)?, "original");
        }
        Ok(())
    }

    #[test]
    fn list_rejects_malformed_versions_relative_paths_and_oversized_input() -> Result<()> {
        let root = tempfile::tempdir_in(std::env::current_dir()?)?;
        let path = root.path().join("list.toml");
        for text in [
            "[broken",
            "version = 2\nrepositories = []\n",
            "version = 1\n[[repositories]]\nname = 'a'\npath = 'relative'\nautomatic = false\npush = true\ninherit_sync_window = true\n",
        ] {
            std::fs::write(&path, text)?;
            assert!(RepositoryList::read(&path).is_err(), "{text}");
        }
        let file = std::fs::File::create(&path)?;
        file.set_len(MAX_FILE_BYTES + 1)?;
        assert!(RepositoryList::read(&path).is_err());
        Ok(())
    }
}
