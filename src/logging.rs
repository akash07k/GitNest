//! Bounded rotating logs and conservative redaction of captured Git diagnostics.

use anyhow::{Context, Result};
use flexi_logger::writers::{ArcFileLogWriter, FileLogWriter, FileLogWriterHandle, LogWriter};
use flexi_logger::{
    Cleanup, Criterion, DeferredNow, FileSpec, Logger, LoggerHandle, Naming, WriteMode,
};
use std::collections::VecDeque;
use std::io::{self, Write};
use std::path::Path;
use std::path::PathBuf;
use std::sync::Mutex;

static ERRORS: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

/// Starts five retained log files of at most two MiB beside the executable.
///
/// # Errors
/// Reports the exact log directory when it cannot be created or opened.
pub fn start(root: &Path) -> Result<LoggerHandle> {
    let directory = root.join("logs");
    let (mut writer, handle) = FileLogWriter::builder(
        FileSpec::default()
            .directory(&directory)
            .basename("gitnest"),
    )
    .rotate(
        Criterion::Size(2 * 1024 * 1024),
        Naming::Numbers,
        Cleanup::KeepLogFiles(4),
    )
    .append()
    .cleanup_in_background_thread(false)
    .write_mode(WriteMode::Direct)
    .format(redacted_format)
    .try_build_with_handle()
    .with_context(|| format!("opening rotating logs in {}", directory.display()))?;
    // The builder is lazy; force an actual open before reporting initialization success.
    Write::write(&mut writer, &[])
        .with_context(|| format!("opening logs in {}", directory.display()))?;
    let bytes = std::fs::metadata(directory.join("gitnest_rCURRENT.log"))
        .with_context(|| format!("reading current log in {}", directory.display()))?
        .len();
    Logger::try_with_str("info")?
        .log_to_writer(Box::new(ReportingWriter {
            state: Mutex::new(LogFile {
                writer,
                _handle: handle,
                bytes,
            }),
            directory,
            limit: 2 * 1024 * 1024,
        }))
        .panic_if_error_channel_is_broken(false)
        .start()
        .context("installing GitNest logging")
}

fn redacted_format(
    writer: &mut dyn Write,
    now: &mut DeferredNow,
    record: &log::Record<'_>,
) -> io::Result<()> {
    write!(
        writer,
        "[{}] {} {}",
        now.format("%Y-%m-%d %H:%M:%S%.3f %:z"),
        record.level(),
        redact(&record.args().to_string())
    )
}

struct ReportingWriter {
    state: Mutex<LogFile>,
    directory: PathBuf,
    limit: u64,
}

struct LogFile {
    writer: ArcFileLogWriter,
    _handle: FileLogWriterHandle,
    bytes: u64,
}

impl ReportingWriter {
    fn report(&self, result: &io::Result<()>) {
        if let Err(error) = result {
            let message = format!(
                "writing logs in {} failed: {error}; free disk space or restore folder access",
                self.directory.display()
            );
            let mut errors = ERRORS.lock().expect("logging error queue poisoned");
            if errors.len() == 32 {
                errors.pop_front();
            }
            errors.push_back(redact(&message));
        }
    }
}

impl LogWriter for ReportingWriter {
    fn write(&self, now: &mut DeferredNow, record: &log::Record<'_>) -> io::Result<()> {
        let result = (|| {
            let mut buffer = Vec::new();
            redacted_format(&mut buffer, now, record)?;
            // A single diagnostic cannot exceed the bounded record budget.
            if buffer.len() > 64 * 1024 {
                buffer.truncate(64 * 1024);
                while std::str::from_utf8(&buffer).is_err() {
                    buffer.pop();
                }
            }
            buffer.push(b'\n');
            let buffer_len = u64::try_from(buffer.len())
                .map_err(|_| io::Error::other("log record length exceeds u64"))?;
            let mut state = self.state.lock().expect("log writer poisoned");
            if state.bytes.saturating_add(buffer_len) > self.limit {
                state.writer.rotate().map_err(io::Error::other)?;
                state.bytes = 0;
            }
            state.writer.write_all(&buffer)?;
            state.bytes += buffer_len;
            Ok(())
        })();
        self.report(&result);
        result
    }

    fn flush(&self) -> io::Result<()> {
        let result = Write::flush(&mut self.state.lock().expect("log writer poisoned").writer);
        self.report(&result);
        result
    }
}

pub(crate) fn take_errors() -> Vec<String> {
    ERRORS
        .lock()
        .expect("logging error queue poisoned")
        .drain(..)
        .collect()
}

