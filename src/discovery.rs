//! Cancellable discovery of existing repository roots.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::git::{Cancellation, Git};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CandidateStatus {
    Available,
    AlreadyRegistered,
    Unsupported(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub path: PathBuf,
    pub status: CandidateStatus,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScanReport {
    pub repositories: Vec<Candidate>,
    pub issues: Vec<String>,
    pub cancelled: bool,
}

/// Finds repository roots without descending into them or following directory links.
///
/// # Errors
/// Reports an inaccessible or invalid starting directory.
pub fn scan(
    root: &Path,
    registered: &[PathBuf],
    git: &Git,
    cancellation: &Cancellation,
    mut progress: impl FnMut(&Path),
) -> Result<ScanReport> {
    let root = std::fs::canonicalize(root)
        .with_context(|| format!("opening discovery folder {}", root.display()))?;
    anyhow::ensure!(
        root.is_dir(),
        "discovery path is not a folder: {}",
        root.display()
    );
    let registered: HashSet<_> = registered.iter().map(|path| path_key(path)).collect();
    let mut report = ScanReport::default();
    let mut pending = vec![root];
    while let Some(path) = pending.pop() {
        if cancellation.is_cancelled() {
            report.cancelled = true;
            break;
        }
        progress(&path);
        match std::fs::symlink_metadata(path.join(".git")) {
            Ok(_) => {
                let result = git.worktree(&path, cancellation);
                if cancellation.is_cancelled() {
                    report.cancelled = true;
                    break;
                }
                let (path, status) = match result {
                    Ok(path) => {
                        let status = if registered.contains(&path_key(&path)) {
                            CandidateStatus::AlreadyRegistered
                        } else {
                            CandidateStatus::Available
                        };
                        (path, status)
                    }
                    Err(error) => (path, CandidateStatus::Unsupported(format!("{error:#}"))),
                };
                report.repositories.push(Candidate { path, status });
                continue;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                report
                    .issues
                    .push(format!("checking {}: {error}", path.display()));
                continue;
            }
        }
        if path.join("HEAD").is_file()
            && path.join("config").is_file()
            && path.join("objects").is_dir()
            && path.join("refs").is_dir()
        {
            match git.is_bare_root(&path, cancellation) {
                Ok(true) => {
                    report.repositories.push(Candidate {
                        path,
                        status: CandidateStatus::Unsupported(
                            "Bare repositories cannot be synchronized".into(),
                        ),
                    });
                    continue;
                }
                Ok(false) => {}
                Err(_) if cancellation.is_cancelled() => {
                    report.cancelled = true;
                    break;
                }
                Err(error) => report
                    .issues
                    .push(format!("checking {}: {error:#}", path.display())),
            }
        }
        let entries = match std::fs::read_dir(&path) {
            Ok(entries) => entries,
            Err(error) => {
                report
                    .issues
                    .push(format!("reading {}: {error}", path.display()));
                continue;
            }
        };
        let mut children = Vec::new();
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    report
                        .issues
                        .push(format!("reading {}: {error}", path.display()));
                    continue;
                }
            };
            let child = entry.path();
            let metadata = match std::fs::symlink_metadata(&child) {
                Ok(metadata) => metadata,
                Err(error) => {
                    report
                        .issues
                        .push(format!("checking {}: {error}", child.display()));
                    continue;
                }
            };
            if is_link(&metadata) {
                report
                    .issues
                    .push(format!("skipped link: {}", child.display()));
            } else if metadata.is_dir() {
                children.push(child);
            }
        }
        children.sort();
        pending.extend(children.into_iter().rev());
    }
    Ok(report)
}

fn path_key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

fn is_link(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::ensure;

    fn git(directory: &Path, args: &[&str]) -> Result<()> {
        let output = std::process::Command::new("git")
            .current_dir(directory)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "NUL")
            .args(args)
            .output()?;
        ensure!(
            output.status.success(),
            "fixture git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(())
    }

    #[test]
    fn scans_worktrees_without_entering_repositories_or_following_links() -> Result<()> {
        let temp = tempfile::tempdir_in(std::env::current_dir()?)?;
        let root = temp.path();
        let source = root.join("source");
        std::fs::create_dir(&source)?;
        git(&source, &["init", "-b", "main"])?;
        git(&source, &["config", "user.name", "GitNest Test"])?;
        git(&source, &["config", "user.email", "test@example.invalid"])?;
        git(&source, &["config", "commit.gpgSign", "false"])?;
        git(
            &source,
            &[
                "remote",
                "add",
                "origin",
                "https://github.com/test/test.git",
            ],
        )?;
        git(&source, &["commit", "--allow-empty", "-m", "fixture"])?;
        git(&source, &["worktree", "add", "-b", "linked", "../linked"])?;
        let nested = source.join("nested");
        std::fs::create_dir(&nested)?;
        git(&nested, &["init"])?;
        let unsupported = root.join("unsupported");
        std::fs::create_dir(&unsupported)?;
        git(&unsupported, &["init"])?;
        git(root, &["init", "--bare", "bare.git"])?;
        #[cfg(windows)]
        {
            let output = std::process::Command::new("cmd.exe")
                .args(["/c", "mklink", "/J"])
                .arg(root.join("junction"))
                .arg(root)
                .output()?;
            ensure!(
                output.status.success(),
                "creating junction: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        #[cfg(not(windows))]
        std::os::unix::fs::symlink(root, root.join("junction"))?;

        let registered = std::fs::canonicalize(&source)?;
        let report = scan(
            root,
            std::slice::from_ref(&registered),
            &Git::discover()?,
            &Cancellation::new(),
            |_| {},
        )?;
        assert_eq!(report.repositories.len(), 4);
        assert!(report.repositories.iter().any(|candidate| {
            candidate.path == registered && candidate.status == CandidateStatus::AlreadyRegistered
        }));
        assert!(report.repositories.iter().any(|candidate| {
            candidate.path.ends_with("linked") && candidate.status == CandidateStatus::Available
        }));
        assert!(report.repositories.iter().any(|candidate| {
            candidate.path.ends_with("unsupported")
                && matches!(candidate.status, CandidateStatus::Unsupported(_))
        }));
        assert!(report.repositories.iter().any(|candidate| {
                candidate.path.ends_with("bare.git")
                    && matches!(&candidate.status, CandidateStatus::Unsupported(reason) if reason.contains("Bare"))
            }));
        assert!(report.issues.iter().any(|issue| issue.contains("junction")));
        assert!(!report.cancelled);
        Ok(())
    }

    #[test]
    fn scan_respects_cancellation() -> Result<()> {
        let root = tempfile::tempdir_in(std::env::current_dir()?)?;
        std::fs::create_dir(root.path().join("child"))?;
        let cancellation = Cancellation::new();
        let report = scan(root.path(), &[], &Git::discover()?, &cancellation, |_| {
            let _ = cancellation.cancel();
        })?;
        assert!(report.cancelled);
        assert!(report.repositories.is_empty());
        Ok(())
    }
}
