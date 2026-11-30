use super::{
    Cancellation, Context, Duration, Git, Instant, Interrupted, OUTPUT_LIMIT, OsStr, OsString,
    Output, Path, ProcessCommand, ProgressObserver, Read, Result, Stdio, bail, ensure, logging,
    owned_process, thread,
};

impl Git {
    pub(super) fn checked(
        &self,
        path: Option<&Path>,
        args: &[&str],
        cancellation: &Cancellation,
    ) -> Result<String> {
        let output = self.run_strings(path, args, cancellation)?;
        ensure!(
            output.status.success(),
            "Git {} failed: {}; check repository configuration, connectivity, and installed Git credentials",
            args.first().copied().unwrap_or("command"),
            logging::redact(&output.stderr)
        );
        Ok(output.stdout)
    }

    pub(super) fn run_strings(
        &self,
        path: Option<&Path>,
        args: &[&str],
        cancellation: &Cancellation,
    ) -> Result<Output> {
        self.run(
            path,
            &args.iter().map(OsString::from).collect::<Vec<_>>(),
            cancellation,
        )
    }

    pub(super) fn run(
        &self,
        path: Option<&Path>,
        args: &[OsString],
        cancellation: &Cancellation,
    ) -> Result<Output> {
        if cancellation.is_cancelled() {
            return Err(Interrupted::Cancelled.into());
        }
        let mut command = ProcessCommand::new(&self.executable);
        command
            .args([
                "-c",
                "credential.interactive=false",
                "-c",
                "core.askPass=",
                "-c",
                "core.quotePath=false",
            ])
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GCM_INTERACTIVE", "Never")
            .env("GIT_ASKPASS", "")
            .env("SSH_ASKPASS", "")
            .env("SSH_ASKPASS_REQUIRE", "never")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for variable in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_COMMON_DIR",
            "GIT_INDEX_FILE",
            "GIT_OBJECT_DIRECTORY",
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            "GIT_CONFIG",
            "GIT_CONFIG_COUNT",
            "GIT_CONFIG_PARAMETERS",
            "GIT_PREFIX",
            "GIT_NAMESPACE",
        ] {
            command.env_remove(variable);
        }
        #[cfg(test)]
        command
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "NUL");
        if let Some(path) = path {
            command.current_dir(path);
        }
        execute(
            &mut command,
            cancellation,
            self.timeout,
            self.progress.clone(),
        )
    }
}

