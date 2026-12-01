use super::{
    Cancellation, Context, Git, OsStr, OsString, Output, Path, PushTarget, Result, WorktreeState,
    bail, config, ensure, logging, validate_github_url,
};

impl Git {
    pub(super) fn worktree_state(
        &self,
        path: &Path,
        cancellation: &Cancellation,
    ) -> Result<WorktreeState> {
        for state in [
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "rebase-merge",
            "rebase-apply",
            "sequencer",
            "BISECT_LOG",
            "index.lock",
        ] {
            let location = self.checked(
                Some(path),
                &["rev-parse", "--git-path", state],
                cancellation,
            )?;
            let location = Path::new(location.trim());
            let location = if location.is_absolute() {
                location.to_path_buf()
            } else {
                path.join(location)
            };
            if location.try_exists().with_context(|| {
                format!("checking Git state {}", config::display_path(&location))
            })? {
                return Ok(WorktreeState::Blocked(format!(
                    "interrupted or busy Git operation ({state}); finish it using installed Git"
                )));
            }
        }
        let status = self.checked(
            Some(path),
            &[
                "status",
                "--porcelain=v1",
                "--untracked-files=all",
                "--ignore-submodules=none",
            ],
            cancellation,
        )?;
        if !status.is_empty() {
            let unmerged = self.checked(Some(path), &["ls-files", "--unmerged"], cancellation)?;
            if !unmerged.is_empty() {
                return Ok(WorktreeState::Blocked(
                    "unresolved Git conflicts; resolve them using installed Git".into(),
                ));
            }
            return Ok(WorktreeState::Dirty);
        }
        Ok(WorktreeState::Clean)
    }

    pub(super) fn validate_remote(&self, url: &str) -> Result<()> {
        if self.allow_local_remotes && Path::new(url).is_absolute() {
            return Ok(());
        }
        validate_github_url(url)
    }

    pub(super) fn config_values(
        &self,
        path: &Path,
        key: &str,
        cancellation: &Cancellation,
    ) -> Result<Vec<String>> {
        let output = self.run_strings(Some(path), &["config", "--get-all", key], cancellation)?;
        match output.status.code() {
            Some(0) => Ok(output.stdout.lines().map(str::to_owned).collect()),
            Some(1) => Ok(Vec::new()),
            _ => bail!(
                "cannot read Git configuration {key}: {}",
                logging::redact(&output.stderr)
            ),
        }
    }

