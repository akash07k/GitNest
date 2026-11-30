use std::{
    path::PathBuf,
    process::{Command, ExitCode},
};

use gitnest_line_limit::{check_staged, check_tree};

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let staged_only = match args.as_slice() {
        [] => false,
        [arg] if arg == "--staged" => true,
        [arg] if arg == "--help" || arg == "-h" => {
            println!("Usage: gitnest-line-limit [--staged]");
            return ExitCode::SUCCESS;
        }
        _ => {
            eprintln!("Usage: gitnest-line-limit [--staged]");
            return ExitCode::FAILURE;
        }
    };
    let output = match Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .output()
    {
        Ok(output) if output.status.success() => output,
        Ok(output) => {
            eprintln!(
                "Cannot locate repository root: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
            return ExitCode::FAILURE;
        }
        Err(error) => {
            eprintln!("Cannot run Git: {error}");
            return ExitCode::FAILURE;
        }
    };
    let root = match String::from_utf8(output.stdout) {
        Ok(path) => PathBuf::from(path.trim_end_matches(['\r', '\n'])),
        Err(error) => {
            eprintln!("Git returned a non-UTF-8 repository path: {error}");
            return ExitCode::FAILURE;
        }
    };
    let exceptions = [];
    let result = check_staged(&root, &exceptions).and_then(|mut staged| {
        if !staged_only {
            staged.extend(check_tree(&root, &exceptions)?);
        }
        Ok(staged)
    });
    match result {
        Ok(violations) if violations.is_empty() => {
            println!("Source files meet the 600 nonblank-line limit.");
            ExitCode::SUCCESS
        }
        Ok(violations) => {
            for violation in violations {
                eprintln!(
                    "{}: {} nonblank lines exceed the limit of {}",
                    violation.path.display(),
                    violation.lines,
                    violation.max_lines
                );
            }
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("Line-limit check failed: {error}");
            ExitCode::FAILURE
        }
    }
}
