# GitNest

GitNest is an accessible Windows application that keeps multiple GitHub
repositories synchronized from one small, native tray app.

Add local repositories or clone from GitHub, choose a synchronization schedule,
and let GitNest safely fast-forward incoming work and publish commits that
already exist in your working tree. GitNest does not replace Git: it automates
the repetitive pull-and-push workflow while leaving conflict resolution,
committing, branching, and authentication to installed Git.

> [!IMPORTANT]
> GitNest synchronizes existing commits. It never creates commits, stages
> files, stashes work, rebases, switches branches, or force-pushes.

## Why GitNest

- Monitor and synchronize many repositories without opening a terminal for
  each one.
- Keep GitHub repositories current in the background on a predictable schedule.
- Push existing local commits through Git's configured destination while
  protecting unsafe or ambiguous push configurations.
- Group repositories, filter by group, and synchronize a group in one action.
- Schedule automatic synchronization inside selected local-time windows.
- Choose global and per-repository notification policies.
- Review bounded synchronization history, retry attention states, and copy
  redacted diagnostics.
- Use an installable app or a portable build that keeps its data beside the
  executable.

## Common use cases

- Keep a Windows development machine's active projects current before work.
- Maintain a personal dashboard for repositories spread across several folders.
- Run pull-only automation for repositories where local pushes must stay manual.
- Publish already-committed work from a dirty worktree without touching
  uncommitted files.
- Clone a selected GitHub branch and register it for future synchronization.

## Features

- **Manual and automatic sync** with global and per-repository intervals.
- **Guarded two-way synchronization** with fast-forward-only pulls and
  validated push destinations.
- **Dirty-worktree protection**: incoming changes are not pulled into uncommitted
  work.
- **Branch awareness** for current, local, default, and explicitly selected
  branches.
- **Parallel processing** for up to 64 repositories, 16 by default. Linked
  worktrees that share one Git repository run serially.
- **Repository groups** with one optional group per repository, list filtering,
  and **Sync Current Group**.
- **Retry and quick actions** for failed, missing, partial, or skipped results,
  including Open Folder, Copy Diagnostics, and Open Logs.
- **Selective sync policy** with Pull only, Push only, and Two-way modes at global
  and per-repository scope.
- **Sync preview** before manual Sync, Retry, and group actions. The preview
  shows policy, incoming/outgoing commits, branch/upstream, push target, dirty
  state, and blockers without changing worktree files or history.
- **Synchronization history** with the latest 100 attempts per repository,
  historical group snapshots, filters, and copyable details.
- **Sync windows** with global or per-repository local-time weekday ranges,
  including overnight windows. Manual actions always run immediately.
- **Notification policies** with All results, Attention only, and Off choices,
  globally and per repository.
- **Richer failure details** with stable categories, suggested next actions,
  and bounded credential-redacted diagnostics.
- **Repository management** with search, status filters, per-repository details,
  copy-to-clipboard actions, and Explorer shortcuts.
- **Bulk onboarding** by discovering local repositories or importing a portable
  TOML repository list.
- **Native accessibility** with Windows controls, keyboard navigation, and UI
  Automation notifications.
- **Tray operation** with total/syncing/queued/attention summaries, global
  hotkey restore, automatic startup support, and single-instance handling.
- **Self-updating releases** for both installed and Velopack portable builds.
- **Bounded local diagnostics** with rotating logs and credential redaction.

## Download and install

