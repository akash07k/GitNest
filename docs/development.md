# Development

## Prerequisites

- Latest stable Rust for `x86_64-pc-windows-msvc` (Rust 1.100 or newer)
- Visual Studio C++ Build Tools with the x64 C++ workload
- CMake and Ninja for wxDragon/wxWidgets dependencies
- LLVM/libclang for native bindings
- Git for Windows

## Build menu

Run `build.bat` from the repository root. It locates the Visual Studio and
LLVM installation and displays:

1. Debug build
2. Release build
3. Verify source
4. Verify and build Release
5. Clean build output
6. Build installer and portable updater package
0. Exit

The script also supports unattended commands:

```powershell
.\build.bat debug
.\build.bat release
.\build.bat verify
.\build.bat release-verify
.\build.bat installer
.\build.bat clean
```

## Commit hook

Install the repository's pre-commit line-limit hook once per clone:

```powershell
.\install-line-limit-hook.bat
```

The hook checks the exact staged content against the 600-nonblank-line limit.
Stage the hook before installing it and stage checker source and manifest
changes before committing, so the executed checker matches the index.
Ordinary verification checks both the index and the working tree.

The installer is compatible with hook managers in either order. With no
configured hook path and no existing default hooks or shared worktree
configuration, it selects `.githooks`. With a recognized dispatcher that
invokes a literal original-hook path, it installs into that path without
changing `core.hooksPath`. This includes Underlay.

For a custom manager without an exposed original path, pass its preserved
original directory explicitly:

```powershell
.\install-line-limit-hook.bat --hook-dir C:\path\to\original-hooks
```

The installer never replaces a different existing pre-commit hook. It refuses
to bypass existing default hooks or automatically modify shared global hooks.
For opaque managers, `--hook-dir` does not configure the manager; ensure it
actually invokes the installed hook.

When adding the hook to Git for the first time, record its executable mode:
`git update-index --chmod=+x .githooks/pre-commit` after staging it.

Release output is `target\release\gitnest.exe`. `.cargo\config.toml` enables
static CRT linkage for the Windows target.

## Manual verification

From an x64 Visual Studio developer shell:

```powershell
cargo run --manifest-path tools\line-limit\Cargo.toml
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test
cargo doc --no-deps
cargo build --release
.\tests\build_menu_tests.ps1
.\tests\desktop_audio_tests.ps1
```

Source and test files are limited to 600 nonblank lines, including comments.
Generated, vendored, and package-output directories are excluded. Exact-path
exceptions require an explicit reason and approval.

## Native UI smoke test

```powershell
.\tests\native_ui.ps1 -Executable .\target\release\gitnest.exe
```

This uses WinApp CLI against an isolated portable copy. It checks initial focus,
Add/Cancel, branch controls, hiding and second-launch restoration, accessible
columns, executable size, memory, launch latency, and idle CPU.

`.\tests\instance_replace.ps1` separately verifies that launching a copy from a
different executable path prompts, gracefully exits the old instance, and starts
the replacement, including when the old copy has a modal dialog open. This is
useful when testing a development build beside an installed release.

The 0.2 native smoke also verifies group/filter controls, retry and group-sync
buttons, and the complete History dialog. It also verifies the global
Synchronization policy preference.

Run accessibility proofs from PowerShell 7 so the desktop cue dependency and
native UI Automation remain available:

```powershell
$listener = Get-ChildItem .\target\debug\build\gitnest\*\out\uia_notifications-*.exe |
    Select-Object -First 1 -ExpandProperty FullName
.\tests\native_ui.ps1 -Listener $listener
.\tests\accessibility_ui.ps1 -Listener $listener -WithRepository
.\tests\branch_uia.ps1 -Listener $listener
.\tests\instance_replace.ps1
```

Pass `-Listener` to `native_ui.ps1` to include bulk UIA notification checks.
`accessibility_ui.ps1` verifies foreground UIA delivery/suppression, clipboard
paths, 0.2 notification/window persistence, modal protection, and exit focus.
`branch_uia.ps1` verifies branch loading, History, group sync, preview, retry,
queued sync, and manual update outcomes with the real UIA event source. Run desktop
scripts serially because they reserve native controls and a global test hotkey.

These tests require an interactive Windows session. They create isolated
configuration roots and use a reserved hotkey, but should still not run while
someone is using the desktop because native controls take focus and the scripts
play start/end audio cues.

## Architecture

- `src\git\`: guarded Git process execution, repository access, synchronization,
  destination pinning, expected-OID push leases, and safety tests.
- `src\history.rs`: bounded redaction, retention, and atomic history storage.
- `src\runtime\`: public API, bounded coordinator, command handling, scheduling,
  sync-window deferral, retries, group actions, and focused runtime tests.
- `src\ui\app\`: construction, bindings, list state, commands, runtime events,
  repository dialogs, preferences, History, tray summary, and UI helpers/tests.
- `src\updates.rs`: Velopack locator, GitHub Releases update checks, download,
  and storage-root selection.
- `src\windows\`: typed Windows APIs for hotkeys, startup, foreground restore,
  process-safe signaling, and UI Automation notifications.
- `tools\line-limit\`: 600-line policy checker and hook installer.

## Windows integration

Application Windows calls use Microsoft's typed `windows` crate. Use
`windows-sys` only where the typed API cannot express a required operation and
document that exception.

wxDragon owns the native widgets and tray UI. GUI handles remain on the GUI
thread. FFI and unsafe blocks document their ownership and lifetime guarantees.
