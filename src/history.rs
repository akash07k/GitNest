//! Bounded, redacted synchronization history stored beside portable configuration.

use crate::{
    config::Repository,
    git::{FailureDetail, Outcome},
    logging,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::SystemTime,
};

pub const RECORDS_PER_REPOSITORY: usize = 100;
const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_TEXT_BYTES: usize = 8 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryOrigin {
    Manual,
    Automatic,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryRecord {
    pub repository_id: u64,
    pub repository_name: String,
    pub group: Option<String>,
    pub attempted_at: u64,
    pub automatic: bool,
    pub status: String,
    pub message: String,
    pub duration_ms: u64,
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub push_target: Option<String>,
    pub failure_category: Option<String>,
    pub suggested_action: Option<String>,
    pub technical: Option<String>,
}

impl HistoryRecord {
    pub fn from_outcome(repository: &Repository, origin: HistoryOrigin, outcome: &Outcome) -> Self {
        let failure = outcome.failure.as_ref();
        Self {
            repository_id: repository.id,
            repository_name: bounded(&repository.name),
            group: repository.group.as_deref().map(bounded),
            attempted_at: outcome
                .last_attempt
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_or(0, |duration| duration.as_secs()),
            automatic: origin == HistoryOrigin::Automatic,
            status: outcome.status.to_string(),
            message: bounded(&outcome.message),
            duration_ms: u64::try_from(outcome.duration.as_millis()).unwrap_or(u64::MAX),
            branch: outcome.branch.as_deref().map(bounded),
            upstream: outcome.upstream.as_deref().map(bounded),
            push_target: outcome.push_target.as_deref().map(bounded),
            failure_category: failure.map(|detail| format!("{:?}", detail.category)),
            suggested_action: failure.map(|detail| bounded(&detail.action)),
            technical: failure.and_then(technical),
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
struct HistoryFile {
    #[serde(default)]
    records: Vec<HistoryRecord>,
}

#[derive(Debug)]
pub struct HistoryStore {
    path: Option<PathBuf>,
    records: Vec<HistoryRecord>,
}

impl HistoryStore {
    /// Loads and sanitizes the stored history for the current repositories.
    ///
    /// # Errors
    /// Reports invalid, oversized, unreadable, or unwritable history.
    pub fn load(root: &Path, repositories: &[Repository]) -> Result<Self> {
        let path = root.join("history.toml");
        let text = match fs::metadata(&path) {
            Ok(metadata) => {
                ensure!(
                    metadata.len() <= MAX_FILE_BYTES,
                    "history file exceeds the {MAX_FILE_BYTES} byte limit"
                );
                fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self {
                    path: Some(path),
                    records: Vec::new(),
                });
            }
            Err(error) => {
                return Err(error).with_context(|| format!("reading {}", path.display()));
            }
        };
        let mut file: HistoryFile =
            toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
        let original = file.records.clone();
        for record in &mut file.records {
            sanitize(record);
        }
        retain_repositories(&mut file.records, repositories);
        let store = Self {
            path: Some(path),
            records: file.records,
        };
        if store.records != original {
            store.save()?;
        }
        Ok(store)
    }

    #[must_use]
    pub fn unavailable() -> Self {
        Self {
            path: None,
            records: Vec::new(),
        }
    }

    #[must_use]
    pub fn records(&self) -> &[HistoryRecord] {
        &self.records
    }

    /// Appends a history record and persists the retained records.
    ///
    /// # Errors
    /// Reports serialization or persistence failures.
    pub fn append(&mut self, record: &HistoryRecord) -> Result<()> {
        self.records.push(record.clone());
        retain_repository(&mut self.records, record.repository_id);
        let result = self.save();
        if result.is_err() {
            self.path = None;
        }
        result
    }

    /// Removes records for repositories that are no longer registered.
    ///
    /// # Errors
    /// Reports serialization or persistence failures.
    pub fn retain_repositories(&mut self, repositories: &[Repository]) -> Result<()> {
        retain_repositories(&mut self.records, repositories);
        let result = self.save();
        if result.is_err() {
            self.path = None;
        }
        result
    }

    fn save(&self) -> Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let root = path
            .parent()
            .context("history file has no containing folder")?;
        let text = toml::to_string_pretty(&HistoryFile {
            records: self.records.clone(),
        })
        .context("serializing history.toml")?;
        ensure!(
            text.len() <= usize::try_from(MAX_FILE_BYTES)?,
            "history file exceeds the {MAX_FILE_BYTES} byte limit"
        );
        let mut temporary =
            tempfile::NamedTempFile::new_in(root).context("creating temporary history file")?;
        temporary
            .write_all(text.as_bytes())
            .context("writing temporary history file")?;
        temporary
            .as_file()
            .sync_all()
            .context("flushing temporary history file")?;
        temporary
            .persist(path)
            .map_err(|error| error.error)
            .with_context(|| format!("atomically replacing {}", path.display()))?;
        Ok(())
    }
}

fn retain_repositories(records: &mut Vec<HistoryRecord>, repositories: &[Repository]) {
    records.retain(|record| {
        repositories
            .iter()
            .any(|repository| repository.id == record.repository_id)
    });
    for repository in repositories {
        retain_repository(records, repository.id);
    }
}

fn retain_repository(records: &mut Vec<HistoryRecord>, repository_id: u64) {
    let mut seen = 0;
    let mut remove = Vec::new();
    for (index, record) in records.iter().enumerate().rev() {
        if record.repository_id == repository_id {
            seen += 1;
            if seen > RECORDS_PER_REPOSITORY {
                remove.push(index);
            }
        }
    }
    for index in remove {
        records.remove(index);
    }
}

fn technical(failure: &FailureDetail) -> Option<String> {
    let text = bounded(&failure.technical);
    (!text.is_empty()).then_some(text)
}

fn sanitize(record: &mut HistoryRecord) {
    record.repository_name = bounded(&record.repository_name);
    record.group = record.group.as_deref().map(bounded);
    record.status = bounded(&record.status);
    record.message = bounded(&record.message);
    record.branch = record.branch.as_deref().map(bounded);
    record.upstream = record.upstream.as_deref().map(bounded);
    record.push_target = record.push_target.as_deref().map(bounded);
    record.failure_category = record.failure_category.as_deref().map(bounded);
    record.suggested_action = record.suggested_action.as_deref().map(bounded);
    record.technical = record.technical.as_deref().map(bounded);
}

fn bounded(text: &str) -> String {
    let text = redact_private_locations(&logging::redact(text.trim()));
    if text.len() <= MAX_TEXT_BYTES {
        return text;
    }
    let mut boundary = MAX_TEXT_BYTES;
    while !text.is_char_boundary(boundary) {
        boundary -= 1;
    }
    format!("{}\n[detail truncated]", &text[..boundary])
}

fn redact_private_locations(text: &str) -> String {
    let mut redacted = text.to_owned();
    loop {
        let start = redacted.as_bytes().windows(3).position(|window| {
            window[0].is_ascii_alphabetic() && window[1] == b':' && window[2] == b'\\'
        });
        let Some(start) = start else {
            break;
        };
        let end = redacted[start..]
            .find(['\r', '\n'])
            .map_or(redacted.len(), |offset| start + offset);
        redacted.replace_range(start..end, "[local path]");
    }
    for prefix in ["\\\\?\\", "\\\\"] {
        while let Some(start) = redacted.find(prefix) {
            let end = redacted[start..]
                .find(['\r', '\n'])
                .map_or(redacted.len(), |offset| start + offset);
            redacted.replace_range(start..end, "[local path]");
        }
    }
    for prefix in ["/Users/", "/home/", "/tmp/"] {
        while let Some(start) = redacted.find(prefix) {
            let end = redacted[start..]
                .find(|character: char| {
                    character.is_whitespace() || matches!(character, '"' | '\'' | ';')
                })
                .map_or(redacted.len(), |offset| start + offset);
            redacted.replace_range(start..end, "[local path]");
        }
    }
    redacted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retention_is_per_repository_and_preserves_newest() {
        let mut records = Vec::new();
        for id in [1, 2] {
            for index in 0..(RECORDS_PER_REPOSITORY + 2) {
                records.push(record(id, index));
            }
        }
        retain_repository(&mut records, 1);
        assert_eq!(
            records
                .iter()
                .filter(|record| record.repository_id == 1)
                .count(),
            RECORDS_PER_REPOSITORY
        );
        assert_eq!(
            records
                .iter()
                .filter(|record| record.repository_id == 1)
                .map(|record| record.attempted_at)
                .min(),
            Some(2)
        );
    }

    #[test]
    fn bounded_redacts_credentials() {
        let value = bounded("https://user:secret@github.com/owner/repo?token=hidden");
        assert!(!value.contains("secret"));
        assert!(!value.contains("hidden"));
    }

    #[test]
    fn bounded_redacts_local_build_paths() {
        let windows = bounded(r"repository folder is missing: Z:\fixtures\repo");
        assert_eq!(windows, "repository folder is missing: [local path]");
        let unix = bounded("repository folder is missing: /tmp/repo");
        assert_eq!(unix, "repository folder is missing: [local path]");
    }

    #[test]
    fn history_persists_and_malformed_input_is_nonfatal_to_caller() -> Result<()> {
        let root = tempfile::tempdir_in(std::env::current_dir()?)?;
        let repository = repository(1);
        let mut history = HistoryStore::load(root.path(), std::slice::from_ref(&repository))?;
        history.append(&record(1, 10))?;
        let loaded = HistoryStore::load(root.path(), &[repository])?;
        assert_eq!(loaded.records(), &[record(1, 10)]);
        fs::write(root.path().join("history.toml"), "[broken")?;
        assert!(HistoryStore::load(root.path(), &[]).is_err());
        Ok(())
    }

    #[test]
    fn loading_sanitizes_and_persists_pruned_history() -> Result<()> {
        let root = tempfile::tempdir_in(std::env::current_dir()?)?;
        fs::write(
            root.path().join("history.toml"),
            r#"
[[records]]
repository_id = 1
repository_name = "Repo 1"
attempted_at = 1
automatic = false
status = "Failed"
message = "https://user:secret@github.com/owner/repo?token=hidden"
duration_ms = 1

[[records]]
repository_id = 2
repository_name = "Repo 2"
attempted_at = 2
automatic = false
status = "Failed"
message = "failed"
duration_ms = 1
"#,
        )?;
        let loaded = HistoryStore::load(root.path(), &[repository(1)])?;
        assert_eq!(loaded.records().len(), 1);
        assert!(!loaded.records()[0].message.contains("secret"));
        let reparsed = HistoryStore::load(root.path(), &[repository(1)])?;
        assert_eq!(reparsed.records(), loaded.records());
        Ok(())
    }

    fn repository(id: u64) -> Repository {
        Repository {
            id,
            name: format!("Repo {id}"),
            path: PathBuf::from(format!("repo-{id}")),
            automatic: true,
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

    fn record(repository_id: u64, attempted_at: usize) -> HistoryRecord {
        HistoryRecord {
            repository_id,
            repository_name: format!("Repo {repository_id}"),
            group: None,
            attempted_at: u64::try_from(attempted_at).expect("fixture time fits"),
            automatic: false,
            status: "Updated".into(),
            message: "updated".into(),
            duration_ms: 1,
            branch: None,
            upstream: None,
            push_target: None,
            failure_category: None,
            suggested_action: None,
            technical: None,
        }
    }
}
