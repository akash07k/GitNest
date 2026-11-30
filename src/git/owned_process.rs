#[cfg(windows)]
mod implementation {
    use super::super::{OsStr, OsString, ProcessCommand};
    use anyhow::{Context, Result, bail, ensure};
    use std::collections::BTreeMap;
    use std::fs::File;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::os::windows::process::ExitStatusExt;
    use std::process::ExitStatus;
    use std::ptr;
    use windows::Win32::Foundation::{
        HANDLE, HANDLE_FLAG_INHERIT, HANDLE_FLAGS, SetHandleInformation, WAIT_OBJECT_0,
        WAIT_TIMEOUT,
    };
    use windows::Win32::Security::SECURITY_ATTRIBUTES;
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_BASIC_LIMIT_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
    };
    use windows::Win32::System::Pipes::CreatePipe;
    use windows::Win32::System::Threading::{
        CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessW,
        DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess,
        InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
        PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROCESS_INFORMATION, ResumeThread, STARTF_USESTDHANDLES,
        STARTUPINFOEXW, STARTUPINFOW, TerminateProcess, UpdateProcThreadAttribute,
        WaitForSingleObject,
    };
    use windows::core::{PCWSTR, PWSTR};

    struct AttributeList {
        buffer: Vec<usize>,
    }

    impl AttributeList {
        fn new(handles: &mut [HANDLE]) -> Result<Self> {
            let mut size = 0;
            // SAFETY: the null first call queries the required attribute-buffer size.
            let _ = unsafe { InitializeProcThreadAttributeList(None, 1, None, &raw mut size) };
            ensure!(
                size > 0,
                "querying Git process handle-list size: {}",
                std::io::Error::last_os_error()
            );
            let mut buffer = vec![0usize; size.div_ceil(std::mem::size_of::<usize>())];
            // SAFETY: the aligned buffer has the queried size and remains owned by the guard.
            unsafe {
                InitializeProcThreadAttributeList(
                    Some(LPPROC_THREAD_ATTRIBUTE_LIST(buffer.as_mut_ptr().cast())),
                    1,
                    None,
                    &raw mut size,
                )
            }
            .context("creating Git process handle list")?;
            let mut result = Self { buffer };
            // SAFETY: these three valid inheritable pipe handles and the attribute list remain live through CreateProcess.
            unsafe {
                UpdateProcThreadAttribute(
                    LPPROC_THREAD_ATTRIBUTE_LIST(result.buffer.as_mut_ptr().cast()),
                    0,
                    usize::try_from(PROC_THREAD_ATTRIBUTE_HANDLE_LIST)?,
                    Some(handles.as_mut_ptr().cast()),
                    std::mem::size_of_val(handles),
                    None,
                    None,
                )
            }
            .context("restricting Git inherited handles")?;
            Ok(result)
        }
    }

    impl Drop for AttributeList {
        fn drop(&mut self) {
            // SAFETY: successful initialization created this attribute list in its still-owned buffer.
            unsafe {
                DeleteProcThreadAttributeList(LPPROC_THREAD_ATTRIBUTE_LIST(
                    self.buffer.as_mut_ptr().cast(),
                ));
            };
        }
    }

    pub(in crate::git) struct Process {
        handle: OwnedHandle,
        job: Option<OwnedHandle>,
        pub stdout: Option<File>,
        pub stderr: Option<File>,
    }

    impl Process {
        pub fn terminate(&mut self) -> Result<()> {
            if let Some(job) = &self.job {
                // SAFETY: the owned job handle remains valid and contains only this Git process tree.
                unsafe { TerminateJobObject(HANDLE(job.as_raw_handle()), 1) }
                    .context("terminating Git process tree")?;
            }
            Ok(())
        }

        pub fn finish_tree(&mut self) {
            self.job.take();
        }

        pub fn try_wait(&self) -> Result<Option<ExitStatus>> {
            // SAFETY: the process handle is owned and valid; a zero timeout does not block.
            let result = unsafe { WaitForSingleObject(HANDLE(self.handle.as_raw_handle()), 0) };
            if result == WAIT_TIMEOUT {
                return Ok(None);
            }
            ensure!(
                result == WAIT_OBJECT_0,
                "waiting for Git: {}",
                std::io::Error::last_os_error()
            );
            let mut code = 0;
            // SAFETY: the exited process and the writable code pointer are valid.
            unsafe { GetExitCodeProcess(HANDLE(self.handle.as_raw_handle()), &raw mut code) }
                .context("reading Git exit status")?;
            Ok(Some(ExitStatus::from_raw(code)))
        }

        pub fn wait(&self) -> Result<ExitStatus> {
            // SAFETY: the process handle is valid; termination was requested before this bounded wait.
            let result =
                unsafe { WaitForSingleObject(HANDLE(self.handle.as_raw_handle()), 10_000) };
            ensure!(
                result == WAIT_OBJECT_0,
                "Git did not exit after cancellation"
            );
            self.try_wait()?.context("Git exit status unavailable")
        }
    }

    fn pipe() -> Result<(File, OwnedHandle)> {
        let attributes = SECURITY_ATTRIBUTES {
            nLength: u32::try_from(std::mem::size_of::<SECURITY_ATTRIBUTES>())?,
            lpSecurityDescriptor: ptr::null_mut(),
            bInheritHandle: true.into(),
        };
        let mut read = HANDLE::default();
        let mut write = HANDLE::default();
        // SAFETY: both output pointers and the security attributes live through the call.
        unsafe {
            CreatePipe(
                &raw mut read,
                &raw mut write,
                Some(&raw const attributes),
                0,
            )
        }
        .context("creating Git output pipe")?;
        // SAFETY: CreatePipe returned distinct owned handles; ownership is transferred exactly once.
        let reader = unsafe { File::from_raw_handle(read.0) };
        // SAFETY: the write handle is valid and is transferred exactly once.
        let writer = unsafe { OwnedHandle::from_raw_handle(write.0) };
        // SAFETY: only the parent-owned read handle has its inheritance flag cleared.
        unsafe {
            SetHandleInformation(
                HANDLE(reader.as_raw_handle()),
                HANDLE_FLAG_INHERIT.0,
                HANDLE_FLAGS(0),
            )
        }
        .context("configuring Git output pipe")?;
        Ok((reader, writer))
    }

    fn wide(text: &OsStr) -> Vec<u16> {
        text.encode_wide().chain(Some(0)).collect()
    }

    fn quote(argument: &OsStr) -> Vec<u16> {
        let mut result = vec![u16::from(b'"')];
        let mut slashes = 0;
        for character in argument.encode_wide() {
            if character == u16::from(b'\\') {
                slashes += 1;
                continue;
            }
            let count = if character == u16::from(b'"') {
                slashes * 2 + 1
            } else {
                slashes
            };
            result.extend(std::iter::repeat_n(u16::from(b'\\'), count));
            result.push(character);
            slashes = 0;
        }
        result.extend(std::iter::repeat_n(u16::from(b'\\'), slashes * 2));
        result.push(u16::from(b'"'));
        result
    }

    pub(in crate::git) fn spawn(command: &mut ProcessCommand) -> Result<Process> {
        let (stdout, stdout_write) = pipe()?;
        let (stderr, stderr_write) = pipe()?;
        let stdin = File::open("NUL").context("opening Git null input")?;
        // SAFETY: this parent's NUL handle is valid and needs to be inherited as child stdin.
        unsafe {
            SetHandleInformation(
                HANDLE(stdin.as_raw_handle()),
                HANDLE_FLAG_INHERIT.0,
                HANDLE_FLAG_INHERIT,
            )
        }
        .context("configuring Git null input")?;
        // SAFETY: null security/name pointers create an unnamed, non-inheritable job.
        let job = unsafe { CreateJobObjectW(None, PCWSTR::null()) }
            .context("creating Git process job")?;
        // SAFETY: CreateJobObjectW transferred unique ownership of this nonnull handle.
        let job = unsafe { OwnedHandle::from_raw_handle(job.0) };
        let limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
            BasicLimitInformation: JOBOBJECT_BASIC_LIMIT_INFORMATION {
                LimitFlags: JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: the typed job information buffer remains live and matches the selected information class.
        unsafe {
            SetInformationJobObject(
                HANDLE(job.as_raw_handle()),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                u32::try_from(std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>())?,
            )
        }
        .context("configuring Git process job")?;
        let mut environment: BTreeMap<OsString, OsString> = std::env::vars_os().collect();
        for (key, value) in command.get_envs() {
            let existing = environment
                .keys()
                .find(|existing| {
                    existing
                        .to_string_lossy()
                        .eq_ignore_ascii_case(&key.to_string_lossy())
                })
                .cloned();
            if let Some(existing) = existing {
                environment.remove(&existing);
            }
            if let Some(value) = value {
                environment.insert(key.to_os_string(), value.to_os_string());
            }
        }
        let mut environment_block = Vec::new();
        for (key, value) in environment {
            environment_block.extend(key.encode_wide());
            environment_block.push(u16::from(b'='));
            environment_block.extend(value.encode_wide());
            environment_block.push(0);
        }
        environment_block.push(0);
        let program = wide(command.get_program());
        let mut line = quote(command.get_program());
        for argument in command.get_args() {
            line.push(u16::from(b' '));
            line.extend(quote(argument));
        }
        line.push(0);
        ensure!(
            line.len() < 32767 && !line[..line.len() - 1].contains(&0),
            "Git arguments are invalid or exceed the Windows command-line limit"
        );
        let directory = command.get_current_dir().map(|path| wide(path.as_os_str()));
        let mut inherited = [
            HANDLE(stdin.as_raw_handle()),
            HANDLE(stdout_write.as_raw_handle()),
            HANDLE(stderr_write.as_raw_handle()),
        ];
        let mut attributes = AttributeList::new(&mut inherited)?;
        let startup = STARTUPINFOEXW {
            StartupInfo: STARTUPINFOW {
                cb: u32::try_from(std::mem::size_of::<STARTUPINFOEXW>())?,
                dwFlags: STARTF_USESTDHANDLES,
                hStdInput: HANDLE(stdin.as_raw_handle()),
                hStdOutput: HANDLE(stdout_write.as_raw_handle()),
                hStdError: HANDLE(stderr_write.as_raw_handle()),
                ..Default::default()
            },
            lpAttributeList: LPPROC_THREAD_ATTRIBUTE_LIST(attributes.buffer.as_mut_ptr().cast()),
        };
        let mut information = PROCESS_INFORMATION::default();
        // SAFETY: all terminated strings, environment, startup handles, and output structures stay live.
        // CREATE_SUSPENDED prevents any helper from escaping before the process is assigned to its job.
        unsafe {
            CreateProcessW(
                PCWSTR(program.as_ptr()),
                Some(PWSTR(line.as_mut_ptr())),
                None,
                None,
                true,
                CREATE_NO_WINDOW
                    | CREATE_SUSPENDED
                    | CREATE_UNICODE_ENVIRONMENT
                    | EXTENDED_STARTUPINFO_PRESENT,
                Some(environment_block.as_ptr().cast()),
                PCWSTR(directory.as_ref().map_or(ptr::null(), Vec::as_ptr)),
                &raw const startup.StartupInfo,
                &raw mut information,
            )
        }
        .context("launching Git")?;
        // SAFETY: CreateProcessW returned two distinct, owned handles.
        let process = unsafe { OwnedHandle::from_raw_handle(information.hProcess.0) };
        // SAFETY: ownership of the primary-thread handle is transferred exactly once.
        let primary_thread = unsafe { OwnedHandle::from_raw_handle(information.hThread.0) };
        // SAFETY: both owned handles are valid and the process is still suspended.
        if let Err(error) = unsafe {
            AssignProcessToJobObject(HANDLE(job.as_raw_handle()), HANDLE(process.as_raw_handle()))
        } {
            // SAFETY: terminate only this newly created, suspended process, never an unrelated PID.
            let _ = unsafe { TerminateProcess(HANDLE(process.as_raw_handle()), 1) };
            bail!("assigning Git to its cancellation job: {error}");
        }
        // SAFETY: the primary thread belongs to the suspended process now owned by the job.
        let resume_count = unsafe { ResumeThread(HANDLE(primary_thread.as_raw_handle())) };
        ensure!(
            resume_count != u32::MAX,
            "resuming Git: {}",
            std::io::Error::last_os_error()
        );
        Ok(Process {
            handle: process,
            job: Some(job),
            stdout: Some(stdout),
            stderr: Some(stderr),
        })
    }
}

#[cfg(not(windows))]
mod implementation {
    use super::super::ProcessCommand;
    use anyhow::{Context, Result};
    use std::process::ExitStatus;
    use std::process::{Child, ChildStderr, ChildStdout};

    pub(in crate::git) struct Process {
        child: Child,
        pub stdout: Option<ChildStdout>,
        pub stderr: Option<ChildStderr>,
    }
    impl Process {
        pub fn terminate(&mut self) -> Result<()> {
            self.child.kill().context("terminating Git")
        }
        pub fn finish_tree(&mut self) {}
        pub fn try_wait(&mut self) -> Result<Option<ExitStatus>> {
            self.child.try_wait().context("waiting for Git")
        }
        pub fn wait(&mut self) -> Result<ExitStatus> {
            self.child.wait().context("waiting for Git")
        }
    }
    pub(in crate::git) fn spawn(command: &mut ProcessCommand) -> Result<Process> {
        let mut child = command.spawn()?;
        Ok(Process {
            stdout: child.stdout.take(),
            stderr: child.stderr.take(),
            child,
        })
    }
}

pub(super) use implementation::{Process, spawn};
