use std::fs;
use std::io::{ErrorKind, Write};
use std::path::Path;

#[cfg(not(windows))]
pub(super) fn dispatcher_path(path: &str) -> Result<std::path::PathBuf, String> {
    Ok(path.into())
}

#[cfg(windows)]
pub(super) fn dispatcher_path(path: &str) -> Result<std::path::PathBuf, String> {
    use std::process::Command;
    if !path.starts_with('/') {
        return Ok(path.into());
    }
    let output = Command::new(git_shell()?)
        .args(["-c", "cygpath -w -- \"$1\"", "sh", path])
        .output()
        .map_err(|error| format!("Cannot convert dispatcher path: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "Cannot convert dispatcher path: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let result =
        String::from_utf8(output.stdout).map_err(|_| "Converted hook path is not UTF-8")?;
    Ok(result.trim_end_matches(['\r', '\n']).into())
}

pub(super) fn read_file(path: &Path) -> Result<Vec<u8>, String> {
    check_path(path)?;
    fs::read(path).map_err(|error| format!("Cannot read {}: {error}", path.display()))
}

pub(super) fn install(target: &Path, contents: &[u8]) -> Result<(), String> {
    check_path(target)?;
    match fs::read(target) {
        Ok(existing) if existing == contents => return make_executable(target),
        Ok(_) => {
            return Err(format!(
                "A different hook already exists at {}",
                target.display()
            ));
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(format!("Cannot inspect {}: {error}", target.display())),
    }
    let parent = target.parent().ok_or("Hook path has no parent directory")?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("Cannot create {}: {error}", parent.display()))?;
    check_path(parent)?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent).map_err(|error| {
        format!(
            "Cannot create temporary hook in {}: {error}",
            parent.display()
        )
    })?;
    temporary
        .write_all(contents)
        .and_then(|()| temporary.flush())
        .map_err(|error| format!("Cannot write hook: {error}"))?;
    make_executable(temporary.path())?;
    temporary.persist_noclobber(target).map_err(|error| {
        format!(
            "Cannot install {} without overwriting: {}",
            target.display(),
            error.error
        )
    })?;
    Ok(())
}

pub(super) fn has_existing_hooks(dir: &Path) -> Result<bool, String> {
    check_path(dir)?;
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(format!("Cannot inspect {}: {error}", dir.display())),
    };
    for entry in entries {
        let entry = entry.map_err(|error| format!("Cannot inspect {}: {error}", dir.display()))?;
        if !entry.file_name().to_string_lossy().ends_with(".sample") {
            return Ok(true);
        }
    }
    Ok(false)
}

fn check_path(path: &Path) -> Result<(), String> {
    for part in path.ancestors() {
        if part.as_os_str().is_empty() {
            continue;
        }
        match fs::symlink_metadata(part) {
            Ok(metadata) if is_link(&metadata) => {
                return Err(format!("Refusing linked hook path {}", part.display()));
            }
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(format!("Cannot inspect {}: {error}", part.display())),
        }
    }
    Ok(())
}

#[cfg(windows)]
fn is_link(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & 0x400 != 0
}

#[cfg(not(windows))]
fn is_link(metadata: &fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

#[cfg(unix)]
pub(super) fn make_executable(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    check_path(path)?;
    let mut permissions = fs::metadata(path)
        .map_err(|error| format!("Cannot inspect {}: {error}", path.display()))?
        .permissions();
    permissions.set_mode(permissions.mode() | 0o111);
    fs::set_permissions(path, permissions)
        .map_err(|error| format!("Cannot make {} executable: {error}", path.display()))
}

#[cfg(windows)]
pub(super) fn make_executable(path: &Path) -> Result<(), String> {
    use std::process::Command;
    check_path(path)?;
    let output = Command::new(git_shell()?)
        .args(["-c", "chmod +x \"$1\"", "sh"])
        .arg(path)
        .output()
        .map_err(|error| format!("Cannot make {} executable: {error}", path.display()))?;
    if !output.status.success() {
        return Err(format!(
            "Cannot make {} executable: {}",
            path.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn git_shell() -> Result<std::path::PathBuf, String> {
    use std::path::PathBuf;
    use std::process::Command;
    let output = Command::new("git")
        .arg("--exec-path")
        .output()
        .map_err(|error| format!("Cannot locate Git's shell: {error}"))?;
    if !output.status.success() {
        return Err("Cannot locate Git's shell".into());
    }
    let exec_path =
        String::from_utf8(output.stdout).map_err(|_| "Git returned a non-UTF-8 path")?;
    let exec_path = PathBuf::from(exec_path.trim_end_matches(['\r', '\n']));
    Ok(exec_path
        .ancestors()
        .nth(3)
        .ok_or("Cannot locate Git's shell")?
        .join("bin")
        .join("sh.exe"))
}
