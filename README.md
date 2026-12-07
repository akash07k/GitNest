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
- Choose which repositories use automatic synchronization and two-way sync.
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
- **Repository management** with search, status filters, per-repository details,
  copy-to-clipboard actions, and Explorer shortcuts.
- **Native accessibility** with Windows controls, keyboard navigation, and UI
  Automation notifications.
- **Tray operation** with global hotkey restore, automatic startup support, and
  single-instance handling.
- **Self-updating releases** for both installed and Velopack portable builds.
- **Bounded local diagnostics** with rotating logs and credential redaction.

## Download and install

Download either release asset from
[GitHub Releases](https://github.com/akash07k/GitNest/releases):

- **`GitNest-stable-Setup.exe`** installs GitNest for the current Windows user.
- **`GitNest-stable-Portable.zip`** runs without installation from a writable
  folder.

GitNest 0.1.0 targets Windows 11 x64.
[Git for Windows](https://gitforwindows.org/) must be installed and available on
`PATH`. Release builds are currently unsigned, so Windows SmartScreen may show a
warning on first use.

## Quick start

1. Install Git for Windows and confirm your Git credential helper or SSH
   configuration already works with GitHub.
2. Install GitNest, or extract the portable ZIP into a writable folder.
3. Start GitNest and choose **File > Add Repository**.
4. Register an existing local Git repository, or clone a GitHub HTTPS/SSH URL.
5. Optionally load branches, set a custom schedule, and review the two-way sync
   setting.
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
  `git@github.com:OWNER/REPOSITORY` SSH URL.

GitHub Enterprise is not currently supported. Authentication uses the
credential helper and SSH configuration already installed with Git.

The branch picker defaults to **Current branch**. Selecting a different local
branch does not switch the worktree: GitNest skips that repository until the
selected branch is checked out. During cloning, **Load branches** queries the
remote and can select a non-default branch.

### Synchronize safely

Automatic synchronization runs every **30 minutes** by default. Configure the
global interval in Preferences and repository-specific schedules in Properties.
Manual synchronization remains available when automatic synchronization is
disabled.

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

## Supported repositories

GitNest 0.1.0 supports GitHub.com repositories accessed through:

- credential-free `https://github.com/OWNER/REPOSITORY` URLs
- `git@github.com:OWNER/REPOSITORY` SSH URLs
- explicit `ssh://git@github.com/OWNER/REPOSITORY` URLs

GitHub Enterprise, other Git hosts, mirrors, wildcard refspecs, and forced push
configurations are not supported. GitNest also does not initialize or update
submodules.

## Updates and storage

Both Velopack installer and portable builds can update from GitHub Releases.
Automatic update checks are enabled by default and can be disabled in
Preferences. **Help > Check for Updates** always checks manually.

Installed settings are stored under `%LOCALAPPDATA%\GitNest`. Portable settings
and logs remain beside the portable application.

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
| Properties | Enter, Alt+Enter, or double-click |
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
  settings and Do Not Disturb.
- **A log is needed:** choose **Help > Open Logs**.

Removing a repository from GitNest does not delete its local files or Git
history.

## Development

- [Changelog](CHANGELOG.md)
- [Building and verification](docs/development.md)
- [Packaging and publishing releases](docs/releasing.md)

## License

GitNest is AGPL-3.0-only; see [LICENSE](LICENSE).