/// Removes URL credentials, query strings, authorization fields, and common GitHub token forms.
#[must_use]
pub fn redact(text: &str) -> String {
    let mut result = String::new();
    for line in text.lines() {
        if !result.is_empty() {
            result.push('\n');
        }
        let lower = line.to_ascii_lowercase();
        if [
            "authorization:",
            "password=",
            "password:",
            "access_token",
            "oauth_token",
            "token=",
            "token:",
        ]
        .iter()
        .any(|marker| lower.contains(marker))
        {
            result.push_str("[redacted credential diagnostic]");
            continue;
        }
        let mut rest = line;
        while let Some(index) = rest.find("://") {
            let beginning = rest[..index]
                .rfind(|ch: char| !ch.is_ascii_alphanumeric() && !matches!(ch, '+' | '-' | '.'))
                .map_or(0, |position| position + 1);
            result.push_str(&rest[..beginning]);
            let ending = rest[index + 3..]
                .find(|ch: char| ch.is_whitespace() || matches!(ch, '"' | '\'' | '<' | '>'))
                .map_or(rest.len(), |position| index + 3 + position);
            let url = &rest[beginning..ending];
            let scheme_end = index + 3 - beginning;
            let authority_end = url[scheme_end..]
                .find(['/', '?', '#'])
                .map_or(url.len(), |offset| scheme_end + offset);
            result.push_str(&url[..scheme_end]);
            let authority = &url[scheme_end..authority_end];
            if let Some(at) = authority.rfind('@') {
                result.push_str("[redacted]@");
                result.push_str(&authority[at + 1..]);
            } else {
                result.push_str(authority);
            }
            let tail = &url[authority_end..];
            result.push_str(tail.split(['?', '#']).next().unwrap_or_default());
            if tail.contains(['?', '#']) {
                result.push_str("?[redacted]");
            }
            rest = &rest[ending..];
        }
        result.push_str(rest);
    }
    for prefix in ["github_pat_", "ghp_", "gho_", "ghu_", "ghs_", "ghr_"] {
        while let Some(start) = result.find(prefix) {
            let end = result[start..]
                .find(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
                .map_or(result.len(), |offset| start + offset);
            result.replace_range(start..end, "[redacted]");
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_do_not_leak_credentials() {
        let github_token = format!("{}{}", "ghp_", "sensitive123");
        let output = redact(&format!(
            "fatal https://user:secret@github.com/a/b?token=hidden\nAuthorization: Bearer secret\n{github_token} ssh://git@github.com/a/b"
        ));
        for secret in ["secret", "hidden", "sensitive123"] {
            assert!(!output.contains(secret), "{output}");
        }
        assert!(output.contains("github.com/a/b"));
    }

    #[test]
    fn rotation_retains_five_bounded_files_and_runtime_errors_are_visible() -> Result<()> {
        let root = tempfile::tempdir_in(std::env::current_dir()?)?;
        let directory = root.path().join("logs");
        let (mut writer, handle) = FileLogWriter::builder(
            FileSpec::default()
                .directory(&directory)
                .basename("gitnest"),
        )
        .rotate(
            Criterion::Size(256),
            Naming::Numbers,
            Cleanup::KeepLogFiles(4),
        )
        .cleanup_in_background_thread(false)
        .try_build_with_handle()?;
        Write::write(&mut writer, &[])?;
        let reporter = ReportingWriter {
            state: Mutex::new(LogFile {
                writer,
                _handle: handle,
                bytes: 0,
            }),
            directory: directory.clone(),
            limit: 256,
        };
        for _ in 0..20 {
            reporter.write(
                &mut DeferredNow::new(),
                &log::Record::builder()
                    .level(log::Level::Info)
                    .args(format_args!(
                        "safe details https://user:secret@github.com/a/b"
                    ))
                    .build(),
            )?;
        }
        reporter.flush()?;
        let files: Vec<_> = std::fs::read_dir(&directory)?.collect::<std::io::Result<_>>()?;
        assert_eq!(files.len(), 5, "retention includes the active file");
        for file in files {
            assert!(file.metadata()?.len() <= 256);
            assert!(!std::fs::read_to_string(file.path())?.contains("secret"));
        }
        drop(reporter);
        let failed_directory = root.path().join("failed_logs");
        let (writer, handle) =
            FileLogWriter::builder(FileSpec::default().directory(&failed_directory))
                .try_build_with_handle()?;
        std::fs::remove_dir(&failed_directory)?;
        std::fs::write(&failed_directory, "path blocked by another file")?;
        let reporter = ReportingWriter {
            state: Mutex::new(LogFile {
                writer,
                _handle: handle,
                bytes: 0,
            }),
            directory: failed_directory,
            limit: 256,
        };
        assert!(
            reporter
                .write(
                    &mut DeferredNow::new(),
                    &log::Record::builder()
                        .level(log::Level::Info)
                        .args(format_args!("failed record"))
                        .build()
                )
                .is_err(),
            "write errors must propagate rather than being swallowed by the logger"
        );
        Ok(())
    }
}
