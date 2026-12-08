param(
    [string]$Executable = (Join-Path $PSScriptRoot '..\target\debug\gitnest.exe')
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'desktop_audio.ps1')
$Executable = (Resolve-Path -LiteralPath $Executable).Path
$null = Get-Command winapp -ErrorAction Stop
$work = Join-Path ([IO.Path]::GetTempPath()) ('gitnest-ui-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $work
Copy-Item -LiteralPath $Executable -Destination (Join-Path $work 'gitnest.exe')
@'
[settings]
automatic = false
automatic_updates = false
startup = false
hotkey = "Ctrl+Alt+Shift+F24"
'@ | Set-Content -LiteralPath (Join-Path $work 'config.toml') -Encoding utf8
$env:WINAPP_UI_WORKFLOW_ID = 'gitnest-ui-' + [guid]::NewGuid().ToString('N')
$process = $null
$failed = $true

function Invoke-Ui {
    param([string[]]$Arguments)
    $output = & winapp @Arguments --json 2>&1
    if ($LASTEXITCODE -ne 0) {
        throw "winapp failed: $($Arguments -join ' ')`n$($output -join "`n")"
    }
    ($output -join "`n") | ConvertFrom-Json
}

function Assert-Element {
    param([string]$Name, [string]$Type)
    $typeArguments = if ($Type) { @('--type', $Type) } else { @() }
    $ready = Invoke-Ui -Arguments (@('ui', 'wait-for', $Name) + $typeArguments + @(
        '-a', "$($process.Id)", '--timeout', '5000'))
    if (-not $ready.found) { throw "Accessible $Type '$Name' did not appear." }
    $result = Invoke-Ui -Arguments (@('ui', 'search', $Name) + $typeArguments + @(
        '-a', "$($process.Id)"))
    if ($result.matchCount -ne 1) {
        throw "Expected one accessible $Type named '$Name'; found $($result.matchCount)."
    }
}

try {
    try { Play-DesktopCue Start }
    catch { throw "Desktop audio cues unavailable: $_" }
    Start-Sleep -Seconds 3
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $process = Start-Process -FilePath (Join-Path $work 'gitnest.exe') -ArgumentList '--ui-test' -PassThru `
        -NoNewWindow -RedirectStandardOutput (Join-Path $work 'stdout.txt') `
        -RedirectStandardError (Join-Path $work 'stderr.txt')
    $ready = Invoke-Ui -Arguments @('ui', 'wait-for', 'Search repositories', '-a', "$($process.Id)", '--timeout', '10000')
    if (-not $ready.found) { throw 'The native main window did not become ready.' }
    $watch.Stop()
    Assert-Element 'Search repositories' 'Edit'
    Assert-Element 'Status filter' 'ComboBox'
    Assert-Element 'Repository group filter' 'ComboBox'
    Assert-Element 'Sync Current Group' 'Button'
    Assert-Element 'Retry Needs Attention' 'Button'
    foreach ($column in @('Repository', 'Group', 'Status', 'Branch', 'Schedule', 'Last Success', 'Path')) {
        Assert-Element $column 'HeaderItem'
    }
    $null = Invoke-Ui -Arguments @('ui', 'send-keys', 'alt+f4',
        '-a', "$($process.Id)")
    $second = Start-Process -FilePath (Join-Path $work 'gitnest.exe') -PassThru -NoNewWindow
    if (-not $second.WaitForExit(5000)) {
        Stop-Process -Id $second.Id
        throw 'The second GitNest launch did not exit.'
    }
    if ($second.ExitCode -ne 0) {
        throw "The second GitNest launch failed with exit code $($second.ExitCode)."
    }
    $restored = Invoke-Ui -Arguments @('ui', 'wait-for', 'Search repositories', '--type', 'Edit',
        '-a', "$($process.Id)", '--timeout', '5000')
    if (-not $restored.found) {
        throw 'Launching GitNest again did not restore the existing window.'
    }
    $null = Invoke-Ui -Arguments @('ui', 'focus', '-a', "$($process.Id)")
    $null = Invoke-Ui -Arguments @('ui', 'invoke', 'Add Repository...', '-a', "$($process.Id)")
    Assert-Element 'Local folder' 'Edit'
    Assert-Element 'Display name (optional)' 'Edit'
    Assert-Element 'Existing Folder' 'TabItem'
    Assert-Element 'Clone from GitHub' 'TabItem'
    Assert-Element 'Branch' 'ComboBox'
    Assert-Element 'Group' 'ComboBox'
    Assert-Element 'Automatic sync window' 'ComboBox'
    Assert-Element 'Automatic sync notifications' 'ComboBox'
    Assert-Element 'Load local branches' 'Button'
    $null = Invoke-Ui -Arguments @('ui', 'invoke', 'Cancel', '-a', "$($process.Id)")
    $closed = [Diagnostics.Stopwatch]::StartNew()
    do {
        $tree = Invoke-Ui -Arguments @('ui', 'inspect', '-a', "$($process.Id)")
        if (@($tree.windows).Count -eq 1 -and $tree.windows[0].title -eq 'GitNest') { break }
        Start-Sleep -Milliseconds 100
    } while ($closed.ElapsedMilliseconds -lt 5000)
    if (@($tree.windows).Count -ne 1 -or $tree.windows[0].title -ne 'GitNest') {
        throw 'Cancel did not close the idle Add dialog.'
    }
    $null = Invoke-Ui -Arguments @('ui', 'send-keys', 'ctrl+,', '--via', 'send-input',
        '-a', "$($process.Id)")
    Assert-Element 'Synchronization policy' 'ComboBox'
    $null = Invoke-Ui -Arguments @('ui', 'invoke', 'Cancel', '--type', 'Button',
        '-a', "$($process.Id)")
    $null = Invoke-Ui -Arguments @('ui', 'invoke', 'Help', '--type', 'MenuItem',
        '-a', "$($process.Id)")
    $null = Invoke-Ui -Arguments @('ui', 'invoke', 'Synchronization History...',
        '--type', 'MenuItem', '-a', "$($process.Id)")
    Assert-Element 'History repository filter' 'ComboBox'
    Assert-Element 'History group filter' 'ComboBox'
    Assert-Element 'History status filter' 'ComboBox'
    Assert-Element 'History origin filter' 'ComboBox'
    Assert-Element 'Synchronization history records' 'List'
    Assert-Element 'Selected history record details' ''
    Assert-Element 'Copy diagnostics' 'Button'
    $windows = Invoke-Ui -Arguments @('ui', 'list-windows', '-a', "$($process.Id)")
    $historyDialog = $windows | Where-Object { $_.title -eq 'Synchronization History' } |
        Select-Object -First 1
    if (-not $historyDialog) { throw 'The Synchronization History dialog was not discoverable.' }
    $null = Invoke-Ui -Arguments @('ui', 'invoke', 'Close', '--type', 'Button',
        '-w', "$($historyDialog.hwnd)")
    $historyClosed = Invoke-Ui -Arguments @('ui', 'wait-for', 'Search repositories',
        '--type', 'Edit', '-a', "$($process.Id)", '--timeout', '5000')
    if (-not $historyClosed.found) {
        throw 'Close did not return from Synchronization History to the main window.'
    }
    $process.Refresh()
    $cpu = $process.TotalProcessorTime.TotalSeconds
    $sample = [Diagnostics.Stopwatch]::StartNew()
    Start-Sleep -Seconds 10
    $process.Refresh()
    $sample.Stop()
    $failed = $false
    [pscustomobject]@{
        ExecutableMiB = [math]::Round((Get-Item -LiteralPath $Executable).Length / 1MB, 2)
        ObservedLaunchToUiReadyMs = $watch.ElapsedMilliseconds
        PrivateMemoryMiB = [math]::Round($process.PrivateMemorySize64 / 1MB, 2)
        WorkingSetMiB = [math]::Round($process.WorkingSet64 / 1MB, 2)
        IdleCpuPercentOfOneCore = [math]::Round(
            100 * ($process.TotalProcessorTime.TotalSeconds - $cpu) / $sample.Elapsed.TotalSeconds, 2)
    }
}
finally {
    & winapp ui yield | Out-Null
    if ($process -and -not $process.HasExited) { Stop-Process -Id $process.Id }
    if ($failed) {
        $stderr = Join-Path $work 'stderr.txt'
        if (Test-Path -LiteralPath $stderr) { Get-Content -LiteralPath $stderr -Tail 30 }
        $logs = Join-Path $work 'logs'
        if (Test-Path -LiteralPath $logs) {
            Get-ChildItem -LiteralPath $logs -Filter '*.log' |
                ForEach-Object { Get-Content -LiteralPath $_.FullName -Tail 30 }
        }
    }
    try { Play-DesktopCue End }
    catch { Write-Warning "Desktop audio cues unavailable: $_" }
    if ([IO.Path]::GetFileName($work).StartsWith('gitnest-ui-')) {
        Remove-Item -LiteralPath $work -Recurse -Force
    }
}
