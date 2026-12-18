//! Cross-process instance ownership and executable identity.

use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use ::windows::{
    Win32::{
        Foundation::{
            ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT,
        },
        System::Threading::{CreateMutexW, GetCurrentProcessId, ReleaseMutex, WaitForSingleObject},
    },
    core::{HSTRING, Owned},
};
use anyhow::{Context, Result, ensure};

const WAIT_POLL_MS: u32 = 25;

#[derive(Clone, Debug)]
pub(crate) struct InstanceScope(String);

impl InstanceScope {
    pub(crate) fn detect() -> Self {
        let workflow = std::env::var("WINAPP_UI_WORKFLOW_ID").ok();
        Self(workflow.unwrap_or_default())
    }

    #[cfg(test)]
    pub(crate) fn isolated_test() -> Self {
        Self(format!("gitnest-unit-test-{}", std::process::id()))
    }

    fn suffix(&self) -> String {
        if self.0.is_empty() {
            String::new()
        } else {
            format!("-{:016x}", stable_hash(self.0.as_bytes()))
        }
    }

    pub(crate) fn mutex_name(&self) -> String {
        format!("Local\\GitNest-SingleInstance{}", self.suffix())
    }

    pub(crate) fn event_name(&self, kind: &str) -> String {
        format!("Local\\GitNest-{kind}{}", self.suffix())
    }

    fn marker_path(&self) -> Result<PathBuf> {
        let local = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .context("LOCALAPPDATA is unavailable")?;
        Ok(local
            .join("GitNest")
            .join("runtime")
            .join(format!("instance{}.txt", self.suffix())))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RunningInstance {
    pub(crate) pid: u32,
    pub(crate) executable: PathBuf,
}

pub(crate) enum InstanceSlot {
    Owned(InstanceGuard),
    Occupied(OccupiedInstance),
}

pub(crate) struct InstanceGuard {
    mutex: Owned<HANDLE>,
    marker: PathBuf,
    pid: u32,
    owns: bool,
}

pub(crate) struct OccupiedInstance {
    mutex: Owned<HANDLE>,
    marker: PathBuf,
    scope: InstanceScope,
    running: RunningInstance,
}

impl InstanceSlot {
    pub(crate) fn claim(scope: InstanceScope, executable: &Path) -> Result<Self> {
        let executable = canonicalize(executable)?;
        let marker = scope.marker_path()?;
        let name = HSTRING::from(scope.mutex_name());
        // SAFETY: The name remains live through creation and is NUL-terminated internally.
        let mutex =
            unsafe { CreateMutexW(None, true, &name) }.context("creating instance mutex")?;
        // SAFETY: CreateMutexW was just called and no intervening Windows call changed last error.
        let occupied = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        // SAFETY: CreateMutexW returned unique ownership of the handle.
        let mutex = unsafe { Owned::new(mutex) };
        if !occupied {
            let guard = InstanceGuard::record(mutex, marker, &executable)?;
            return Ok(Self::Owned(guard));
        }

        let running = wait_for_marker(&marker)?;
        Ok(Self::Occupied(OccupiedInstance {
            mutex,
            marker,
            scope,
            running,
        }))
    }
}

impl InstanceGuard {
    fn record(mutex: Owned<HANDLE>, marker: PathBuf, executable: &Path) -> Result<Self> {
        // SAFETY: GetCurrentProcessId has no pointer or ownership requirements.
        let pid = unsafe { GetCurrentProcessId() };
        if let Some(parent) = marker.parent() {
            fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }
        let executable = executable
            .to_str()
            .context("executable path is not valid Unicode")?;
        let temporary = marker.with_extension(format!("tmp-{pid}"));
        fs::write(&temporary, format!("{pid}\n{executable}"))
            .with_context(|| format!("writing {}", temporary.display()))?;
        let _ = fs::remove_file(&marker);
        fs::rename(&temporary, &marker)
            .with_context(|| format!("publishing {}", marker.display()))?;
        Ok(Self {
            mutex,
            marker,
            pid,
            owns: true,
        })
    }
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        if self.owns {
            if read_marker(&self.marker).is_ok_and(|running| running.pid == self.pid) {
                let _ = fs::remove_file(&self.marker);
            }
            // SAFETY: This guard owns the mutex and is releasing it exactly once.
            let _ = unsafe { ReleaseMutex(*self.mutex) };
            self.owns = false;
        }
    }
}

impl OccupiedInstance {
    pub(crate) fn running(&self) -> &RunningInstance {
        &self.running
    }

    pub(crate) fn scope(&self) -> &InstanceScope {
        &self.scope
    }

    pub(crate) fn take_over(self, executable: &Path, timeout: Duration) -> Result<InstanceGuard> {
        let elapsed = std::time::Instant::now();
        loop {
            // SAFETY: The handle remains owned by self throughout the wait.
            let result = unsafe { WaitForSingleObject(*self.mutex, WAIT_POLL_MS) };
            if result == WAIT_OBJECT_0 || result == WAIT_ABANDONED {
                let executable = canonicalize(executable)?;
                return InstanceGuard::record(self.mutex, self.marker, &executable);
            }
            ensure!(
                result == WAIT_TIMEOUT,
                "waiting for the running GitNest instance failed"
            );
            ensure!(
                elapsed.elapsed() < timeout,
                "the running GitNest instance did not exit before the replacement timeout"
            );
        }
    }
}

fn canonicalize(path: &Path) -> Result<PathBuf> {
    fs::canonicalize(path).with_context(|| format!("resolving executable {}", path.display()))
}

fn wait_for_marker(path: &Path) -> Result<RunningInstance> {
    for _ in 0..80 {
        if let Ok(running) = read_marker(path) {
            return Ok(running);
        }
        std::thread::sleep(Duration::from_millis(WAIT_POLL_MS.into()));
    }
    Err(anyhow::anyhow!(
        "the running GitNest instance did not publish its identity"
    ))
}

fn read_marker(path: &Path) -> Result<RunningInstance> {
    let text = fs::read_to_string(path)
        .with_context(|| format!("reading running-instance marker {}", path.display()))?;
    let (pid, executable) = text
        .split_once('\n')
        .context("running-instance marker is malformed")?;
    Ok(RunningInstance {
        pid: pid.parse().context("running-instance PID is invalid")?,
        executable: PathBuf::from(executable),
    })
}

fn stable_hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{RunningInstance, stable_hash};

    fn parse_marker(text: &str) -> Result<super::RunningInstance, String> {
        let (pid, executable) = text
            .split_once('\n')
            .ok_or_else(|| "missing delimiter".to_owned())?;
        Ok(RunningInstance {
            pid: pid.parse().map_err(|error| format!("{error}"))?,
            executable: executable.into(),
        })
    }

    #[test]
    fn scope_hashes_are_stable_and_nonempty() {
        assert_eq!(stable_hash(b""), 0xcbf2_9ce4_8422_2325);
        assert_ne!(stable_hash(b"workflow-a"), stable_hash(b"workflow-b"));
    }

    #[test]
    fn marker_preserves_the_executable_path() {
        let running = parse_marker("42\nD:\\\\build\\\\GitNest.exe").unwrap();
        assert_eq!(running.pid, 42);
        assert_eq!(running.executable, PathBuf::from(r"D:\build\GitNest.exe"));
    }
}
