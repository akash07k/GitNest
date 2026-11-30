#[path = "install-line-limit-hook/files.rs"]
mod files;

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitCode};

use gitnest_line_limit::original_hook;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Hook installation failed: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let explicit_dir = match args.as_slice() {
        [] => None,
        [arg, dir] if arg == "--hook-dir" && !dir.is_empty() => Some(PathBuf::from(dir)),
        [arg] if arg == "--help" || arg == "-h" => {
            println!("Usage: install-line-limit-hook [--hook-dir <path>]");
            return Ok(());
        }
        _ => return Err("Usage: install-line-limit-hook [--hook-dir <path>]".into()),
    };
    let root = PathBuf::from(git(&["rev-parse", "--show-toplevel"])?);
    let source = root.join(".githooks").join("pre-commit");
    let hook = files::read_file(&source)?;
    let staged_hook = Command::new("git")
        .args(["show", ":.githooks/pre-commit"])
        .output()
        .map_err(|error| format!("Cannot read the staged hook: {error}"))?;
    if !staged_hook.status.success() || hook != staged_hook.stdout {
        return Err("The tracked hook differs from the staged hook; stage or restore it before installation".into());
    }

    if let Some(dir) = explicit_dir {
        let target = resolve(&root, &dir)?.join("pre-commit");
        files::install(&target, &hook)?;
        println!(
            "Installed hook at {}. Ensure your manager invokes it.",
            target.display()
        );
        return Ok(());
    }

    if let Some((scope, configured)) = hooks_path()? {
        let active = resolve(&root, Path::new(&configured))?.join("pre-commit");
        if active == source {
            files::make_executable(&source)?;
            println!("The repository hook is active.");
            return Ok(());
        }
        if (scope == "global" || scope == "system") && !active.starts_with(&root) {
            return Err("core.hooksPath points to shared hooks; use --hook-dir explicitly".into());
        }
        let dispatcher = files::read_file(&active).map_err(|error| {
            format!("{error}; use --hook-dir to select the manager's original hook directory")
        })?;
        if dispatcher == hook {
            files::make_executable(&active)?;
            println!("The line-limit hook is already active.");
            return Ok(());
        }
        let script = std::str::from_utf8(&dispatcher)
            .map_err(|_| "The active hook is not a UTF-8 dispatcher; use --hook-dir")?;
        let original = original_hook(script)?
            .ok_or("The active hook does not expose an original path; use --hook-dir")?;
        let original = resolve(&root, &files::dispatcher_path(&original)?)?;
        if original == active {
            return Err("The dispatcher points to itself; use --hook-dir".into());
        }
        files::install(&original, &hook)?;
        println!(
            "Installed hook at {} through the existing dispatcher.",
            original.display()
        );
        return Ok(());
    }

    let common = PathBuf::from(git(&[
        "rev-parse",
        "--path-format=absolute",
        "--git-common-dir",
    ])?);
    let default_hooks = common.join("hooks");
    if files::has_existing_hooks(&default_hooks)? {
        return Err(
            "Existing Git hooks would be bypassed by .githooks; preserve them and use a dispatcher or --hook-dir"
                .into(),
        );
    }
    let worktrees = git(&["worktree", "list", "--porcelain"])?;
    if worktrees
        .lines()
        .filter(|line| line.starts_with("worktree "))
        .count()
        != 1
    {
        return Err("Multiple worktrees share local Git configuration; configure a worktree-specific hook path explicitly".into());
    }
    files::make_executable(&source)?;
    if hooks_path()?.is_some() {
        return Err("core.hooksPath changed during installation; retry after inspecting it".into());
    }
    git(&["config", "--local", "core.hooksPath", ".githooks"])?;
    println!("Configured this repository to use .githooks.");
    Ok(())
}

fn hooks_path() -> Result<Option<(String, String)>, String> {
    let output = Command::new("git")
        .args([
            "config",
            "--show-scope",
            "--path",
            "--get",
            "core.hooksPath",
        ])
        .output()
        .map_err(|error| format!("Cannot run Git: {error}"))?;
    if output.status.code() == Some(1) {
        return Ok(None);
    }
    if !output.status.success() {
        return Err(format!(
            "Cannot read core.hooksPath: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let value =
        String::from_utf8(output.stdout).map_err(|_| "Git returned a non-UTF-8 hook path")?;
    let (scope, path) = value
        .trim_end_matches(['\r', '\n'])
        .split_once('\t')
        .ok_or("Git returned an invalid hook-path configuration")?;
    if path.is_empty() {
        return Err("core.hooksPath is empty; use --hook-dir".into());
    }
    Ok(Some((scope.to_owned(), path.to_owned())))
}

fn git(args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .args(args)
        .output()
        .map_err(|error| format!("Cannot run Git: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "Git failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    String::from_utf8(output.stdout)
        .map(|value| value.trim_end_matches(['\r', '\n']).to_owned())
        .map_err(|_| "Git returned a non-UTF-8 path".into())
}

fn resolve(root: &Path, path: &Path) -> Result<PathBuf, String> {
    let path = if path.is_absolute() {
        path.to_owned()
    } else {
        root.join(path)
    };
    let mut resolved = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !resolved.pop() {
                    return Err(format!("Invalid hook path: {}", path.display()));
                }
            }
            other => resolved.push(other.as_os_str()),
        }
    }
    Ok(resolved)
}