    pub(super) fn push_target(
        &self,
        path: &Path,
        branch: &str,
        upstream_remote: &str,
        upstream_ref: &str,
        cancellation: &Cancellation,
    ) -> Result<PushTarget> {
        let branch_key = format!("branch.{branch}.pushRemote");
        let remote = self
            .config_values(path, &branch_key, cancellation)?
            .into_iter()
            .last()
            .or(self
                .config_values(path, "remote.pushDefault", cancellation)?
                .into_iter()
                .last())
            .unwrap_or_else(|| upstream_remote.to_owned());
        ensure!(
            !remote.is_empty()
                && remote != "."
                && remote
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')),
            "configured push remote is invalid or unsupported"
        );
        let mirror_key = format!("remote.{remote}.mirror");
        let mirror = self.run_strings(
            Some(path),
            &["config", "--bool", "--get", &mirror_key],
            cancellation,
        )?;
        match mirror.status.code() {
            Some(0) => ensure!(
                mirror.stdout.trim() == "false",
                "push mirrors are not supported; configure a single branch push"
            ),
            Some(1) => {}
            _ => bail!(
                "cannot inspect push mirror setting: {}",
                logging::redact(&mirror.stderr)
            ),
        }
        let urls = self.checked(
            Some(path),
            &["remote", "get-url", "--push", "--all", &remote],
            cancellation,
        )?;
        let urls: Vec<_> = urls.lines().collect();
        ensure!(
            urls.len() == 1,
            "push remote must have exactly one destination URL"
        );
        self.validate_remote(urls[0])?;
        let local_ref = format!("refs/heads/{branch}");
        let refspec_key = format!("remote.{remote}.push");
        let refspecs = self.config_values(path, &refspec_key, cancellation)?;
        let reference = if refspecs.is_empty() {
            let mode = self
                .config_values(path, "push.default", cancellation)?
                .into_iter()
                .last()
                .unwrap_or_else(|| "simple".into());
            match mode.as_str() {
                "current" => local_ref,
                "simple" if remote != upstream_remote || upstream_ref == local_ref => local_ref,
                "upstream" if remote == upstream_remote => upstream_ref.to_owned(),
                "simple" => bail!(
                    "Git's simple push mode requires matching local and upstream branch names"
                ),
                "upstream" => bail!("Git's upstream push mode requires the upstream remote"),
                "matching" | "nothing" => {
                    bail!("Git's push mode does not select exactly one branch")
                }
                _ => bail!("unsupported Git push mode: {mode}"),
            }
        } else {
            ensure!(
                refspecs.len() == 1,
                "push remote must configure exactly one branch mapping"
            );
            let spec = &refspecs[0];
            ensure!(
                !spec.starts_with('+') && !spec.contains('*'),
                "forced and wildcard push mappings are not supported"
            );
            let (source, destination) = spec
                .split_once(':')
                .unwrap_or((spec.as_str(), spec.as_str()));
            ensure!(
                source == "HEAD" || source == branch || source == local_ref,
                "push mapping must use the checked-out branch"
            );
            ensure!(
                !destination.is_empty(),
                "push mappings cannot delete branches"
            );
            if destination.starts_with("refs/heads/") {
                destination.to_owned()
            } else {
                ensure!(
                    !destination.starts_with("refs/"),
                    "push mapping must target a branch, not another ref"
                );
                format!("refs/heads/{destination}")
            }
        };
        let checked =
            self.run_strings(Some(path), &["check-ref-format", &reference], cancellation)?;
        ensure!(
            checked.status.success() && reference.starts_with("refs/heads/"),
            "configured push branch is invalid"
        );
        Ok(PushTarget {
            remote,
            reference,
            url: urls[0].to_owned(),
        })
    }

    pub(super) fn pinned_remote_args(
        &self,
        path: &Path,
        target: &PushTarget,
        cancellation: &Cancellation,
    ) -> Result<Vec<String>> {
        let marker = tempfile::Builder::new()
            .prefix("gitnest-pin-")
            .tempfile()
            .context("creating a temporary Git destination marker")?;
        let nonce = marker
            .path()
            .file_name()
            .and_then(OsStr::to_str)
            .context("temporary Git destination marker is not Unicode")?;
        let alias = format!("{nonce}://");
        let args = vec![
            "-c".into(),
            format!("remote.{}.url=", target.remote),
            "-c".into(),
            format!("remote.{}.url={alias}", target.remote),
            "-c".into(),
            format!("remote.{}.pushurl=", target.remote),
            "-c".into(),
            format!("remote.{}.pushurl={alias}", target.remote),
            "-c".into(),
            format!("remote.{}.mirror=false", target.remote),
            "-c".into(),
            format!("url.{}.insteadOf={alias}", target.url),
        ];
        let mut query = args.clone();
        query.extend(
            ["remote", "get-url", "--push", "--all", &target.remote]
                .into_iter()
                .map(str::to_owned),
        );
        let output = self.run(
            Some(path),
            &query.into_iter().map(OsString::from).collect::<Vec<_>>(),
            cancellation,
        )?;
        ensure!(
            output.status.success()
                && output.stdout.lines().collect::<Vec<_>>() == [target.url.as_str()],
            "Git could not pin the verified push destination; no push was attempted"
        );
        Ok(args)
    }

