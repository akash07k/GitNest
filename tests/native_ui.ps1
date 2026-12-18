param(
    [string]$Executable = (Join-Path $PSScriptRoot '..\target\debug\gitnest.exe'),
    [string]$Listener = ''
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'desktop_audio.ps1')
$Executable = (Resolve-Path -LiteralPath $Executable).Path
if ($Listener) { $Listener = (Resolve-Path -LiteralPath $Listener).Path }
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
$listenerProcess = $null
$failed = $true

function Invoke-Ui {
    param([string[]]$Arguments)
    $output = & winapp @Arguments --json 2>&1
    if ($LASTEXITCODE -ne 0) {
        $detail = if ($process) {
            & winapp ui inspect -a "$($process.Id)" --depth 5 --json 2>&1
        } else { @() }
        throw "winapp failed: $($Arguments -join ' ')`n$($output -join "`n")`n$($detail -join "`n")"
    }
    ($output -join "`n") | ConvertFrom-Json
}

function Assert-Element {
    param([string]$Name, [string]$Type)
    $typeArguments = if ($Type) { @('--type', $Type) } else { @() }
    $ready = Invoke-Ui -Arguments (@('ui', 'wait-for', $Name) + $typeArguments + @(
        '-a', "$($process.Id)", '--timeout', '5000'))
    if (-not $ready.found) {
        $tree = Invoke-Ui -Arguments @('ui', 'inspect', '--interactive', '-a', "$($process.Id)")
        throw "Accessible $Type '$Name' did not appear. UI: $($tree | ConvertTo-Json -Depth 20 -Compress)"
    }
    $result = Invoke-Ui -Arguments (@('ui', 'search', $Name) + $typeArguments + @(
        '-a', "$($process.Id)"))
    if ($result.matchCount -ne 1) {
        throw "Expected one accessible $Type named '$Name'; found $($result.matchCount)."
    }
}

function Start-NotificationListener {
    param([string]$Activity, [string]$Text)
    if (-not $Listener) { return }
    $process.Refresh()
    $env:GITNEST_UIA_TEST_HWND = "$($process.MainWindowHandle.ToInt64())"
    $env:GITNEST_UIA_TEST_ACTIVITY = $Activity
    $env:GITNEST_UIA_TEST_TEXT = $Text
    $env:GITNEST_UIA_TEST_TIMEOUT_SECONDS = '20'
    $script:listenerOutput = Join-Path $work 'notification-out.txt'
    $script:listenerError = Join-Path $work 'notification-err.txt'
    $script:listenerProcess = Start-Process -FilePath $Listener -ArgumentList '--ignored', '--nocapture' `
        -PassThru -NoNewWindow -RedirectStandardOutput $listenerOutput `
        -RedirectStandardError $listenerError
    $wait = [Diagnostics.Stopwatch]::StartNew()
    do {
        if ($listenerProcess.HasExited) { throw 'The UIA listener exited before subscribing.' }
        if ((Test-Path -LiteralPath $listenerOutput) -and
            ((Get-Content -LiteralPath $listenerOutput -Raw) -match 'GITNEST_UIA_READY')) { return }
        Start-Sleep -Milliseconds 100
    } while ($wait.ElapsedMilliseconds -lt 10000)
    throw 'The UIA listener did not become ready.'
}

