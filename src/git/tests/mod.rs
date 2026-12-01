use super::*;
use std::sync::mpsc;

fn command(path: &Path, args: &[&str]) -> Result<String> {
    let output = ProcessCommand::new("git")
        .current_dir(path)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .args(["-c", "safe.bareRepository=all"])
        .args(args)
        .output()?;
    ensure!(
        output.status.success(),
        "test Git failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn two_way_fixture() -> Result<(tempfile::TempDir, PathBuf, PathBuf, PathBuf)> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    let upstream = root.path().join("upstream.git");
    let publish = root.path().join("publish.git");
    let work = root.path().join("work");
    std::fs::create_dir(&work)?;
    for remote in [&upstream, &publish] {
        command(
            root.path(),
            &["init", "--bare", remote.to_str().context("remote path")?],
        )?;
        command(remote, &["symbolic-ref", "HEAD", "refs/heads/main"])?;
    }
    command(&work, &["init", "-b", "main"])?;
    command(&work, &["config", "user.name", "GitNest Test"])?;
    command(&work, &["config", "user.email", "test@example.invalid"])?;
    command(&work, &["config", "commit.gpgSign", "false"])?;
    std::fs::write(work.join("file"), "initial")?;
    command(&work, &["add", "file"])?;
    command(&work, &["commit", "-m", "initial"])?;
    command(
        &work,
        &[
            "remote",
            "add",
            "upstream",
            upstream.to_str().context("remote path")?,
        ],
    )?;
    command(
        &work,
        &[
            "remote",
            "add",
            "publish",
            publish.to_str().context("remote path")?,
        ],
    )?;
    command(&work, &["push", "-u", "upstream", "HEAD:refs/heads/main"])?;
    command(&work, &["push", "publish", "HEAD:refs/heads/main"])?;
    command(&work, &["config", "branch.main.pushRemote", "publish"])?;
    command(&work, &["config", "push.default", "current"])?;
    Ok((root, upstream, publish, work))
}

include!("validation.rs");
include!("repository.rs");
include!("sync.rs");
include!("safety.rs");
include!("process.rs");