Download either release asset from
[GitHub Releases](https://github.com/akash07k/GitNest/releases):

- **`GitNest-stable-Setup.exe`** installs GitNest for the current Windows user.
- **`GitNest-stable-Portable.zip`** runs without installation from a writable
  folder.

GitNest 0.3.0 targets Windows 11 x64.
[Git for Windows](https://gitforwindows.org/) must be installed and available on
`PATH`. Release builds are currently unsigned, so Windows SmartScreen may show a
warning on first use.

## Quick start

1. Install Git for Windows and confirm your Git credential helper or SSH
   configuration already works with GitHub.
2. Install GitNest, or extract the portable ZIP into a writable folder.
3. Start GitNest and choose **File > Add Repository**.
4. Register an existing local Git repository, or clone a GitHub HTTPS/SSH URL.
5. Optionally load branches, choose a group, set a schedule/window and
   notification policy, and review the two-way sync setting.
6. Select the repository and use **Sync Selected**, or let its schedule run in
   the tray.

GitNest uses your installed Git configuration. It does not store a separate
GitHub token.

## Using GitNest

The first window launch opens normally. Closing the window hides GitNest to the
system tray; use the tray menu or **File > Exit** to quit.

- Press **Ctrl+Alt+G** to show or focus GitNest.
- Launch `gitnest.exe` again while GitNest is running to restore the existing
  window.
- Launching a different GitNest executable path asks whether to exit the
  running copy and start the new one. This allows installed and development
  copies to replace each other without running concurrently.
- Windows startup is disabled by default. Enable it in Preferences if wanted.

### Add a repository

Choose **File > Add Repository**:

- **Existing Folder** registers a local Git repository with a supported GitHub
  remote.
- **Clone from GitHub** clones `https://github.com/OWNER/REPOSITORY` or a
  `git@github.com:OWNER/REPOSITORY` SSH URL. Choose a parent folder and review
  the suggested, editable repository folder name and full destination. An
  existing destination must be empty; partial clone files are kept on failure
  or cancellation.

GitHub Enterprise is not currently supported. Authentication uses the
credential helper and SSH configuration already installed with Git.

The branch picker defaults to **Current branch**. Selecting a different local
branch does not switch the worktree: GitNest skips that repository until the
selected branch is checked out. During cloning, **Load branches** queries the
remote and can select a non-default branch.

### Add several existing repositories

Choose **File > Find Repositories**, select a parent folder, and select the
repositories to add. The search includes nested folders and linked worktrees,
stops at repository roots, and skips directory links and junctions. Unsupported
or already registered repositories are shown but cannot be added. Automatic
synchronization is off by default for this action. The result reports the
number added and individual failures.

Use **File > Export Repository List** to save repository paths and
per-repository settings to a separate TOML file. **File > Import Repository
List** lets you select entries to merge; existing registrations are left
unchanged. Import requires the saved paths to exist on this computer and does
not clone or relocate repositories. Imported automatic-sync settings are
restored, so enabled entries can later pull or push according to the receiving
installation's global settings. The list excludes credentials, remote URLs,
global settings, and internal repository IDs.

### Synchronize safely

Automatic synchronization runs every **30 minutes** by default. Configure the
global interval in Preferences and repository-specific schedules in Properties.
Manual synchronization remains available when automatic synchronization is
disabled.

Manual Sync, Retry, Sync All, and Sync Group open a preview first. Review the
selected branch, incoming/outgoing commits, push destination, and blockers;
choose **Sync** to continue or **Cancel** to make no change. Automatic sync
continues directly and never opens a preview.

The synchronization policy can be **Pull only**, **Push only**, or **Two-way**.
Preferences sets the global default; Properties overrides one repository.
Pull only never pushes, Push only never merges incoming commits, and Two-way
preserves guarded pull-then-push behavior.

Optional sync windows limit only automatic synchronization. Select allowed
weekdays plus start/end times in Preferences, or inherit, disable, or override
that window in Properties. Overnight ranges use the start day's weekday. Active
jobs finish when a window closes; newly due automatic jobs wait for the next
opening. Manual Sync and Retry do not wait for a window.

Two-way synchronization is enabled by default:

- Pulls fast-forwardable incoming commits.
- Pushes existing local commits using Git's configured push destination.
- Never creates commits, stages files, stashes, rebases, switches branches, or
  force-pushes.
- Never pulls incoming changes into a dirty worktree.
- Pushes committed HEAD from a dirty worktree without changing uncommitted
  files.
- Skips divergent history, missing destination branches, interrupted Git
  operations, and unsafe or ambiguous push configurations.

Disable two-way synchronization globally in Preferences or for one repository
in Properties to make that repository pull-only.

GitNest records skipped or partial work instead of applying an unsafe fallback.
Examples include dirty worktrees with incoming changes, divergent history,
missing destination branches, interrupted Git operations, and conflicting push
configuration.

### Groups, retry, and history

Assign one optional group to a repository from Add or Properties. The list and
group filter use the same normalized group membership. **Sync Current Group**
queues the repositories in the selected named or Ungrouped filter without
duplicating work that is already active or queued.

**Retry Needs Attention** retries selected repositories whose latest terminal
state is Failed, Missing folder, Partially synced, or Skipped. Retry bypasses
automatic-sync windows. Open the repository list context menu for Sync,
Properties, Open Folder, Copy, Copy Path, Copy Diagnostics, Open Logs, and
Remove.

**Help > Synchronization History** shows a bounded, read-only history with
repository, group, status, origin, branch, duration, and diagnostic filters.
Open it while a repository is selected to filter to that repository initially.
Repository details show the latest failure category and next-action hint.
Copy Diagnostics works with the selected row or history record.

### Notifications and accessibility

Preferences defines the global automatic-result policy, and Properties can
override it for one repository:

- **All results** announces and may display successful or attention results.
- **Attention only** announces failures, skipped/partial work, missing folders,
  and blocked incoming changes.
- **Off** suppresses unsolicited automatic tray balloons. Manual commands and
  important foreground UI Automation feedback remain available.

The tray tooltip and disabled summary item report all registered repositories,
including those hidden by the current list filter. Native controls, keyboard
focus, and UI Automation notifications cover user-triggered actions, terminal
sync outcomes, history, groups, retry, deferral, and update results.

## Supported repositories

GitNest 0.3.0 supports GitHub.com repositories accessed through:

- credential-free `https://github.com/OWNER/REPOSITORY` URLs
- `git@github.com:OWNER/REPOSITORY` SSH URLs
- explicit `ssh://git@github.com/OWNER/REPOSITORY` URLs

GitHub Enterprise, other Git hosts, mirrors, wildcard refspecs, and forced push
configurations are not supported. GitNest also does not initialize or update
submodules.

## Updates and storage

Both Velopack installer and portable builds can update from GitHub Releases.
Automatic update checks are enabled by default and can be disabled in
Preferences. When an update is available, GitNest shows a confirmation dialog
if it is in the foreground, or an informational Windows notification otherwise.
To update from the background notification, open GitNest and select
**Help > Check for Updates**. Downloading and restarting requires confirmation.

Installed settings are stored under `%LOCALAPPDATA%\GitNest`. Portable settings
and logs remain beside the portable application. `config.toml` contains
preferences and repository definitions; `history.toml` contains at most 100
redacted records per current repository. History load or save failures are
reported without blocking startup or synchronization.

## Keyboard shortcuts

| Command | Shortcut |
| --- | --- |
| Add repository | Ctrl+N |
| Search | Ctrl+F |
| Copy selected rows | Ctrl+C in the repository list |
| Preferences | Ctrl+, |
| Exit | Ctrl+Alt+X |
| Sync selected | Ctrl+R |
| Sync all | Ctrl+Shift+R |
| Download update and restart | Alt+D in the update confirmation |
| Defer update | Alt+L in the update confirmation |
| Properties | Enter, Alt+Enter, or double-click |
| History | Help menu > Synchronization History |
| Remove selected | Delete in the repository list |
| Select all rows | Ctrl+A in the repository list |
| Context menu | Shift+F10 or Application key |

The repository list, dialogs, menus, and status messages use native Windows
accessibility controls and UI Automation notifications.

## Troubleshooting

- **A repository is skipped:** open its details and read the status message.
  Resolve branch, upstream, divergence, credentials, or dirty-worktree issues
  with installed Git.
- **Authentication fails:** test the repository with installed Git first.
  GitNest uses the same credential helper and SSH configuration.
- **A scheduled sync has no update notification:** check Windows notification
  settings and Do Not Disturb, then review global and repository notification
  policies.
- **Automatic sync waits:** review the selected global or repository sync
  window. Details show the next allowed attempt; manual Sync and Retry bypass
  the window.
- **A failure needs investigation:** open the repository details or History,
  then choose Copy Diagnostics. Raw command output and credentials are not
  persisted.
- **A log is needed:** choose **Help > Open Logs**.

Removing a repository from GitNest does not delete its local files or Git
history.

## Development

- [Changelog](CHANGELOG.md)
- [Building and verification](docs/development.md)
- [Packaging and publishing releases](docs/releasing.md)

## License

GitNest is AGPL-3.0-only; see [LICENSE](LICENSE).
