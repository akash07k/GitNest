use std::{
    collections::HashSet,
    fs,
    path::{Component, Path, PathBuf},
};

mod dispatcher;
mod staged;
pub use dispatcher::original_hook;
pub use staged::check_staged;

const DEFAULT_LIMIT: usize = 600;
const EXCLUDED_DIRS: &[&str] = &[
    ".git",
    ".agents",
    ".config",
    ".copilot",
    "node_modules",
    "target",
    "dist",
    "coverage",
    ".cache",
    "vendor",
    "Releases",
];
const NON_SOURCE_EXTENSIONS: &[&str] = &[
    "json", "json5", "toml", "yaml", "yml", "md", "lock", "txt", "png", "jpg", "jpeg", "gif",
    "webp", "svg", "ico", "icns", "woff", "woff2", "ttf", "otf", "wav", "zip", "nupkg",
];

#[derive(Debug)]
pub struct Exception {
    pub path: PathBuf,
    pub max_lines: usize,
    pub reason: String,
}

#[derive(Debug)]
pub struct Violation {
    pub path: PathBuf,
    pub lines: usize,
    pub max_lines: usize,
}

pub fn check_tree(root: &Path, exceptions: &[Exception]) -> Result<Vec<Violation>, String> {
    let exception_paths = validate_exceptions(exceptions)?;
    let mut violations = Vec::new();
    let mut used = HashSet::new();
    visit(root, root, exceptions, &mut used, &mut violations)?;
    finish(&exception_paths, &used, &mut violations)?;
    Ok(violations)
}

fn validate_exceptions(exceptions: &[Exception]) -> Result<HashSet<PathBuf>, String> {
    let mut exception_paths = HashSet::new();
    for exception in exceptions {
        let valid_path = !exception.path.as_os_str().is_empty()
            && exception
                .path
                .components()
                .all(|component| matches!(component, Component::Normal(_)))
            && !exception.path.to_string_lossy().contains(['*', '?']);
        if !valid_path
            || exception.max_lines <= DEFAULT_LIMIT
            || exception.reason.trim().is_empty()
            || !exception_paths.insert(exception.path.clone())
        {
            return Err(format!(
                "Invalid line-limit exception: {}",
                exception.path.display()
            ));
        }
    }

    Ok(exception_paths)
}

fn finish(
    exception_paths: &HashSet<PathBuf>,
    used: &HashSet<PathBuf>,
    violations: &mut [Violation],
) -> Result<(), String> {
    if let Some(path) = exception_paths.difference(used).next() {
        return Err(format!(
            "Line-limit exception does not match a source file: {}",
            path.display()
        ));
    }
    violations.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(())
}

fn visit(
    root: &Path,
    directory: &Path,
    exceptions: &[Exception],
    used: &mut HashSet<PathBuf>,
    violations: &mut Vec<Violation>,
) -> Result<(), String> {
    let entries = fs::read_dir(directory)
        .map_err(|error| format!("Cannot read {}: {error}", directory.display()))?;
    for entry in entries {
        let entry =
            entry.map_err(|error| format!("Cannot read {}: {error}", directory.display()))?;
        let path = entry.path();
        let relative = path.strip_prefix(root).map_err(|error| error.to_string())?;
        let name = entry.file_name();
        let kind = entry
            .file_type()
            .map_err(|error| format!("Cannot inspect {}: {error}", path.display()))?;
        if (kind.is_dir() || kind.is_symlink())
            && EXCLUDED_DIRS.iter().any(|excluded| name == *excluded)
        {
            continue;
        }
        if kind.is_symlink() {
            return Err(format!("Cannot check symbolic link: {}", path.display()));
        }
        if kind.is_dir() {
            visit(root, &path, exceptions, used, violations)?;
        } else if kind.is_file() && !is_non_source(&path) {
            check_file(&path, relative, exceptions, used, violations)?;
        }
    }
    Ok(())
}

fn is_non_source(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if matches!(
        name.as_ref(),
        "LICENSE" | ".gitignore" | ".gitattributes" | ".gitmodules" | ".env" | ".env.test"
    ) {
        return true;
    }
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            NON_SOURCE_EXTENSIONS
                .iter()
                .any(|item| item.eq_ignore_ascii_case(extension))
        })
}

fn check_file(
    path: &Path,
    relative: &Path,
    exceptions: &[Exception],
    used: &mut HashSet<PathBuf>,
    violations: &mut Vec<Violation>,
) -> Result<(), String> {
    let content = fs::read(path)
        .map_err(|error| format!("Cannot read {} as UTF-8: {error}", path.display()))?;
    check_content(relative, &content, exceptions, used, violations)
}

fn check_content(
    relative: &Path,
    content: &[u8],
    exceptions: &[Exception],
    used: &mut HashSet<PathBuf>,
    violations: &mut Vec<Violation>,
) -> Result<(), String> {
    let content = std::str::from_utf8(content)
        .map_err(|error| format!("Cannot read {} as UTF-8: {error}", relative.display()))?;
    if content.contains('\0') {
        return Err(format!(
            "Source contains a NUL byte: {}",
            relative.display()
        ));
    }
    let content = content.strip_prefix('\u{feff}').unwrap_or(content);
    let lines = content
        .split(['\r', '\n'])
        .filter(|line| !line.trim().is_empty())
        .count();
    let max_lines = exceptions
        .iter()
        .find(|exception| exception.path == relative)
        .map_or(DEFAULT_LIMIT, |exception| {
            used.insert(exception.path.clone());
            exception.max_lines
        });
    if lines > max_lines {
        violations.push(Violation {
            path: relative.to_path_buf(),
            lines,
            max_lines,
        });
    }
    Ok(())
}
