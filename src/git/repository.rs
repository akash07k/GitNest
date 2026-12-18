use super::{
    COMMAND_TIMEOUT, Cancellation, Context, Git, OsString, Path, PathBuf, ProgressObserver,
    RemoteBranches, Result, bail, config, ensure, git_path_argument, logging,
};

impl Git {
    pub(crate) fn is_bare_root(&self, path: &Path, cancellation: &Cancellation) -> Result<bool> {
        let bare = self.checked(
            Some(path),
            &["rev-parse", "--is-bare-repository"],
            cancellation,
        )?;
        if bare.trim() != "true" {
            return Ok(false);
        }
        let git_dir = self.checked(
            Some(path),
            &["rev-parse", "--absolute-git-dir"],
            cancellation,
        )?;
        Ok(std::fs::canonicalize(git_dir.trim())? == std::fs::canonicalize(path)?)
    }

    #[cfg(test)]
    pub(crate) fn local_fixture() -> Result<Self> {
        let mut git = Self::discover()?;
        git.allow_local_remotes = true;
        Ok(git)
    }

    /// Finds installed Git on PATH and verifies it without opening a console or prompting.
    ///
    /// # Errors
    /// Requests installation of Git when no usable executable is found.
    pub fn discover() -> Result<Self> {
        let path = std::env::var_os("PATH")
            .context("Git is not on PATH; install Git for Windows and restart GitNest")?;
        let name = if cfg!(windows) { "git.exe" } else { "git" };
        let executable = std::env::split_paths(&path)
            .filter(|directory| directory.is_absolute())
            .map(|directory| directory.join(name))
            .find(|candidate| candidate.is_file())
            .context("Git is not on PATH; install Git for Windows and restart GitNest")?;
        let git = Self {
            executable,
            timeout: COMMAND_TIMEOUT,
            progress: None,
            allow_local_remotes: false,
        };
        git.checked(None, &["--version"], &Cancellation::default())?;
        Ok(git)
    }

    pub(crate) fn with_progress(&self, callback: impl Fn(String) + Send + Sync + 'static) -> Self {
        let mut git = self.clone();
        git.progress = Some(ProgressObserver::new(callback));
        git
    }

    /// Validates a non-bare GitHub worktree, including linked worktrees represented by .git files.
    ///
    /// # Errors
    /// Rejects bare repositories, nested folders, missing folders, and non-GitHub remotes.
    pub fn worktree(&self, path: &Path, cancellation: &Cancellation) -> Result<PathBuf> {
        ensure!(
            path.is_dir(),
            "repository folder is missing: {}",
            config::display_path(path)
        );
        let absolute = std::fs::canonicalize(path)
            .with_context(|| format!("resolving {}", config::display_path(path)))?;
        let top = self.checked(
            Some(&absolute),
            &["rev-parse", "--show-toplevel"],
            cancellation,
        )?;
        let top = config::resolve_path(&absolute, Path::new(top.trim()))?;
        ensure!(
            top == absolute,
            "choose the worktree root, not a nested folder: {}",
            config::display_path(&top)
        );
        let bare = self.checked(
            Some(&absolute),
            &["rev-parse", "--is-bare-repository"],
            cancellation,
        )?;
        ensure!(
            bare.trim() == "false",
            "bare repositories cannot be synchronized"
        );
        let remotes = self.checked(Some(&absolute), &["remote"], cancellation)?;
        ensure!(
            !remotes.trim().is_empty(),
            "repository has no remote; configure a GitHub remote using installed Git"
        );
        let mut github = false;
        for remote in remotes.lines() {
            let urls = self.checked(
                Some(&absolute),
                &["remote", "get-url", "--all", remote],
                cancellation,
            )?;
            for url in urls.lines() {
                if self.validate_remote(url).is_ok() {
                    github = true;
                }
            }
        }
        ensure!(
            github,
            "repository has no supported github.com HTTPS or SSH remote"
        );
        Ok(absolute)
    }

    /// Returns a canonical common-directory key used to serialize linked worktrees.
    ///
    /// # Errors
    /// Reports inaccessible or invalid Git repositories.
    pub fn common_directory(&self, path: &Path, cancellation: &Cancellation) -> Result<PathBuf> {
        let value = self.checked(Some(path), &["rev-parse", "--git-common-dir"], cancellation)?;
        let value = Path::new(value.trim());
        let value = if value.is_absolute() {
            value.to_path_buf()
        } else {
            path.join(value)
        };
        std::fs::canonicalize(&value)
            .with_context(|| format!("resolving Git common directory {}", value.display()))
    }

