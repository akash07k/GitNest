# Releasing GitNest

GitNest uses Velopack to produce an unsigned per-user installer and an
update-capable portable ZIP. No purchased code-signing certificate is required.
Unsigned binaries can show Windows SmartScreen or antivirus warnings.

## Local release artifacts

Install .NET 10 or a later compatible .NET runtime. If .NET 10 is unavailable,
the Velopack CLI can roll forward to a newer installed runtime.

From the repository root:

```powershell
.\build.bat installer
```

Artifacts are written to `Releases\velopack`:

- `GitNest-stable-Setup.exe`
- `GitNest-stable-Portable.zip`
- `GitNest-<version>-stable-full.nupkg`
- optional delta packages
- `releases.stable.json`
- `assets.stable.json`
- `RELEASES-stable`

The setup build is per-user and normally installs under `%LOCALAPPDATA%\GitNest`.
Installed and portable copies both retain update support.

## Publishing

Do not reuse an already-published Cargo version. Add a version heading and the
completed entries to `CHANGELOG.md`, bump `version` in `Cargo.toml`, then run:

```powershell
.\build.bat verify
.\build.bat release
.\build.bat installer
```

Before producing the release, run the interactive native UI and UIA tests in
`docs/development.md`. They must run serially in an unlocked interactive Windows
session. Record `build.bat verify`, release build, Velopack packaging, native UI,
accessibility, focused 0.2 UIA, and instance replacement results in the release
review.

Only after local validation, publish with:

```powershell
.\packaging\pack.ps1 -Publish
```

The script creates or merges the GitHub Release and its tag automatically. It
does not require a release to be created first.

Authentication priority is:

1. `-GitHubToken` or an existing `GITHUB_TOKEN`
2. the git-ignored root `.env`
3. the current `gh auth login` session

To use `.env`:

```powershell
Copy-Item .env.example .env
```

Then set:

```dotenv
GITHUB_TOKEN=<github-token>
```

For a one-command token:

```powershell
$env:GITHUB_TOKEN = "<release-token>"
.\packaging\pack.ps1 -Publish
Remove-Item Env:\GITHUB_TOKEN
```

The GitHub account needs write access to repository contents/releases.

## Delta updates

During publishing, `pack.ps1` downloads the previous stable feed before running
`vpk pack`. Velopack emits delta packages when it can derive a smaller update;
the first release contains only a full package. Full packages remain available
as fallback.

## Update behavior

- Automatic checks run at startup by default and can be disabled in Preferences.
- **Help > Check for Updates** always checks manually.
- Downloads are checksum-verified.
- The user confirms download/restart for a manual check.
- Installer and Velopack portable builds can self-update.
- A raw `target\release\gitnest.exe` or an older ordinary ZIP is not
  Velopack-managed and cannot self-update.

The update source is configured in `src\updates.rs`; the release repository is
configured in `packaging\pack.ps1`.

## Signing

Unsigned releases are supported. To add signing later, update the `vpk pack`
invocation in `packaging\pack.ps1` with the appropriate Velopack signing
parameters and keep certificate material outside the repository.