    pub(super) fn run_pinned(
        &self,
        path: &Path,
        pinned: &[String],
        args: &[&str],
        cancellation: &Cancellation,
    ) -> Result<Output> {
        let args: Vec<OsString> = pinned
            .iter()
            .map(OsString::from)
            .chain(args.iter().map(OsString::from))
            .collect();
        self.run(Some(path), &args, cancellation)
    }

    pub(super) fn remote_branch_oid(
        &self,
        path: &Path,
        target: &PushTarget,
        pinned: &[String],
        cancellation: &Cancellation,
    ) -> Result<Option<String>> {
        let output = self.run_pinned(
            path,
            pinned,
            &[
                "ls-remote",
                "--exit-code",
                "--refs",
                "--",
                &target.remote,
                &target.reference,
            ],
            cancellation,
        )?;
        match output.status.code() {
            Some(2) => return Ok(None),
            Some(0) => {}
            _ => bail!(
                "cannot inspect push destination branch: {}",
                logging::redact(&output.stderr)
            ),
        }
        let entries: Vec<_> = output.stdout.lines().collect();
        ensure!(entries.len() == 1, "push destination branch is ambiguous");
        let (oid, reference) = entries[0]
            .split_once('\t')
            .context("push destination returned a malformed branch")?;
        ensure!(
            reference == target.reference
                && matches!(oid.len(), 40 | 64)
                && oid.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "push destination returned an invalid branch"
        );
        Ok(Some(oid.to_owned()))
    }

    pub(super) fn ensure_remote_commit(
        &self,
        path: &Path,
        target: &PushTarget,
        pinned: &[String],
        oid: &str,
        cancellation: &Cancellation,
    ) -> Result<()> {
        let revision = format!("{oid}^{{commit}}");
        let exists = self.run_strings(Some(path), &["cat-file", "-e", &revision], cancellation)?;
        if exists.status.success() {
            return Ok(());
        }
        let fetched = self.run_pinned(
            path,
            pinned,
            &[
                "fetch",
                "--progress",
                "--no-tags",
                "--no-recurse-submodules",
                "--no-write-fetch-head",
                "--refmap=",
                "--",
                &target.remote,
                &target.reference,
            ],
            cancellation,
        )?;
        ensure!(
            fetched.status.success(),
            "cannot fetch push destination for ancestry verification: {}",
            logging::redact(&fetched.stderr)
        );
        let exists = self.run_strings(Some(path), &["cat-file", "-e", &revision], cancellation)?;
        ensure!(
            exists.status.success(),
            "push destination changed while inspecting it; retry"
        );
        Ok(())
    }

    pub(super) fn branch_unchanged(
        &self,
        path: &Path,
        head: &str,
        branch: Option<&str>,
        upstream: Option<&str>,
        cancellation: &Cancellation,
    ) -> Result<bool> {
        let current =
            self.run_strings(Some(path), &["rev-parse", "--verify", "HEAD"], cancellation)?;
        let current_branch = self.run_strings(
            Some(path),
            &["symbolic-ref", "--quiet", "--short", "HEAD"],
            cancellation,
        )?;
        let current_upstream = self.run_strings(
            Some(path),
            &["rev-parse", "--symbolic-full-name", "@{upstream}"],
            cancellation,
        )?;
        Ok(current.status.success()
            && current_branch.status.success()
            && current_upstream.status.success()
            && current.stdout.trim() == head
            && Some(current_branch.stdout.trim()) == branch
            && Some(current_upstream.stdout.trim()) == upstream)
    }

    pub(super) fn ancestor(
        &self,
        path: &Path,
        earlier: &str,
        later: &str,
        cancellation: &Cancellation,
    ) -> Result<bool> {
        let output = self.run_strings(
            Some(path),
            &[
                "--no-replace-objects",
                "merge-base",
                "--is-ancestor",
                earlier,
                later,
            ],
            cancellation,
        )?;
        match output.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => bail!(
                "cannot inspect Git ancestry: {}",
                logging::redact(&output.stderr)
            ),
        }
    }
}
