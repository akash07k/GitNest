# GitNest

A lightweight, portable Windows application for managing and synchronizing
GitHub repositories from the system tray.

## Download

Download either GitNest release from
[GitHub Releases](https://github.com/akash07k/GitNest/releases):

- **`GitNest-stable-Setup.exe`** installs GitNest for the current Windows user.
- **`GitNest-stable-Portable.zip`** runs without installation from a writable
  folder.

[Git for Windows](https://gitforwindows.org/) must be installed and available on
`PATH`. Release builds are currently unsigned, so Windows SmartScreen may show a
warning on first use.

## Start

The first window launch opens normally. Closing the window hides GitNest to the
system tray; use the tray menu or **File > Exit** to quit.

- Press **Ctrl+Alt+G** to show or focus GitNest.
- Launch `gitnest.exe` again while GitNest is running to restore the existing
  window.
- Launching a different GitNest executable path asks whether to exit the
  running copy and start the new one. This allows installed and development
  copies to replace each other without running concurrently.
- Windows startup is disabled by default. Enable it in Preferences if wanted.

## Add a repository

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

## Synchronization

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

Up to **64** repositories can synchronize concurrently; the default limit is
**16**. Linked worktrees that share one Git repository are serialized.

## Updates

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

- [Building and verification](docs/development.md)
- [Packaging and publishing releases](docs/releasing.md)

## License

GitNest is AGPL-3.0-only; see [LICENSE](LICENSE).