function Assert-Notification {
    if (-not $Listener) { return }
    if (-not $listenerProcess.WaitForExit(25000) -or $listenerProcess.ExitCode -ne 0) {
        throw "Expected UIA notification was not delivered:`n$(Get-Content -LiteralPath $listenerOutput -Raw)`n$(Get-Content -LiteralPath $listenerError -Raw)"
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
    $null = Invoke-Ui -Arguments @('ui', 'invoke', 'Clone from GitHub', '--type', 'TabItem',
        '--action', 'select', '-a', "$($process.Id)")
    Assert-Element 'GitHub URL' 'Edit'
    Assert-Element 'Parent folder' 'Edit'
    Assert-Element 'Repository folder name' 'Edit'
    Assert-Element 'Clone destination' 'Edit'
    $null = Invoke-Ui -Arguments @('ui', 'send-keys', $work, '--verbatim',
        '--target', 'Parent folder', '--via', 'send-input', '-a', "$($process.Id)")
    $null = Invoke-Ui -Arguments @('ui', 'send-keys', 'https://github.com/example/project.git',
        '--verbatim', '--target', 'GitHub URL', '--via', 'send-input', '-a', "$($process.Id)")
    $destination = Invoke-Ui -Arguments @('ui', 'get-value', 'Clone destination',
        '--type', 'Edit', '-a', "$($process.Id)")
    if ($destination.text -ne (Join-Path $work 'project')) {
        throw "Clone destination did not use the parent and suggested folder: $($destination.text)"
    }
    $null = Invoke-Ui -Arguments @('ui', 'send-keys', 'ctrl+a', '--target',
        'Repository folder name', '--via', 'send-input', '-a', "$($process.Id)")
    $null = Invoke-Ui -Arguments @('ui', 'send-keys', 'custom', '--verbatim', '--target',
        'Repository folder name', '--via', 'send-input', '-a', "$($process.Id)")
    $destination = Invoke-Ui -Arguments @('ui', 'get-value', 'Clone destination',
        '--type', 'Edit', '-a', "$($process.Id)")
    if ($destination.text -ne (Join-Path $work 'custom')) {
        throw 'Editing the repository folder did not update the clone destination.'
    }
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
    $repository = Join-Path $work 'fixture-repository'
    $null = New-Item -ItemType Directory -Path $repository
    & git -C $repository init -b main 2>&1 | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Could not initialize the import fixture.' }
    & git -C $repository remote add origin 'https://github.com/example/project.git' 2>&1 | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Could not configure the import fixture.' }
    $import = Join-Path $work 'import.toml'
    @"
version = 1
[[repositories]]
name = 'Import fixture'
path = '$repository'
automatic = true
push = false
inherit_sync_window = true
[[repositories]]
name = 'Missing fixture'
path = '$(Join-Path $work 'missing')'
automatic = false
push = true
inherit_sync_window = true
"@ | Set-Content -LiteralPath $import -Encoding utf8
    $null = Invoke-Ui -Arguments @('ui', 'invoke', 'File', '--type', 'MenuItem',
        '-a', "$($process.Id)")
    $null = Invoke-Ui -Arguments @('ui', 'invoke', 'Import Repository List...',
        '--type', 'MenuItem', '-a', "$($process.Id)")
    $null = Invoke-Ui -Arguments @('ui', 'wait-for', 'File name:', '--type', 'Edit',
        '-a', "$($process.Id)", '--timeout', '5000')
    $windows = Invoke-Ui -Arguments @('ui', 'list-windows', '-a', "$($process.Id)")
    $picker = $windows | Where-Object { $_.title -eq 'Import repository list' } |
        Select-Object -First 1
    if (-not $picker) { throw 'The repository list picker was not discoverable.' }
    $null = Invoke-Ui -Arguments @('ui', 'set-value', '1148', $import,
        '--type', 'Edit', '-w', "$($picker.hwnd)")
    $null = Invoke-Ui -Arguments @('ui', 'invoke', '1', '--type', 'Button',
        '-w', "$($picker.hwnd)")
    Assert-Element 'Repositories to add' 'List'
    Assert-Element 'Select all available' 'Button'
    Assert-Element 'Clear selection' 'Button'
    Assert-Element 'Repository discovery and import status' 'Document'
    $closeButton = Invoke-Ui -Arguments @('ui', 'search', 'Cancel', '--type', 'Button',
        '-a', "$($process.Id)")
    $closeSelector = $closeButton.matches[0].selector
    $status = Invoke-Ui -Arguments @('ui', 'get-value', 'Repository discovery and import status',
        '--type', 'Document', '-a', "$($process.Id)")
    if (-not $status.text.Contains('automatic-sync settings will be restored')) {
        throw 'Import did not warn that automatic synchronization settings are restored.'
    }
    $null = Invoke-Ui -Arguments @('ui', 'invoke', 'Select all available',
        '--type', 'Button', '-a', "$($process.Id)")
    $selected = Invoke-Ui -Arguments @('ui', 'get-property', 'Import fixture', '--type', 'ListItem',
        '--property', 'IsSelected', '-a', "$($process.Id)")
    if ($selected.properties.IsSelected -ne 'True') { throw 'Select all did not select the available entry.' }
    $missing = Invoke-Ui -Arguments @('ui', 'get-property', 'Missing fixture', '--type', 'ListItem',
        '--property', 'IsSelected', '-a', "$($process.Id)")
    if ($missing.properties.IsSelected -ne 'False') { throw 'Select all selected an unavailable entry.' }
    $null = Invoke-Ui -Arguments @('ui', 'invoke', 'Clear selection',
        '--type', 'Button', '-a', "$($process.Id)")
    $selected = Invoke-Ui -Arguments @('ui', 'get-property', 'Import fixture', '--type', 'ListItem',
        '--property', 'IsSelected', '-a', "$($process.Id)")
    if ($selected.properties.IsSelected -ne 'False') { throw 'Clear selection did not clear the entry.' }
    Start-NotificationListener 'gitnest.bulk' 'Select at least one available repository.'
    $null = Invoke-Ui -Arguments @('ui', 'invoke', 'Add selected',
        '--type', 'Button', '-a', "$($process.Id)")
    Assert-Notification
    $status = Invoke-Ui -Arguments @('ui', 'get-value', 'Repository discovery and import status',
        '--type', 'Document', '-a', "$($process.Id)")
    if (-not $status.text.Contains('Select at least one available repository.')) {
        throw 'Empty selection did not show a validation message.'
    }
    $null = Invoke-Ui -Arguments @('ui', 'invoke', 'Select all available',
        '--type', 'Button', '-a', "$($process.Id)")
    $config = Join-Path $work 'config.toml'
    $attributes = [IO.File]::GetAttributes($config)
    try {
        [IO.File]::SetAttributes($config, $attributes -bor [IO.FileAttributes]::ReadOnly)
        Start-NotificationListener 'gitnest.bulk' 'Validating selected repositories...'
        $null = Invoke-Ui -Arguments @('ui', 'invoke', 'Add selected',
            '--type', 'Button', '-a', "$($process.Id)")
        Assert-Notification
        $wait = [Diagnostics.Stopwatch]::StartNew()
        do {
            Start-Sleep -Milliseconds 200
            $status = Invoke-Ui -Arguments @('ui', 'get-value', 'Repository discovery and import status',
                '--type', 'Document', '-a', "$($process.Id)")
        } while (-not $status.text.Contains('atomically replacing') -and $wait.ElapsedMilliseconds -lt 10000)
        if (-not $status.text.Contains('atomically replacing')) {
            throw "Import did not report the save failure: $($status.text)"
        }
    }
    finally {
        [IO.File]::SetAttributes($config, $attributes)
    }
    $accept = Invoke-Ui -Arguments @('ui', 'get-property', 'Add selected', '--type', 'Button',
        '--property', 'IsEnabled', '-a', "$($process.Id)")
    if ($accept.properties.IsEnabled -ne 'True') { throw 'Save failure did not enable retry.' }
    $selected = Invoke-Ui -Arguments @('ui', 'get-property', 'Import fixture', '--type', 'ListItem',
        '--property', 'IsSelected', '-a', "$($process.Id)")
    if ($selected.properties.IsSelected -ne 'True') { throw 'Save failure lost the selection.' }
    Start-NotificationListener 'gitnest.bulk' 'Added 1 repositories; 0 skipped or failed.'
    $null = Invoke-Ui -Arguments @('ui', 'invoke', 'Add selected',
        '--type', 'Button', '-a', "$($process.Id)")
    Assert-Notification
    $wait = [Diagnostics.Stopwatch]::StartNew()
    do {
        Start-Sleep -Milliseconds 200
        $status = Invoke-Ui -Arguments @('ui', 'get-value', 'Repository discovery and import status',
            '--type', 'Document', '-a', "$($process.Id)")
    } while (-not $status.text.Contains('Added 1 repositories') -and $wait.ElapsedMilliseconds -lt 10000)
    if (-not $status.text.Contains('Added 1 repositories')) {
        throw "Import did not finish successfully: $($status.text)"
    }
    $saved = Get-Content -LiteralPath (Join-Path $work 'config.toml') -Raw
    if (-not $saved.Contains('Import fixture') -or -not $saved.Contains('automatic = true') -or
        $saved.Contains('Missing fixture')) {
        throw 'Import did not persist the selected repository and its automatic setting.'
    }
    $null = Invoke-Ui -Arguments @('ui', 'invoke', $closeSelector, '--type', 'Button',
        '-a', "$($process.Id)")
    $scanRoot = Join-Path $work 'scan-root'
    $scanRepository = Join-Path $scanRoot 'nested\discovered-repository'
    $null = New-Item -ItemType Directory -Path $scanRepository -Force
    & git -C $scanRepository init -b main 2>&1 | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Could not initialize the discovery fixture.' }
    & git -C $scanRepository remote add origin 'https://github.com/example/discovered.git' 2>&1 | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Could not configure the discovery fixture.' }
    $null = Invoke-Ui -Arguments @('ui', 'invoke', 'File', '--type', 'MenuItem',
        '-a', "$($process.Id)")
    $null = Invoke-Ui -Arguments @('ui', 'invoke', 'Find Repositories...',
        '--type', 'MenuItem', '-a', "$($process.Id)")
    $null = Invoke-Ui -Arguments @('ui', 'wait-for', '1152', '--type', 'Edit',
        '-a', "$($process.Id)", '--timeout', '5000')
    $windows = Invoke-Ui -Arguments @('ui', 'list-windows', '-a', "$($process.Id)")
    $picker = $windows | Where-Object { $_.title -eq 'Choose a folder to search' } |
        Select-Object -First 1
    if (-not $picker) { throw 'The repository discovery folder picker was not discoverable.' }
    $null = Invoke-Ui -Arguments @('ui', 'set-value', '1152', $scanRoot,
        '--type', 'Edit', '-w', "$($picker.hwnd)")
    Start-NotificationListener 'gitnest.discovery' 'Search complete. Select repositories to add.'
    $null = Invoke-Ui -Arguments @('ui', 'invoke', '1', '--type', 'Button', '-w', "$($picker.hwnd)")
    Assert-Notification
    if ($Listener -and -not ((Get-Content -LiteralPath $listenerOutput -Raw) -match
        'UIA gitnest\.discovery: Searching for repositories')) {
        throw 'Discovery did not announce its start.'
    }
    $null = Invoke-Ui -Arguments @('ui', 'wait-for', 'discovered-repository', '--type', 'ListItem',
        '-a', "$($process.Id)", '--timeout', '10000')
    $closeButton = Invoke-Ui -Arguments @('ui', 'search', 'Cancel', '--type', 'Button',
        '-a', "$($process.Id)")
    $closeSelector = $closeButton.matches[0].selector
    $automatic = Invoke-Ui -Arguments @('ui', 'get-property', 'Automatically synchronize added repositories',
        '--type', 'CheckBox', '--property', 'ToggleState', '-a', "$($process.Id)")
    if ($automatic.properties.ToggleState -ne 'Off') {
        throw 'Discovery enabled automatic synchronization by default.'
    }
    $null = Invoke-Ui -Arguments @('ui', 'invoke', 'Select all available',
        '--type', 'Button', '-a', "$($process.Id)")
    $null = Invoke-Ui -Arguments @('ui', 'invoke', 'Add selected',
        '--type', 'Button', '-a', "$($process.Id)")
    $wait.Restart()
    do {
        Start-Sleep -Milliseconds 200
        $status = Invoke-Ui -Arguments @('ui', 'get-value', 'Repository discovery and import status',
            '--type', 'Document', '-a', "$($process.Id)")
    } while (-not $status.text.Contains('Added 1 repositories') -and $wait.ElapsedMilliseconds -lt 10000)
    if (-not $status.text.Contains('Added 1 repositories')) {
        throw "Discovery did not finish adding the repository: $($status.text)"
    }
    $saved = Get-Content -LiteralPath (Join-Path $work 'config.toml') -Raw
    $blocks = [regex]::Matches($saved, '(?ms)^\[\[repositories\]\].*?(?=^\[\[|\z)')
    $discovered = @($blocks | Where-Object { $_.Value.Contains('discovered-repository') })
    if ($discovered.Count -ne 1 -or -not $discovered[0].Value.Contains('automatic = false')) {
        throw 'The discovered repository was not persisted with automatic synchronization disabled.'
    }
    $null = Invoke-Ui -Arguments @('ui', 'invoke', $closeSelector, '--type', 'Button',
        '-a', "$($process.Id)")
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
    if ($listenerProcess -and -not $listenerProcess.HasExited) { Stop-Process -Id $listenerProcess.Id }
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
