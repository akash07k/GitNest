# Changelog

## 0.4.0

- Added discovery and bulk registration of existing repositories.
- Added repository list import and export.
- Clone repositories into a named folder within the selected parent folder.
- Improved synchronization preview coordination and handling of dialogs and
  accessibility notifications.
- Improved update package preparation and compatibility with newer .NET runtimes.
- Show an update confirmation in the foreground and an informational tray
  notification in the background.
- Avoid repeating the application name in the tray icon's accessible label.

## 0.3.0

- Added Pull only, Push only, and Two-way synchronization policies.
- Added global synchronization policies and per-repository overrides.
- Added a read-only sync preview before manual Sync, Retry, Sync All, and
  group synchronization.
- Added preview counts, branch/upstream details, push targets, dirty-worktree
  state, blockers, and keyboard/UI Automation support.
- Preserved legacy `push` configuration behavior for existing installations.
- Expanded privacy redaction for local build paths in synchronization history.

## 0.2.0

- Added persistent, bounded, redacted synchronization history with filters and
  copyable diagnostics.
- Added retry, group sync, Open Folder, Copy Diagnostics, and Open Logs quick
  actions.
- Added optional repository groups, a Group column/filter, and group-aware sync.
- Added tray count summaries for registered, syncing, queued, and attention
  repositories.
- Added global and per-repository notification policies and kept legacy 0.1
  preferences compatible.
- Added stable failure categories, suggested next actions, and richer details.
- Added global and per-repository weekday sync windows, including overnight
  local-time ranges and automatic deferral.
- Guarded concurrent remote branch changes with an expected-OID push lease.
- Expanded native UI and UI Automation coverage for 0.2 workflows.

## 0.1.1

- Show release notes in the manual update dialog.
- Use `GitNest` as the Windows notification sender identity.

## 0.1.0

- Added manual and scheduled GitHub repository synchronization.
- Added guarded fast-forward pulls and validated pushes of existing commits.
- Added dirty-worktree, divergence, branch, upstream, and push-destination safety checks.
- Added parallel repository processing with linked-worktree serialization.
- Added repository cloning, branch selection, search, filters, properties, and clipboard actions.
- Added native Windows accessibility, UI Automation notifications, tray controls, and keyboard shortcuts.
- Added self-updating installer and portable releases through Velopack.
- Added bounded logs, operation cancellation, atomic configuration updates, and release tooling.
