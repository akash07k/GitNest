use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use super::{
    EXCLUDED_DIRS, Exception, Violation, check_content, finish, is_non_source, validate_exceptions,
};

/// Checks the exact stage-zero Git index, including newly added source files.
///
/// # Errors
///
/// Returns an error for invalid exceptions, Git failures, unmerged entries,
/// symbolic links, or invalid source content.
pub fn check_staged(root: &Path, exceptions: &[Exception]) -> Result<Vec<Violation>, String> {
    let exception_paths = validate_exceptions(exceptions)?;
    let output = git(root, &["ls-files", "--stage", "--full-name", "-z"])?;
    let mut violations = Vec::new();
    let mut used = HashSet::new();
    for record in output
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
    {
        let separator = record
            .iter()
            .position(|byte| *byte == b'\t')
            .ok_or("Invalid Git index entry")?;
        let header =
            std::str::from_utf8(&record[..separator]).map_err(|_| "Invalid Git index header")?;
        let path = std::str::from_utf8(&record[separator + 1..])
            .map_err(|_| "Git returned a non-UTF-8 path")?;
        let path = PathBuf::from(path);
        if path.as_os_str().is_empty()
            || !path
                .components()
                .all(|component| matches!(component, Component::Normal(_)))
        {
            return Err(format!("Invalid Git index path: {}", path.display()));
        }
        let parts: Vec<_> = header.split_whitespace().collect();
        if parts.len() != 3 || parts[2] != "0" {
            return Err(format!(
                "Unmerged or invalid Git index entry: {}",
                path.display()
            ));
        }
        if path.parent().is_some_and(|parent| {
            parent.components().any(|component| match component {
                Component::Normal(name) => EXCLUDED_DIRS.iter().any(|excluded| name == *excluded),
                _ => false,
            })
        }) {
            continue;
        }
        match parts[0] {
            "100644" | "100755" => {}
            "120000" => return Err(format!("Cannot check symbolic link: {}", path.display())),
            _ => return Err(format!("Unsupported Git index entry: {}", path.display())),
        }
        if is_non_source(&path) {
            continue;
        }
        let object = parts[1];
        if !matches!(object.len(), 40 | 64) || !object.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(format!("Invalid Git object ID: {}", path.display()));
        }
        let content = git(root, &["cat-file", "blob", object])?;
        check_content(&path, &content, exceptions, &mut used, &mut violations)?;
    }
    finish(&exception_paths, &used, &mut violations)?;
    Ok(violations)
}

fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let output = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|error| format!("Cannot run Git: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "Git {} failed: {}",
            args[0],
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(output.stdout)
}
