#[cfg(windows)]
#[test]
fn repository_ssh_command_is_used_without_prompts() -> Result<()> {
    let root = tempfile::tempdir_in(std::env::current_dir()?)?;
    command(root.path(), &["init", "-b", "main"])?;
    // Port zero makes accidental fallback to real OpenSSH fail before any network activity.
    command(
        root.path(),
        &[
            "remote",
            "add",
            "origin",
            "ssh://git@fixture.invalid:0/owner/repo.git",
        ],
    )?;
    command(
        root.path(),
        &[
            "config",
            "core.sshCommand",
            "printf 'gitnest-configured-ssh askpass=%s terminal=%s gcm=%s\\n' \"$SSH_ASKPASS_REQUIRE\" \"$GIT_TERMINAL_PROMPT\" \"$GCM_INTERACTIVE\" >&2; exit 1;",
        ],
    )?;
    let executable = std::env::current_exe()?;
    let mut child = ProcessCommand::new(&executable);
    child
        .args([
            "--exact",
            "git::tests::owned_process_fixture",
            "--ignored",
            "--nocapture",
        ])
        .current_dir(root.path())
        .env("GITNEST_PROCESS_FIXTURE", "ssh-config")
        .env_remove("GIT_SSH_COMMAND")
        .env_remove("GIT_SSH")
        .env("GIT_SSH_VARIANT", "ssh")
        .env("SSH_ASKPASS_REQUIRE", "force")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let output = execute(
        &mut child,
        &Cancellation::default(),
        Duration::from_secs(10),
        None,
    )?;
    assert!(
        output.status.success(),
        "isolated SSH configuration fixture failed:\n{}\n{}",
        output.stdout,
        output.stderr
    );
    Ok(())
}

#[cfg(windows)]
#[test]
fn windows_process_timeout_cancellation_and_argument_quoting() -> Result<()> {
    let executable = std::env::current_exe()?;
    let cancellation = Cancellation::default();
    let mut command = ProcessCommand::new(&executable);
    command
        .args([
            "--exact",
            "git::tests::owned_process_fixture",
            "--ignored",
            "--nocapture",
        ])
        .env("GITNEST_PROCESS_FIXTURE", "sleep")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut sentinel_command = ProcessCommand::new(&executable);
    sentinel_command
        .args([
            "--exact",
            "git::tests::owned_process_fixture",
            "--ignored",
            "--nocapture",
        ])
        .env("GITNEST_PROCESS_FIXTURE", "sleep")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut sentinel = owned_process::spawn(&mut sentinel_command)?;
    let began = Instant::now();
    let error = execute(
        &mut command,
        &cancellation,
        Duration::from_millis(150),
        None,
    )
    .expect_err("owned process must time out");
    assert!(
        matches!(
            error.downcast_ref::<Interrupted>(),
            Some(Interrupted::TimedOut)
        ),
        "{error:#}"
    );
    let sentinel_alive = sentinel.try_wait()?.is_none();
    sentinel.terminate()?;
    let _ = sentinel.wait()?;
    assert!(
        sentinel_alive,
        "timeout must not terminate another process tree"
    );
    assert!(
        began.elapsed() < Duration::from_secs(5),
        "descendant pipe handles must not delay completion"
    );
    let signal = cancellation.clone();
    let canceller = thread::spawn(move || {
        thread::sleep(Duration::from_millis(150));
        assert!(signal.cancel());
    });
    let error = execute(&mut command, &cancellation, Duration::from_secs(30), None)
        .expect_err("owned process must cancel");
    canceller
        .join()
        .expect("test cancellation thread must not panic");
    assert!(matches!(
        error.downcast_ref::<Interrupted>(),
        Some(Interrupted::Cancelled)
    ));
    assert!(
        execute(&mut command, &cancellation, Duration::from_secs(30), None,).is_err(),
        "pre-start cancellation must not be reset"
    );
    let mut noisy = ProcessCommand::new(&executable);
    noisy
        .args([
            "--exact",
            "git::tests::owned_process_fixture",
            "--ignored",
            "--nocapture",
        ])
        .env("GITNEST_PROCESS_FIXTURE", "noisy");
    let output = execute(
        &mut noisy,
        &cancellation.fresh(),
        Duration::from_secs(30),
        None,
    )?;
    assert!(output.status.success(), "{}", output.stderr);
    assert_eq!(output.stdout.len(), OUTPUT_LIMIT);
    assert_eq!(output.stderr.len(), OUTPUT_LIMIT);
    Ok(())
}

#[cfg(windows)]
#[test]
fn terminate_tree_reaps_owned_process() -> Result<()> {
    let mut command = ProcessCommand::new(std::env::current_exe()?);
    command
        .args([
            "--exact",
            "git::tests::owned_process_fixture",
            "--ignored",
            "--nocapture",
        ])
        .env("GITNEST_PROCESS_FIXTURE", "sleep")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut process = owned_process::spawn(&mut command)?;
    let began = Instant::now();
    let _ = terminate_tree(&mut process)?;
    assert!(
        process.try_wait()?.is_some(),
        "owned process must be reaped after tree termination"
    );
    assert!(
        began.elapsed() < Duration::from_secs(5),
        "reader failure cleanup must not wait for the child's natural exit"
    );
    Ok(())
}

#[cfg(windows)]
#[test]
#[ignore = "internal child-process fixture, invoked by the process ownership test"]
fn owned_process_fixture() -> Result<()> {
    use std::io::Write;
    match std::env::var("GITNEST_PROCESS_FIXTURE").as_deref() {
        Ok("ssh-config") => {
            let mut git = Git::discover()?;
            git.timeout = Duration::from_secs(5);
            let error = git
                .checked(
                    Some(&std::env::current_dir()?),
                    &["ls-remote", "origin"],
                    &Cancellation::default(),
                )
                .expect_err("configured SSH fixture deliberately refuses the connection");
            ensure!(
                error
                    .to_string()
                    .contains("gitnest-configured-ssh askpass=never terminal=0 gcm=Never"),
                "repository SSH command and noninteractive environment were not used: {error:#}"
            );
        }
        Ok("sleep") => {
            let mut child = ProcessCommand::new("ping")
                .args(["-n", "30", "127.0.0.1"])
                .spawn()?;
            let _ = child.wait()?;
        }
        Ok("noisy") => {
            let bytes = vec![b'x'; OUTPUT_LIMIT * 3];
            std::io::stdout().write_all(&bytes)?;
            std::io::stderr().write_all(&bytes)?;
        }
        _ => {}
    }
    Ok(())
}
