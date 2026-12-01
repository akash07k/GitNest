param(
    [string]$Executable = (Join-Path $PSScriptRoot '..\target\debug\gitnest.exe')
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'desktop_audio.ps1')
$Executable = (Resolve-Path -LiteralPath $Executable).Path
$null = Get-Command winapp -ErrorAction Stop
$work = Join-Path ([IO.Path]::GetTempPath()) ('gitnest-instance-' + [guid]::NewGuid().ToString('N'))
$env:WINAPP_UI_WORKFLOW_ID = 'gitnest-instance-' + [guid]::NewGuid().ToString('N')
$null = New-Item -ItemType Directory -Path $work
$old = $null
$new = $null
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
    foreach ($name in @('old', 'new')) {
        $folder = Join-Path $work $name
        $null = New-Item -ItemType Directory -Path $folder
        Copy-Item -LiteralPath $Executable -Destination (Join-Path $folder 'gitnest.exe')
        @'
[settings]
automatic = false
automatic_updates = false
startup = false
hotkey = "Ctrl+Alt+Shift+F24"
'@ | Set-Content -LiteralPath (Join-Path $folder 'config.toml') -Encoding utf8
    }
    $old = Start-Process -FilePath (Join-Path $work 'old\gitnest.exe') -PassThru -NoNewWindow
    $ready = Invoke-Ui -Arguments @('ui', 'wait-for', 'Search repositories',
        '-a', "$($old.Id)", '--timeout', '10000')
    if (-not $ready.found) { throw 'The old GitNest copy did not become ready.' }
    $null = Invoke-Ui -Arguments @(
        'ui', 'invoke', 'Add Repository...', '--type', 'Button', '-a', "$($old.Id)"
    )
    $modal = Invoke-Ui -Arguments @(
        'ui', 'wait-for', 'Local folder', '--type', 'Edit', '-a', "$($old.Id)", '--timeout', '10000'
    )
    if (-not $modal.found) { throw 'The old GitNest copy did not open its Add Repository modal.' }

    $new = Start-Process -FilePath (Join-Path $work 'new\gitnest.exe') -PassThru -NoNewWindow
    $prompt = Invoke-Ui -Arguments @('ui', 'wait-for', 'Exit & start this copy',
        '--type', 'Button', '-a', "$($new.Id)", '--timeout', '10000')
    if (-not $prompt.found) { throw 'The different-instance replacement prompt did not appear.' }
    $null = Invoke-Ui -Arguments @('ui', 'invoke', 'Exit & start this copy',
        '--type', 'Button', '-a', "$($new.Id)")
    if (-not $old.WaitForExit(15000)) {
        throw 'The old GitNest copy did not exit after replacement was accepted.'
    }
    $replacement = Invoke-Ui -Arguments @('ui', 'wait-for', 'Search repositories',
        '-a', "$($new.Id)", '--timeout', '15000')
    if (-not $replacement.found) { throw 'The replacement GitNest copy did not become ready.' }
    if ($old.ExitCode -ne 0) {
        throw "The old GitNest copy exited unsuccessfully: $($old.ExitCode)"
    }
    $failed = $false
    [pscustomobject]@{
        OldPid = $old.Id
        ReplacementPid = $new.Id
        OldExited = $old.HasExited
        ReplacementReady = $replacement.found
    }
}
finally {
    & winapp ui yield | Out-Null
    foreach ($process in @($new, $old)) {
        if ($process -and -not $process.HasExited) { Stop-Process -Id $process.Id }
    }
    if ($failed) {
        Get-ChildItem -LiteralPath $work -Recurse -Filter '*.log' |
            ForEach-Object { Get-Content -LiteralPath $_.FullName -Tail 20 }
    }
    try { Play-DesktopCue End }
    catch { Write-Warning "Desktop audio cues unavailable: $_" }
    if ([IO.Path]::GetFileName($work).StartsWith('gitnest-instance-')) {
        Remove-Item -LiteralPath $work -Recurse -Force
    }
}