pub(super) fn execute(
    command: &mut ProcessCommand,
    cancellation: &Cancellation,
    timeout: Duration,
    progress: Option<ProgressObserver>,
) -> Result<Output> {
    if cancellation.is_cancelled() {
        return Err(Interrupted::Cancelled.into());
    }
    let mut process = owned_process::spawn(command).context("starting installed Git")?;
    let stdout = process
        .stdout
        .take()
        .context("Git stdout pipe is missing")?;
    let stderr = process
        .stderr
        .take()
        .context("Git stderr pipe is missing")?;
    let (status, stdout, stderr, interruption) = thread::scope(|scope| -> Result<_> {
        let stdout = thread::Builder::new()
            .name("gitnest-stdout".into())
            .spawn_scoped(scope, move || drain(stdout, None))
            .context("starting Git stdout reader")?;
        let stderr = match thread::Builder::new()
            .name("gitnest-stderr".into())
            .spawn_scoped(scope, move || drain(stderr, progress.as_ref()))
        {
            Ok(reader) => reader,
            Err(error) => {
                let cleanup = terminate_tree(&mut process).map(|_| ());
                if let Err(cleanup) = cleanup {
                    return Err(error).context(format!(
                        "starting Git stderr reader; cleaning up Git also failed: {cleanup:#}"
                    ));
                }
                return Err(error).context("starting Git stderr reader");
            }
        };
        let began = Instant::now();
        let mut interruption = None;
        let status = loop {
            if cancellation.is_cancelled() || began.elapsed() >= timeout {
                interruption = Some(if cancellation.is_cancelled() {
                    Interrupted::Cancelled
                } else {
                    Interrupted::TimedOut
                });
                break terminate_tree(&mut process)?;
            }
            if let Some(status) = process.try_wait()? {
                // Closing the job also closes helpers which might keep the pipes alive.
                process.finish_tree();
                break status;
            }
            thread::sleep(Duration::from_millis(20));
        };
        let stdout = stdout
            .join()
            .map_err(|_| anyhow::anyhow!("Git stdout reader panicked"))??;
        let stderr = stderr
            .join()
            .map_err(|_| anyhow::anyhow!("Git stderr reader panicked"))??;
        Ok((status, stdout, stderr, interruption))
    })?;
    if let Some(interruption) = interruption {
        return Err(interruption.into());
    }
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

pub(super) fn terminate_tree(
    process: &mut owned_process::Process,
) -> Result<std::process::ExitStatus> {
    let termination = process.terminate();
    process.finish_tree();
    let wait = process.wait();
    termination?;
    wait
}

pub(super) fn drain(
    mut pipe: impl Read,
    progress: Option<&ProgressObserver>,
) -> std::io::Result<String> {
    let mut output = Vec::new();
    let mut record = Vec::new();
    let mut buffer = [0; 8192];
    let mut truncated = false;
    loop {
        let count = pipe.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        let keep = count.min(OUTPUT_LIMIT.saturating_sub(output.len()));
        truncated |= keep < count;
        output.extend_from_slice(&buffer[..keep]);
        if let Some(progress) = &progress {
            for byte in &buffer[..count] {
                if matches!(byte, b'\r' | b'\n') {
                    if let Some(detail) = parse_progress_record(&record) {
                        progress.report(detail);
                    }
                    record.clear();
                } else if record.len() < 4096 {
                    record.push(*byte);
                }
            }
        }
    }
    if let Some(progress) = &progress
        && let Some(detail) = parse_progress_record(&record)
    {
        progress.report(detail);
    }
    let mut output = String::from_utf8_lossy(&output).into_owned();
    truncated |= output.len() > OUTPUT_LIMIT;
    if truncated {
        let suffix = "\n[output truncated]";
        let mut boundary = output.len().min(OUTPUT_LIMIT - suffix.len());
        while !output.is_char_boundary(boundary) {
            boundary -= 1;
        }
        output.truncate(boundary);
        output.push_str(suffix);
    }
    Ok(output)
}

pub(super) fn parse_progress_record(record: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(record).ok()?.trim();
    let text = text.strip_prefix("remote: ").unwrap_or(text);
    const PHASES: [&str; 9] = [
        "Enumerating objects",
        "Counting objects",
        "Compressing objects",
        "Receiving objects",
        "Resolving deltas",
        "Writing objects",
        "Updating files",
        "Delta compression using up to",
        "Total",
    ];
    let phase = PHASES.into_iter().find(|phase| {
        text == *phase
            || text
                .strip_prefix(phase)
                .is_some_and(|rest| rest.starts_with(':') || rest.starts_with(' '))
    })?;
    let percentage = text.find('%').and_then(|end| {
        let start = text[..end]
            .char_indices()
            .rev()
            .take_while(|(_, ch)| ch.is_ascii_digit())
            .last()
            .map(|(index, _)| index)?;
        text[start..end]
            .parse::<u8>()
            .ok()
            .filter(|value| *value <= 100)
            .map(|_| format!("{}%", &text[start..end]))
    });
    let count = text
        .find('(')
        .and_then(|start| {
            text[start + 1..]
                .find(')')
                .map(|end| (start, start + 1 + end))
        })
        .and_then(|(start, end)| {
            let value = &text[start + 1..end];
            value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'/' | b',' | b' '))
                .then(|| value.to_owned())
        });
    let first_number = text
        .strip_prefix(phase)
        .and_then(|rest| {
            rest.trim_start_matches(|ch: char| !ch.is_ascii_digit())
                .split(|ch: char| !ch.is_ascii_digit())
                .next()
        })
        .filter(|value| !value.is_empty());
    let detail = percentage
        .or_else(|| count.map(|count| format!("({count})")))
        .or_else(|| first_number.map(str::to_owned));
    Some(match detail {
        Some(detail) => format!("{phase}: {detail}"),
        None => phase.to_owned(),
    })
}

pub(super) fn git_path_argument(path: &Path) -> OsString {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        let wide: Vec<_> = path.as_os_str().encode_wide().collect();
        let unc: Vec<_> = OsStr::new(r"\\?\UNC\").encode_wide().collect();
        if wide.starts_with(&unc) {
            let mut normalized = vec![u16::from(b'\\'); 2];
            normalized.extend_from_slice(&wide[unc.len()..]);
            return OsString::from_wide(&normalized);
        }
        let prefix: Vec<_> = OsStr::new(r"\\?\").encode_wide().collect();
        if wide.starts_with(&prefix) && wide.get(prefix.len() + 1) == Some(&u16::from(b':')) {
            return OsString::from_wide(&wide[prefix.len()..]);
        }
    }
    path.as_os_str().to_os_string()
}

/// Accepts credential-free github.com HTTPS, scp-style SSH, and explicit SSH clone URLs.
///
/// # Errors
/// Rejects unsupported hosts, schemes, ports, credential/query-bearing URLs, and malformed paths.
pub fn validate_github_url(url: &str) -> Result<()> {
    ensure!(
        !url.chars().any(|ch| ch.is_whitespace() || ch.is_control())
            && !url.contains(['?', '#', '\\']),
        "use a credential-free github.com HTTPS or SSH URL"
    );
    let path = if let Some(path) = url.strip_prefix("https://github.com/") {
        path
    } else if let Some(path) = url.strip_prefix("git@github.com:") {
        path
    } else if let Some(path) = url.strip_prefix("ssh://git@github.com/") {
        path
    } else {
        bail!(
            "use https://github.com/OWNER/REPO or git@github.com:OWNER/REPO; embedded credentials and other hosts are not supported"
        )
    };
    let path = path
        .trim_end_matches('/')
        .strip_suffix(".git")
        .unwrap_or(path.trim_end_matches('/'));
    let parts: Vec<_> = path.split('/').collect();
    ensure!(
        parts.len() == 2
            && parts.iter().all(|part| {
                !part.is_empty()
                    && *part != "."
                    && *part != ".."
                    && part.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')
                    })
            }),
        "GitHub URL must name an owner and repository"
    );
    Ok(())
}
