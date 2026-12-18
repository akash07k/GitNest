//! Velopack update checks shared by installed and portable `GitNest` builds.

use anyhow::{Context, Result, anyhow};
use std::path::{Path, PathBuf};
use velopack::{
    UpdateCheck, UpdateManager,
    locator::{LocationContext, auto_locate_app_manifest},
    sources::{GithubSource, NoneSource},
};

const REPOSITORY: &str = "https://github.com/akash07k/GitNest";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Unmanaged,
    Current,
    Available {
        version: String,
        release_notes: String,
    },
}

/// Selects the persistent storage root for the running Velopack build.
///
/// # Errors
/// Returns an error when the executable has no parent or installed user storage is unavailable.
pub fn storage_root(executable: &Path) -> Result<PathBuf> {
    let portable = executable
        .parent()
        .context("executable has no parent folder")?
        .to_path_buf();
    let manager = UpdateManager::new(NoneSource {}, None, None);
    match manager {
        Ok(manager) if !manager.get_is_portable() => {
            let local = std::env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .ok_or_else(|| anyhow!("LOCALAPPDATA is unavailable"))?;
            Ok(local.join("GitNest"))
        }
        Ok(_) => Ok(find_portable_root(&portable).unwrap_or(portable)),
        Err(velopack::Error::NotInstalled(_)) => Ok(portable),
        Err(error) => Err(error.into()),
    }
}

fn find_portable_root(executable_directory: &Path) -> Option<PathBuf> {
    executable_directory
        .ancestors()
        .take(4)
        .find(|path| path.join(".portable").is_file())
        .map(Path::to_path_buf)
}

/// Checks GitHub Releases for a newer stable `GitNest` release.
///
/// # Errors
/// Returns an error when the release feed cannot be read or decoded.
pub fn check() -> Result<Status> {
    let manager = manager()?;
    let Some(manager) = manager else {
        return Ok(Status::Unmanaged);
    };
    Ok(
        match manager
            .check_for_updates()
            .context("checking GitHub Releases")?
        {
            UpdateCheck::UpdateAvailable(update) => Status::Available {
                version: update.TargetFullRelease.Version.clone(),
                release_notes: normalize_release_notes(&update.TargetFullRelease.NotesMarkdown),
            },
            UpdateCheck::RemoteIsEmpty | UpdateCheck::NoUpdateAvailable => Status::Current,
        },
    )
}

fn normalize_release_notes(notes: &str) -> String {
    const LIMIT: usize = 64 * 1024;
    let notes = notes.trim();
    if notes.is_empty() {
        return "Release notes are not available for this version.".into();
    }
    if notes.len() <= LIMIT {
        return notes.to_owned();
    }
    let mut boundary = LIMIT;
    while !notes.is_char_boundary(boundary) {
        boundary -= 1;
    }
    format!("{}\n\n[Release notes truncated]", &notes[..boundary])
}

/// Downloads an available release and asks Velopack to apply it after exit.
///
/// # Errors
/// Returns an error when no update is available or download/apply preparation fails.
pub fn download_and_wait_for_restart() -> Result<String> {
    let manager = manager()?.ok_or_else(|| anyhow!("this copy is not a Velopack release"))?;
    let update = match manager
        .check_for_updates()
        .context("checking GitHub Releases")?
    {
        UpdateCheck::UpdateAvailable(update) => update,
        UpdateCheck::RemoteIsEmpty | UpdateCheck::NoUpdateAvailable => {
            return Err(anyhow!("GitNest is already up to date"));
        }
    };
    let version = update.TargetFullRelease.Version.clone();
    manager
        .download_updates(&update, None)
        .context("downloading the GitNest update")?;
    manager
        .wait_exit_then_apply_updates(&*update, false, true, Vec::<String>::new())
        .context("preparing the GitNest update")?;
    Ok(version)
}

fn manager() -> Result<Option<UpdateManager>> {
    let locator = match auto_locate_app_manifest(LocationContext::FromCurrentExe) {
        Ok(locator) => locator,
        Err(velopack::Error::NotInstalled(_)) => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if let Err(error) = prepare_packages_directory(&locator.get_packages_dir()) {
        log::warn!("unable to prepare update packages directory: {error:#}");
    }
    let source = GithubSource::new(REPOSITORY, None, false);
    match UpdateManager::new(source, None, None) {
        Ok(manager) => Ok(Some(manager)),
        Err(velopack::Error::NotInstalled(_)) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn prepare_packages_directory(path: &Path) -> Result<()> {
    std::fs::create_dir_all(path)
        .with_context(|| format!("creating update packages directory {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_data_root_uses_velopack_root_not_replaceable_current_folder() -> Result<()> {
        let root = tempfile::tempdir_in(std::env::current_dir()?)?;
        std::fs::write(root.path().join(".portable"), "")?;
        let current = root.path().join("current");
        std::fs::create_dir(&current)?;
        assert_eq!(
            find_portable_root(&current),
            Some(root.path().to_path_buf())
        );
        Ok(())
    }

    #[test]
    fn release_notes_are_bounded_and_have_an_empty_fallback() {
        assert_eq!(
            normalize_release_notes("  \n"),
            "Release notes are not available for this version."
        );
        let notes = "é".repeat(40_000);
        let normalized = normalize_release_notes(&notes);
        assert!(normalized.ends_with("[Release notes truncated]"));
        assert!(normalized.len() < notes.len());
        assert!(normalized.starts_with("éé"));
    }

    #[test]
    fn packages_directory_is_prepared_and_errors_are_reported() -> Result<()> {
        let root = tempfile::tempdir_in(std::env::current_dir()?)?;
        let packages = root.path().join("packages");
        prepare_packages_directory(&packages)?;
        assert!(packages.is_dir());
        prepare_packages_directory(&packages)?;
        let file = root.path().join("not-a-directory");
        std::fs::write(&file, "")?;
        let error = prepare_packages_directory(&file).expect_err("file is not a directory");
        assert!(format!("{error:#}").contains("creating update packages directory"));
        Ok(())
    }
}
