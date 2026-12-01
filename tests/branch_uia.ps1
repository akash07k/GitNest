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
'@ | Set-Content -LiteralPath (Join-Path $appFolder 'config.toml') -Encoding utf8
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

    $env:GITNEST_UIA_TEST_ACTIVITY = 'gitnest.sync'
    $env:GITNEST_UIA_TEST_TEXT = 'Queued repository for synchronization.'
    $queueOutput = Join-Path $work 'queue-out.txt'
    $queueError = Join-Path $work 'queue-err.txt'
    $listenerProcess = Start-Process -FilePath $Listener -ArgumentList '--ignored', '--nocapture' `
        -PassThru -NoNewWindow -RedirectStandardOutput $queueOutput `
        -RedirectStandardError $queueError
    $wait.Restart()
    do {
        if ($listenerProcess.HasExited) { throw 'The queue listener exited before subscribing.' }
        if ((Test-Path -LiteralPath $queueOutput) -and
            ((Get-Content -LiteralPath $queueOutput -Raw) -match 'GITNEST_UIA_READY')) { break }
        Start-Sleep -Milliseconds 100
    } while ($wait.ElapsedMilliseconds -lt 10000)
    if ($wait.ElapsedMilliseconds -ge 10000) { throw 'The queue listener did not become ready.' }
    $null = Invoke-Ui -Arguments @(
        'ui', 'send-keys', 'ctrl+r', '--via', 'send-input', '-a', "$($app.Id)"
    )
    if (-not $listenerProcess.WaitForExit(12000) -or $listenerProcess.ExitCode -ne 0) {
        throw "Queued sync UIA notification was not delivered:`n$(Get-Content -LiteralPath $queueOutput -Raw)`n$(Get-Content -LiteralPath $queueError -Raw)"
    }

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
        'ui', 'invoke', 'Help', '--type', 'MenuItem', '-a', "$($app.Id)"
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
    Write-Output 'Branch load, queued sync, and manual update outcomes raised UIA notifications.'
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