    /// Clones a supported GitHub URL into a new or empty destination, preserving partial files.
    ///
    /// # Errors
    /// Rejects credential-bearing URLs and nonempty destinations; reports Git or authentication failures.
    pub fn clone_repository(
        &self,
        url: &str,
        path: &Path,
        cancellation: &Cancellation,
    ) -> Result<PathBuf> {
        self.clone_repository_branch(url, path, None, cancellation)
    }

    /// Clones a supported GitHub URL and verifies the requested initial branch.
    ///
    /// # Errors
    /// Reports an invalid branch, clone failure, or unexpected checkout; partial files remain.
    pub fn clone_repository_branch(
        &self,
        url: &str,
        path: &Path,
        branch: Option<&str>,
        cancellation: &Cancellation,
    ) -> Result<PathBuf> {
        self.validate_remote(url)?;
        if let Some(branch) = branch {
            let reference = format!("refs/heads/{branch}");
            ensure!(
                !branch.is_empty()
                    && self
                        .run_strings(None, &["check-ref-format", &reference], cancellation,)?
                        .status
                        .success(),
                "selected remote branch is invalid"
            );
        }
        if path
            .try_exists()
            .with_context(|| format!("checking clone destination {}", config::display_path(path)))?
        {
            ensure!(
                path.is_dir(),
                "clone destination is not a folder: {}",
                config::display_path(path)
            );
            ensure!(
                std::fs::read_dir(path)?.next().is_none(),
                "clone destination must be new or empty: {}",
                config::display_path(path)
            );
        }
        let mut args = vec![
            OsString::from("clone"),
            OsString::from("--progress"),
            OsString::from("--no-recurse-submodules"),
        ];
        if let Some(branch) = branch {
            args.push(OsString::from(format!("--branch={branch}")));
        }
        args.extend([
            OsString::from("--"),
            OsString::from(url),
            git_path_argument(path),
        ]);
        let output = self.run(None, &args, cancellation)?;
        ensure!(
            output.status.success(),
            "clone failed: {}; authenticate with installed Git outside GitNest; partial files are preserved",
            logging::redact(&output.stderr)
        );
        let worktree = self.worktree(path, cancellation)?;
        if let Some(expected) = branch {
            let current = self.checked(
                Some(&worktree),
                &["symbolic-ref", "--quiet", "--short", "HEAD"],
                cancellation,
            )?;
            ensure!(
                current.trim() == expected,
                "the cloned checkout is not the selected branch; files are preserved"
            );
        }
        Ok(worktree)
    }

    /// Lists the server's advertised branches without changing a worktree.
    ///
    /// # Errors
    /// Reports invalid URLs, failed authentication or transport, and incomplete listings.
    pub fn remote_branches(
        &self,
        url: &str,
        cancellation: &Cancellation,
    ) -> Result<RemoteBranches> {
        self.validate_remote(url)?;
        let output = self.run_strings(
            None,
            &["ls-remote", "--symref", "--", url, "HEAD", "refs/heads/*"],
            cancellation,
        )?;
        ensure!(
            output.status.success(),
            "listing remote branches failed: {}; authenticate using installed Git",
            logging::redact(&output.stderr)
        );
        ensure!(
            !output.stdout.ends_with("\n[output truncated]"),
            "remote branch listing is too large to display safely"
        );
        let mut default = None;
        let mut branches = Vec::new();
        for line in output.stdout.lines() {
            let Some((value, reference)) = line.split_once('\t') else {
                bail!("remote returned a malformed branch listing");
            };
            if reference == "HEAD" {
                if let Some(name) = value.strip_prefix("ref: refs/heads/") {
                    default = Some(name.to_owned());
                }
            } else if let Some(name) = reference.strip_prefix("refs/heads/") {
                ensure!(
                    !name.is_empty()
                        && matches!(value.len(), 40 | 64)
                        && value.bytes().all(|byte| byte.is_ascii_hexdigit()),
                    "remote returned an invalid branch listing"
                );
                branches.push(name.to_owned());
            }
        }
        branches.sort();
        branches.dedup();
        ensure!(
            !branches.is_empty(),
            "the remote has no advertised branches"
        );
        if default
            .as_ref()
            .is_some_and(|name| !branches.contains(name))
        {
            default = None;
        }
        Ok(RemoteBranches { default, branches })
    }

    /// Lists branches in the existing local repository.
    ///
    /// # Errors
    /// Reports inaccessible folders, invalid repositories, and incomplete listings.
    pub fn local_branches(&self, path: &Path, cancellation: &Cancellation) -> Result<Vec<String>> {
        let output = self.checked(
            Some(path),
            &["for-each-ref", "--format=%(refname:strip=2)", "refs/heads"],
            cancellation,
        )?;
        ensure!(
            !output.ends_with("\n[output truncated]"),
            "local branch listing is too large to display safely"
        );
        Ok(output.lines().map(str::to_owned).collect())
    }
}
