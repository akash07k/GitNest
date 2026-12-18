param(
    [Parameter(Mandatory = $true)][string]$Listener,
    [string]$Executable = (Join-Path $PSScriptRoot '..\target\debug\gitnest.exe')
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'desktop_audio.ps1')
$Executable = (Resolve-Path -LiteralPath $Executable).Path
$Listener = (Resolve-Path -LiteralPath $Listener).Path
$null = Get-Command winapp -ErrorAction Stop
$null = Get-Command git -ErrorAction Stop
$work = Join-Path ([IO.Path]::GetTempPath()) ('gitnest-branch-uia-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $work
$env:WINAPP_UI_WORKFLOW_ID = 'gitnest-branch-uia-' + [guid]::NewGuid().ToString('N')
$app = $null
$listenerProcess = $null
$failed = $true

function Invoke-Ui {
    param([string[]]$Arguments)
    $output = & winapp @Arguments --json 2>&1
    if ($LASTEXITCODE -ne 0) {
        throw "winapp failed: $($Arguments -join ' ')`n$($output -join "`n")"
    }
    ($output -join "`n") | ConvertFrom-Json
}

try {
    try { Play-DesktopCue Start }
    catch { throw "Desktop audio cues unavailable: $_" }
    Start-Sleep -Seconds 3

    $appFolder = Join-Path $work 'app'
    $repository = Join-Path $work 'repository'
    $null = New-Item -ItemType Directory -Path $appFolder, $repository
    Copy-Item -LiteralPath $Executable -Destination (Join-Path $appFolder 'gitnest.exe')
    @'
[settings]
automatic = false
automatic_updates = false
startup = false
hotkey = "Ctrl+Alt+Shift+F24"

[[repositories]]
id = 1
name = "Missing Fixture"
path = "missing"
automatic = false
group = "Work"
'@ | Set-Content -LiteralPath (Join-Path $appFolder 'config.toml') -Encoding utf8
    @'
[[records]]
repository_id = 1
repository_name = "Missing Fixture"
group = "Work"
attempted_at = 1700000000
automatic = false
status = "Missing folder"
message = "repository folder is missing"
duration_ms = 1
'@ | Set-Content -LiteralPath (Join-Path $appFolder 'history.toml') -Encoding utf8
    & git -C $repository init -b main
    & git -C $repository config user.name 'GitNest Test'
    & git -C $repository config user.email 'test@example.invalid'
    & git -C $repository config commit.gpgSign false
    & git -C $repository commit --allow-empty -m initial
    & git -C $repository remote add origin 'https://github.com/akash07k/GitNest.git'
    if ($LASTEXITCODE -ne 0) { throw 'Could not create the branch-list fixture.' }

    $app = Start-Process -FilePath (Join-Path $appFolder 'gitnest.exe') -ArgumentList '--ui-test' `
        -PassThru -NoNewWindow -RedirectStandardOutput (Join-Path $work 'app-out.txt') `
        -RedirectStandardError (Join-Path $work 'app-err.txt')
    $ready = Invoke-Ui -Arguments @(
        'ui', 'wait-for', 'Repositories', '--type', 'List', '-a', "$($app.Id)", '--timeout', '10000'
    )
    if (-not $ready.found) { throw 'The GitNest repository list did not appear.' }
    $null = Invoke-Ui -Arguments @('ui', 'focus', '-a', "$($app.Id)")
    $app.Refresh()
    $env:GITNEST_UIA_TEST_HWND = "$($app.MainWindowHandle.ToInt64())"
    $env:GITNEST_UIA_TEST_ACTIVITY = 'gitnest.branches'
    $env:GITNEST_UIA_TEST_TEXT = '1 branch available.'
    $env:GITNEST_UIA_TEST_TIMEOUT_SECONDS = '20'
    $listenerOutput = Join-Path $work 'listener-out.txt'
    $listenerError = Join-Path $work 'listener-err.txt'
    $listenerProcess = Start-Process -FilePath $Listener -ArgumentList '--ignored', '--nocapture' `
        -PassThru -NoNewWindow -RedirectStandardOutput $listenerOutput `
        -RedirectStandardError $listenerError
    $wait = [Diagnostics.Stopwatch]::StartNew()
    do {
        if ($listenerProcess.HasExited) { throw 'The UIA listener exited before subscribing.' }
        if ((Test-Path -LiteralPath $listenerOutput) -and
            ((Get-Content -LiteralPath $listenerOutput -Raw) -match 'GITNEST_UIA_READY')) { break }
        Start-Sleep -Milliseconds 100
    } while ($wait.ElapsedMilliseconds -lt 10000)
    if ($wait.ElapsedMilliseconds -ge 10000) { throw 'The UIA listener did not become ready.' }

    $null = Invoke-Ui -Arguments @('ui', 'invoke', 'Add Repository...', '-a', "$($app.Id)")
    $null = Invoke-Ui -Arguments @(
        'ui', 'send-keys', $repository, '--verbatim', '--target', 'Local folder',
        '--via', 'send-input', '-a', "$($app.Id)"
    )
    $null = Invoke-Ui -Arguments @(
        'ui', 'set-value', 'Group', 'Work', '--type', 'Edit', '-a', "$($app.Id)"
    )
    $windows = Invoke-Ui -Arguments @('ui', 'list-windows', '-a', "$($app.Id)")
    $repositoryDialog = $windows | Where-Object { $_.title -eq 'Add Repository' } |
        Select-Object -First 1
    if (-not $repositoryDialog) { throw 'The Add Repository window was not discoverable.' }
    $loadButton = Invoke-Ui -Arguments @(
        'ui', 'wait-for', '6200', '--type', 'Button',
        '-w', "$($repositoryDialog.hwnd)", '--timeout', '10000'
    )
    if (-not $loadButton.found) { throw 'The local branch load button did not become ready.' }
    $null = Invoke-Ui -Arguments @(
        'ui', 'invoke', '6200', '--type', 'Button',
        '-w', "$($repositoryDialog.hwnd)"
    )
    if (-not $listenerProcess.WaitForExit(25000) -or $listenerProcess.ExitCode -ne 0) {
        throw "Branch-load UIA notification was not delivered:`n$(Get-Content -LiteralPath $listenerOutput -Raw)`n$(Get-Content -LiteralPath $listenerError -Raw)"
    }
    $null = Invoke-Ui -Arguments @('ui', 'invoke', 'Add', '--type', 'Button', '-a', "$($app.Id)")
    $registered = Invoke-Ui -Arguments @(
        'ui', 'wait-for', 'repository', '--type', 'ListItem', '-a', "$($app.Id)", '--timeout', '15000'
    )
    if (-not $registered.found) { throw 'The local repository was not registered.' }

    $null = Invoke-Ui -Arguments @(
        'ui', 'click', 'Missing Fixture', '--type', 'ListItem', '-a', "$($app.Id)"
    )
    $env:GITNEST_UIA_TEST_ACTIVITY = 'gitnest.history'
    $env:GITNEST_UIA_TEST_TEXT = '1 history records shown.'
    $historyOutput = Join-Path $work 'history-out.txt'
    $historyError = Join-Path $work 'history-err.txt'
    $listenerProcess = Start-Process -FilePath $Listener -ArgumentList '--ignored', '--nocapture' `
        -PassThru -NoNewWindow -RedirectStandardOutput $historyOutput `
        -RedirectStandardError $historyError
    $wait.Restart()
    do {
        if ($listenerProcess.HasExited) { throw 'The history listener exited before subscribing.' }
        if ((Test-Path -LiteralPath $historyOutput) -and
            ((Get-Content -LiteralPath $historyOutput -Raw) -match 'GITNEST_UIA_READY')) { break }
        Start-Sleep -Milliseconds 100
    } while ($wait.ElapsedMilliseconds -lt 10000)
    if ($wait.ElapsedMilliseconds -ge 10000) { throw 'The history listener did not become ready.' }
    $null = Invoke-Ui -Arguments @(
        'ui', 'send-keys', 'alt+h', '--via', 'send-input', '-a', "$($app.Id)"
    )
    $null = Invoke-Ui -Arguments @(
        'ui', 'invoke', 'Synchronization History...', '--type', 'MenuItem', '-a', "$($app.Id)"
    )
    if (-not $listenerProcess.WaitForExit(12000) -or $listenerProcess.ExitCode -ne 0) {
        throw "History-open UIA notification was not delivered:`n$(Get-Content -LiteralPath $historyOutput -Raw)`n$(Get-Content -LiteralPath $historyError -Raw)"
    }
    $historyWindows = Invoke-Ui -Arguments @('ui', 'list-windows', '-a', "$($app.Id)")
    $historyDialog = $historyWindows | Where-Object { $_.title -eq 'Synchronization History' } |
        Select-Object -First 1
    if (-not $historyDialog) { throw 'The Synchronization History window was not discoverable.' }
    $recordDetails = Invoke-Ui -Arguments @(
        'ui', 'get-value', 'Selected history record details',
        '-w', "$($historyDialog.hwnd)"
    )
    if (-not $recordDetails.text.Contains("Repository: Missing Fixture")) {
        throw 'The persisted history record details were not shown.'
    }
    $null = Invoke-Ui -Arguments @(
        'ui', 'invoke', 'Close', '--type', 'Button', '-w', "$($historyDialog.hwnd)"
    )
    $null = Invoke-Ui -Arguments @(
        'ui', 'click', 'repository', '--type', 'ListItem', '-a', "$($app.Id)"
    )

    $env:GITNEST_UIA_TEST_ACTIVITY = 'gitnest.preview'
    $env:GITNEST_UIA_TEST_TEXT = 'Preparing synchronization preview.'
    $previewOutput = Join-Path $work 'preview-out.txt'
    $previewError = Join-Path $work 'preview-err.txt'
    $listenerProcess = Start-Process -FilePath $Listener -ArgumentList '--ignored', '--nocapture' `
        -PassThru -NoNewWindow -RedirectStandardOutput $previewOutput `
        -RedirectStandardError $previewError
    $wait.Restart()
    do {
        if ($listenerProcess.HasExited) { throw 'The preview listener exited before subscribing.' }
        if ((Test-Path -LiteralPath $previewOutput) -and
            ((Get-Content -LiteralPath $previewOutput -Raw) -match 'GITNEST_UIA_READY')) { break }
        Start-Sleep -Milliseconds 100
    } while ($wait.ElapsedMilliseconds -lt 10000)
    if ($wait.ElapsedMilliseconds -ge 10000) { throw 'The preview listener did not become ready.' }
    $null = Invoke-Ui -Arguments @(
        'ui', 'send-keys', 'ctrl+r', '--via', 'send-input', '-a', "$($app.Id)"
    )
    if (-not $listenerProcess.WaitForExit(12000) -or $listenerProcess.ExitCode -ne 0) {
        throw "Preview UIA notification was not delivered:`n$(Get-Content -LiteralPath $previewOutput -Raw)`n$(Get-Content -LiteralPath $previewError -Raw)"
    }
    $previewReady = Invoke-Ui -Arguments @(
        'ui', 'wait-for', 'Preview synchronization', '-a', "$($app.Id)", '--timeout', '10000'
    )
    if (-not $previewReady.found) { throw 'Manual Sync did not open the preview dialog.' }
    $previewWindows = Invoke-Ui -Arguments @('ui', 'list-windows', '-a', "$($app.Id)")
    $previewDialog = $previewWindows | Where-Object { $_.title -eq 'Preview synchronization' } |
        Select-Object -First 1
    if (-not $previewDialog) { throw 'The Preview synchronization window was not discoverable.' }
    Start-Sleep -Seconds 2
    $logs = Join-Path $appFolder 'logs'
    if (Test-Path -LiteralPath $logs) {
        $reentrant = Get-ChildItem -LiteralPath $logs -Filter '*.log' |
            Select-String -Pattern 'Re-entrant invocation .* skipped'
        if ($reentrant) { throw "Preview caused skipped callbacks: $reentrant" }
    }
    $null = Invoke-Ui -Arguments @(
        'ui', 'invoke', 'Cancel sync preview', '--type', 'Button',
        '-w', "$($previewDialog.hwnd)"
    )

    $null = Invoke-Ui -Arguments @(
        'ui', 'click', 'Missing Fixture', '--type', 'ListItem', '-a', "$($app.Id)"
    )
    $env:GITNEST_UIA_TEST_ACTIVITY = 'gitnest.preview'
    $env:GITNEST_UIA_TEST_TEXT = 'Preparing synchronization preview.'
    $missingOutput = Join-Path $work 'missing-out.txt'
    $missingError = Join-Path $work 'missing-err.txt'
    $listenerProcess = Start-Process -FilePath $Listener -ArgumentList '--ignored', '--nocapture' `
        -PassThru -NoNewWindow -RedirectStandardOutput $missingOutput `
        -RedirectStandardError $missingError
    $wait.Restart()
    do {
        if ($listenerProcess.HasExited) { throw 'The missing-repository preview listener exited before subscribing.' }
        if ((Test-Path -LiteralPath $missingOutput) -and
            ((Get-Content -LiteralPath $missingOutput -Raw) -match 'GITNEST_UIA_READY')) { break }
        Start-Sleep -Milliseconds 100
    } while ($wait.ElapsedMilliseconds -lt 10000)
    if ($wait.ElapsedMilliseconds -ge 10000) { throw 'The missing-repository preview listener did not become ready.' }
    $null = Invoke-Ui -Arguments @(
        'ui', 'send-keys', 'ctrl+r', '--via', 'send-input', '-a', "$($app.Id)"
    )
    if (-not $listenerProcess.WaitForExit(15000) -or $listenerProcess.ExitCode -ne 0) {
        throw "Missing-repository preview UIA notification was not delivered:`n$(Get-Content -LiteralPath $missingOutput -Raw)`n$(Get-Content -LiteralPath $missingError -Raw)"
    }
    $previewReady = Invoke-Ui -Arguments @(
        'ui', 'wait-for', 'Preview synchronization', '-a', "$($app.Id)", '--timeout', '10000'
    )
    if (-not $previewReady.found) { throw 'Missing-repository Sync did not open the preview dialog.' }
    $previewWindows = Invoke-Ui -Arguments @('ui', 'list-windows', '-a', "$($app.Id)")
    $previewDialog = $previewWindows | Where-Object { $_.title -eq 'Preview synchronization' } |
        Select-Object -First 1
    if (-not $previewDialog) { throw 'The missing-repository Preview window was not discoverable.' }
    $previewDetails = Invoke-Ui -Arguments @(
        'ui', 'get-value', 'Sync preview details', '-a', "$($app.Id)"
    )
    if (-not $previewDetails.text.Contains('Missing')) {
        throw 'The missing-repository preview did not show the blocker.'
    }
    $null = Invoke-Ui -Arguments @(
        'ui', 'invoke', 'Cancel sync preview', '--type', 'Button',
        '-w', "$($previewDialog.hwnd)"
    )

    $null = Invoke-Ui -Arguments @(
        'ui', 'focus', 'Repository group filter', '-a', "$($app.Id)"
    )
    $null = Invoke-Ui -Arguments @(
        'ui', 'send-keys', 'end enter', '--via', 'send-input', '-a', "$($app.Id)"
    )
    $selectedGroup = Invoke-Ui -Arguments @(
        'ui', 'get-value', 'Repository group filter', '-a', "$($app.Id)"
    )
    if ($selectedGroup.text -ne 'Work') {
        throw "The repository group filter did not select Work: $($selectedGroup.text)"
    }
    $env:GITNEST_UIA_TEST_ACTIVITY = 'gitnest.preview'
    $env:GITNEST_UIA_TEST_TEXT = 'Preparing synchronization preview.'
    $groupOutput = Join-Path $work 'group-out.txt'
    $groupError = Join-Path $work 'group-err.txt'
    $listenerProcess = Start-Process -FilePath $Listener -ArgumentList '--ignored', '--nocapture' `
        -PassThru -NoNewWindow -RedirectStandardOutput $groupOutput `
        -RedirectStandardError $groupError
    $wait.Restart()
    do {
        if ($listenerProcess.HasExited) { throw 'The group listener exited before subscribing.' }
        if ((Test-Path -LiteralPath $groupOutput) -and
            ((Get-Content -LiteralPath $groupOutput -Raw) -match 'GITNEST_UIA_READY')) { break }
        Start-Sleep -Milliseconds 100
    } while ($wait.ElapsedMilliseconds -lt 10000)
    if ($wait.ElapsedMilliseconds -ge 10000) { throw 'The group listener did not become ready.' }
    $null = Invoke-Ui -Arguments @(
        'ui', 'invoke', 'Sync Current Group', '--type', 'Button', '-a', "$($app.Id)"
    )
    if (-not $listenerProcess.WaitForExit(12000) -or $listenerProcess.ExitCode -ne 0) {
        throw "Group sync UIA acknowledgement was not delivered:`n$(Get-Content -LiteralPath $groupOutput -Raw)`n$(Get-Content -LiteralPath $groupError -Raw)"
    }
    $previewReady = Invoke-Ui -Arguments @(
        'ui', 'wait-for', 'Preview synchronization', '-a', "$($app.Id)", '--timeout', '10000'
    )
    if (-not $previewReady.found) { throw 'Group Sync did not open the preview dialog.' }
    $previewWindows = Invoke-Ui -Arguments @('ui', 'list-windows', '-a', "$($app.Id)")
    $previewDialog = $previewWindows | Where-Object { $_.title -eq 'Preview synchronization' } |
        Select-Object -First 1
    if (-not $previewDialog) { throw 'The group Preview window was not discoverable.' }
    $null = Invoke-Ui -Arguments @(
        'ui', 'invoke', 'Cancel sync preview', '--type', 'Button',
        '-w', "$($previewDialog.hwnd)"
    )

    $env:GITNEST_UIA_TEST_ACTIVITY = 'gitnest.update'
    $env:GITNEST_UIA_TEST_TEXT = 'This build cannot self-update.'
    $updateOutput = Join-Path $work 'update-out.txt'
    $updateError = Join-Path $work 'update-err.txt'
    $listenerProcess = Start-Process -FilePath $Listener -ArgumentList '--ignored', '--nocapture' `
        -PassThru -NoNewWindow -RedirectStandardOutput $updateOutput `
        -RedirectStandardError $updateError
    $wait.Restart()
    do {
        if ($listenerProcess.HasExited) { throw 'The update listener exited before subscribing.' }
        if ((Test-Path -LiteralPath $updateOutput) -and
            ((Get-Content -LiteralPath $updateOutput -Raw) -match 'GITNEST_UIA_READY')) { break }
        Start-Sleep -Milliseconds 100
    } while ($wait.ElapsedMilliseconds -lt 10000)
    if ($wait.ElapsedMilliseconds -ge 10000) { throw 'The update listener did not become ready.' }
    $null = Invoke-Ui -Arguments @(
        'ui', 'send-keys', 'alt+h', '--via', 'send-input', '-a', "$($app.Id)"
    )
    $null = Invoke-Ui -Arguments @(
        'ui', 'invoke', 'Check for Updates...', '--type', 'MenuItem', '-a', "$($app.Id)"
    )
    if (-not $listenerProcess.WaitForExit(12000) -or $listenerProcess.ExitCode -ne 0) {
        throw "Manual update UIA notification was not delivered:`n$(Get-Content -LiteralPath $updateOutput -Raw)`n$(Get-Content -LiteralPath $updateError -Raw)"
    }
    $null = Invoke-Ui -Arguments @(
        'ui', 'invoke', 'OK', '--type', 'Button', '-a', "$($app.Id)"
    )
    $failed = $false
    Write-Output 'History, groups, preview blockers, branch load, and manual update raised UIA notifications.'
}
finally {
    & winapp ui yield | Out-Null
    if ($listenerProcess -and -not $listenerProcess.HasExited) {
        Stop-Process -Id $listenerProcess.Id
    }
    if ($app -and -not $app.HasExited) { Stop-Process -Id $app.Id }
    if ($failed) {
        foreach ($name in @('app-out.txt', 'app-err.txt')) {
            $path = Join-Path $work $name
            if (Test-Path -LiteralPath $path) {
                Write-Warning "$name`n$(Get-Content -LiteralPath $path -Raw)"
            }
        }
        Get-ChildItem -LiteralPath $work -Recurse -Filter '*.log' |
            ForEach-Object {
                Write-Warning "$($_.FullName)`n$(Get-Content -LiteralPath $_.FullName -Tail 30)"
            }
    }
    try { Play-DesktopCue End }
    catch { Write-Warning "Desktop audio cues unavailable: $_" }
    if ([IO.Path]::GetFileName($work).StartsWith('gitnest-branch-uia-')) {
        Remove-Item -LiteralPath $work -Recurse -Force
    }
}
