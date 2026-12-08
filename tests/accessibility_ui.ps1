param(
    [Parameter(Mandatory = $true)][string]$Listener,
    [string]$Executable = (Join-Path $PSScriptRoot '..\target\debug\gitnest.exe'),
    [switch]$WithRepository,
    [switch]$WaitForManualActivation,
    [switch]$VerifyClipboard,
    [switch]$DisposableClipboard,
    [switch]$VerifyForegroundSuppression
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'desktop_audio.ps1')
$Executable = (Resolve-Path -LiteralPath $Executable).Path
$Listener = (Resolve-Path -LiteralPath $Listener).Path
$null = Get-Command winapp -ErrorAction Stop
$work = Join-Path ([IO.Path]::GetTempPath()) ('gitnest-accessibility-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $work
$env:WINAPP_UI_WORKFLOW_ID = 'gitnest-accessibility-' + [guid]::NewGuid().ToString('N')
$app = $null
$listenerProcess = $null
$clipboardSnapshot = $null
$clipboardTouched = $false
$lastClipboardText = $null
$originalClipboardText = $null
$clipboardRestoreError = $null
if ($VerifyClipboard -and -not $WithRepository) {
    throw 'Clipboard verification requires a repository fixture.'
}
if ($VerifyForegroundSuppression -and (-not $WithRepository -or $VerifyClipboard)) {
    throw 'Foreground suppression requires one repository and no clipboard test.'
}

function Invoke-Ui {
    param([string[]]$Arguments)
    $output = & winapp @Arguments --json 2>&1
    if ($LASTEXITCODE -ne 0) {
        throw "winapp failed: $($Arguments -join ' ')`n$($output -join "`n")"
    }
    ($output -join "`n") | ConvertFrom-Json
}

function Restore-TestClipboard {
    if (-not $script:clipboardTouched) { return }
    if ([Windows.Forms.Clipboard]::GetText() -ne $script:lastClipboardText) {
        Write-Warning 'Clipboard changed since the last test copy; its newer contents were not replaced.'
        $script:clipboardTouched = $false
        return
    }
    if ($script:clipboardSnapshot) {
        [Windows.Forms.Clipboard]::SetDataObject($script:clipboardSnapshot, $true, 10, 100)
    } else {
        [Windows.Forms.Clipboard]::Clear()
    }
    if ([Windows.Forms.Clipboard]::GetText() -ne $script:originalClipboardText) {
        throw 'Restored clipboard text does not match the original.'
    }
    $script:clipboardTouched = $false
}

try {
    try { Play-DesktopCue Start }
    catch { throw "Desktop audio cues unavailable: $_" }
    Start-Sleep -Seconds 3
    if ($VerifyClipboard) {
        Add-Type -AssemblyName System.Windows.Forms -ErrorAction Stop
        $originalClipboardText = [Windows.Forms.Clipboard]::GetText()
        $original = [Windows.Forms.Clipboard]::GetDataObject()
        if ($original) {
            $formats = @($original.GetFormats($false))
            $unsafeFormats = @($formats | Where-Object { $_ -notin @('UnicodeText', 'Text', 'OEMText', 'Locale') })
            if ($unsafeFormats.Count -gt 0) {
                if (-not $DisposableClipboard -or -not [Windows.Forms.Clipboard]::ContainsText()) {
                    throw 'Clipboard has non-text formats; refusing to replace user clipboard contents.'
                }
                $clipboardSnapshot = [Windows.Forms.DataObject]::new()
                $clipboardSnapshot.SetData('UnicodeText', $false, [Windows.Forms.Clipboard]::GetText())
                $formats = @()
            }
            if ($formats.Count -gt 0) {
                $clipboardSnapshot = [Windows.Forms.DataObject]::new()
                foreach ($format in $formats) {
                    $value = $original.GetData($format, $false)
                    if ($null -eq $value) { throw 'Could not safely snapshot the clipboard.' }
                    $clipboardSnapshot.SetData($format, $false, $value)
                }
            }
        }
    }
    Copy-Item -LiteralPath $Executable -Destination (Join-Path $work 'gitnest.exe')
    if ($WithRepository) {
        if ($VerifyForegroundSuppression) {
            @'
[settings]
automatic = true
interval_minutes = 1
startup = false
hotkey = "Ctrl+Alt+Shift+F24"

[[repositories]]
id = 1
name = "Fixture"
path = "missing"
automatic = true
'@ | Set-Content -LiteralPath (Join-Path $work 'config.toml') -Encoding utf8
        } else {
            @'
[settings]
automatic = false
startup = false
hotkey = "Ctrl+Alt+Shift+F24"

[[repositories]]
id = 1
name = "Fixture"
path = "missing"
automatic = false
'@ | Set-Content -LiteralPath (Join-Path $work 'config.toml') -Encoding utf8
        }
        if ($VerifyClipboard) {
            @'

[[repositories]]
id = 2
name = "Fixture Two"
path = "missing-two"
automatic = false
'@ | Add-Content -LiteralPath (Join-Path $work 'config.toml') -Encoding utf8
        }
    } else {
        @'
[settings]
automatic = false
startup = false
hotkey = "Ctrl+Alt+Shift+F24"
'@ | Set-Content -LiteralPath (Join-Path $work 'config.toml') -Encoding utf8
    }
    $app = Start-Process -FilePath (Join-Path $work 'gitnest.exe') -ArgumentList '--ui-test' -PassThru `
        -NoNewWindow -RedirectStandardOutput (Join-Path $work 'app-out.txt') `
        -RedirectStandardError (Join-Path $work 'app-err.txt')
    $ready = Invoke-Ui -Arguments @('ui', 'wait-for', 'Repositories', '--type', 'List',
        '-a', "$($app.Id)", '--timeout', '10000')
    if (-not $ready.found) { throw 'The repository list did not appear.' }
    if ($WaitForManualActivation) {
        $wait = [Diagnostics.Stopwatch]::StartNew()
        do {
            $focused = Invoke-Ui -Arguments @('ui', 'get-focused', '-a', "$($app.Id)")
            if ($focused.hasFocus) { break }
            Start-Sleep -Milliseconds 500
        } while ($wait.ElapsedMilliseconds -lt 90000)
    } else {
        $null = Invoke-Ui -Arguments @('ui', 'focus', '-a', "$($app.Id)")
        $focused = Invoke-Ui -Arguments @('ui', 'get-focused', '-a', "$($app.Id)")
    }
    if (-not $focused.hasFocus) {
        throw 'GitNest did not become active.'
    }
    if ($focused.element.type -ne 'List' -and
        (-not $WithRepository -or $focused.element.type -ne 'ListItem' -or
         $focused.element.name -ne 'Fixture')) {
        if ($VerifyClipboard -and $WaitForManualActivation) {
            # A manual activation click may itself choose a control other than the list.
            $null = Invoke-Ui -Arguments @('ui', 'focus', 'Repositories', '-a', "$($app.Id)")
        } else {
            throw "The list did not receive initial focus: $($focused | ConvertTo-Json -Depth 8 -Compress)"
        }
    }
    if ($WithRepository) {
        $details = Invoke-Ui -Arguments @('ui', 'get-value', 'Repository details', '-a', "$($app.Id)")
        $expectedPath = Join-Path $work 'missing'
        if (-not $details.text.Contains("Path: $expectedPath") -or $details.text.Contains('\\?\')) {
            throw 'The repository details did not show a readable Windows path.'
        }
    }
    $app.Refresh()
    if ($app.MainWindowHandle -eq [IntPtr]::Zero) { throw 'The test window has no native handle.' }
    $env:GITNEST_UIA_TEST_HWND = "$($app.MainWindowHandle.ToInt64())"
    if ($VerifyForegroundSuppression) {
        $env:GITNEST_UIA_TEST_ACTIVITY = 'gitnest.sync'
        $env:GITNEST_UIA_TEST_TEXT = 'Fixture: Missing folder.'
        $env:GITNEST_UIA_TEST_EXPECT_NONE = '1'
        $env:GITNEST_UIA_TEST_TIMEOUT_SECONDS = '75'
        $listenerOutput = Join-Path $work 'listener-out.txt'
        $listenerError = Join-Path $work 'listener-err.txt'
        $listenerProcess = Start-Process -FilePath $Listener -ArgumentList '--ignored', '--nocapture' -PassThru `
            -NoNewWindow -RedirectStandardOutput $listenerOutput -RedirectStandardError $listenerError
        $wait = [Diagnostics.Stopwatch]::StartNew()
        do {
            if ($listenerProcess.HasExited) { throw 'The UIA listener exited before subscribing.' }
            if ((Test-Path -LiteralPath $listenerOutput) -and
                ((Get-Content -LiteralPath $listenerOutput -Raw) -match 'GITNEST_UIA_READY')) { break }
            Start-Sleep -Milliseconds 100
        } while ($wait.ElapsedMilliseconds -lt 10000)
        if ($wait.ElapsedMilliseconds -ge 10000) { throw 'The UIA listener did not become ready.' }
        $null = Invoke-Ui -Arguments @('ui', 'invoke', 'File', '--type', 'MenuItem', '-a', "$($app.Id)")
        $null = Invoke-Ui -Arguments @('ui', 'invoke', 'Hide to Tray', '--type', 'MenuItem', '-a', "$($app.Id)")
        if (-not $listenerProcess.WaitForExit(85000) -or $listenerProcess.ExitCode -ne 0) {
            throw "A hidden-window synchronization announcement was received or the listener failed:`n$(Get-Content -LiteralPath $listenerOutput -Raw)`n$(Get-Content -LiteralPath $listenerError -Raw)"
        }
        $logs = @(Get-ChildItem -LiteralPath (Join-Path $work 'logs') -Filter '*.log' -File)
        if (-not ($logs | Select-String -Pattern 'sync repository=1 automatic=true status=Missing folder')) {
            throw 'The automatic failure was not observed in the test log.'
        }
        Write-Output 'Automatic synchronization failed while hidden without a UIA announcement.'
        return
    }
    $env:GITNEST_UIA_TEST_ACTIVITY = 'gitnest.search'
    $env:GITNEST_UIA_TEST_TEXT = if ($VerifyClipboard) {
        '0 of 2 repositories shown.'
    } elseif ($WithRepository) {
        '0 of 1 repositories shown.'
    } else {
        '0 of 0 repositories shown.'
    }
    $listenerOutput = Join-Path $work 'listener-out.txt'
    $listenerError = Join-Path $work 'listener-err.txt'
    $listenerProcess = Start-Process -FilePath $Listener -ArgumentList '--ignored', '--nocapture' -PassThru `
        -NoNewWindow -RedirectStandardOutput $listenerOutput -RedirectStandardError $listenerError
    $wait = [Diagnostics.Stopwatch]::StartNew()
    do {
        if ($listenerProcess.HasExited) { throw 'The UIA listener exited before subscribing.' }
        if ((Test-Path -LiteralPath $listenerOutput) -and
            ((Get-Content -LiteralPath $listenerOutput -Raw) -match 'GITNEST_UIA_READY')) { break }
        Start-Sleep -Milliseconds 100
    } while ($wait.ElapsedMilliseconds -lt 10000)
    if ($wait.ElapsedMilliseconds -ge 10000) { throw 'The UIA listener did not become ready.' }
    $null = Invoke-Ui -Arguments @('ui', 'focus', 'Search repositories', '-a', "$($app.Id)")
    $typed = Invoke-Ui -Arguments @('ui', 'send-keys', 'no-matching-repository', '--verbatim',
        '--target', 'Search repositories', '--via', 'post-message', '-a', "$($app.Id)")
    $searchValue = Invoke-Ui -Arguments @('ui', 'get-value', 'Search repositories', '-a', "$($app.Id)")
    if ($searchValue.text -ne 'no-matching-repository') {
        $focused = Invoke-Ui -Arguments @('ui', 'get-focused', '-a', "$($app.Id)")
        throw "Typing search failed. Value: $($searchValue | ConvertTo-Json -Compress). Focus: $($focused | ConvertTo-Json -Depth 8 -Compress). Input: $($typed | ConvertTo-Json -Depth 8 -Compress)"
    }
    if (-not $listenerProcess.WaitForExit(12000)) {
        $searchValue = Invoke-Ui -Arguments @('ui', 'get-value', 'Search repositories', '-a', "$($app.Id)")
        throw "Expected search notification was not delivered. Search: $($searchValue | ConvertTo-Json -Compress). Listener: $(Get-Content -LiteralPath $listenerOutput -Raw)"
    }
    if ($listenerProcess.ExitCode -ne 0) {
        throw "UIA listener failed:`n$(Get-Content -LiteralPath $listenerOutput -Raw)`n$(Get-Content -LiteralPath $listenerError -Raw)"
    }
    if ($WithRepository) {
        $null = Invoke-Ui -Arguments @('ui', 'send-keys', 'ctrl+a delete', '--via', 'send-input', '-a', "$($app.Id)")
        $cleared = Invoke-Ui -Arguments @('ui', 'get-value', 'Search repositories', '-a', "$($app.Id)")
        if ($cleared.text -ne '') { throw 'Ctrl+A and Delete did not clear the search field.' }
        $rowName = if ($VerifyClipboard) { 'Fixture Two' } else { 'Fixture' }
        $row = Invoke-Ui -Arguments @('ui', 'wait-for', $rowName, '--type', 'ListItem', '-a', "$($app.Id)", '--timeout', '5000')
        if (-not $row.found) { throw 'Clearing search did not restore the repository row.' }
        Start-Sleep -Milliseconds 750
        $null = Invoke-Ui -Arguments @('ui', 'focus', 'Repositories', '-a', "$($app.Id)")
        if ($VerifyClipboard) {
            $clipboardTouched = $true
            $lastClipboardText = [Windows.Forms.Clipboard]::GetText()
            $null = Invoke-Ui -Arguments @('ui', 'send-keys', 'ctrl+c', '--via', 'send-input', '-a', "$($app.Id)")
            Start-Sleep -Milliseconds 250
            $lastClipboardText = [Windows.Forms.Clipboard]::GetText()
            $expectedPath = Join-Path $work 'missing'
            if (-not $lastClipboardText.Contains("Repository: Fixture`r`n") -or
                -not $lastClipboardText.Contains("Path: $expectedPath") -or
                $lastClipboardText.Contains('\\?\')) {
                throw 'Ctrl+C did not copy the selected row with a readable path.'
            }
            $null = Invoke-Ui -Arguments @('ui', 'send-keys', 'ctrl+a ctrl+c', '--via', 'send-input', '-a', "$($app.Id)")
            Start-Sleep -Milliseconds 250
            $lastClipboardText = [Windows.Forms.Clipboard]::GetText()
            if (-not $lastClipboardText.Contains("Repository: Fixture`r`n") -or
                -not $lastClipboardText.Contains("Repository: Fixture Two`r`n")) {
                throw 'Ctrl+C did not copy both selected repository rows.'
            }
            $null = Invoke-Ui -Arguments @('ui', 'focus', 'Search repositories', '-a', "$($app.Id)")
            $null = Invoke-Ui -Arguments @('ui', 'send-keys', 'plain clipboard text', '--verbatim',
                '--target', 'Search repositories', '--via', 'post-message', '-a', "$($app.Id)")
            $null = Invoke-Ui -Arguments @('ui', 'send-keys', 'ctrl+a ctrl+c', '--via', 'send-input', '-a', "$($app.Id)")
            Start-Sleep -Milliseconds 250
            $lastClipboardText = [Windows.Forms.Clipboard]::GetText()
            if ($lastClipboardText -ne 'plain clipboard text') {
                throw 'Ctrl+C did not preserve normal copying in the search field.'
            }
            $null = Invoke-Ui -Arguments @('ui', 'send-keys', 'delete', '--via', 'send-input', '-a', "$($app.Id)")
            $cleared = Invoke-Ui -Arguments @('ui', 'get-value', 'Search repositories', '-a', "$($app.Id)")
            if ($cleared.text -ne '') { throw 'Deleting selected text did not clear the search field.' }
            $null = Invoke-Ui -Arguments @('ui', 'wait-for', 'Fixture Two', '--type', 'ListItem', '-a', "$($app.Id)", '--timeout', '5000')
            Start-Sleep -Milliseconds 750
            $null = Invoke-Ui -Arguments @('ui', 'focus', 'Repositories', '-a', "$($app.Id)")
        }
        $null = Invoke-Ui -Arguments @('ui', 'send-keys', 'shift+f10', '--via', 'send-input', '-a', "$($app.Id)")
        $copies = Invoke-Ui -Arguments @('ui', 'search', 'Copy', '--type', 'MenuItem', '-a', "$($app.Id)")
        if (@($copies.matches | Where-Object name -eq 'Copy').Count -ne 1 -or
            @($copies.matches | Where-Object name -eq 'Copy Path').Count -ne 1) {
            throw "Context menu must expose separate Copy and Copy Path actions: $($copies | ConvertTo-Json -Depth 8 -Compress)"
        }
        if ($VerifyClipboard) {
            $copySelector = @($copies.matches | Where-Object name -eq 'Copy')[0].selector
            $null = Invoke-Ui -Arguments @('ui', 'invoke', $copySelector, '-a', "$($app.Id)")
            Start-Sleep -Milliseconds 250
            $lastClipboardText = [Windows.Forms.Clipboard]::GetText()
            if (-not $lastClipboardText.Contains("Repository: Fixture`r`n")) {
                throw 'Context menu Copy did not copy the selected row.'
            }
            $null = Invoke-Ui -Arguments @('ui', 'send-keys', 'shift+f10', '--via', 'send-input', '-a', "$($app.Id)")
            $copyPaths = Invoke-Ui -Arguments @('ui', 'search', 'Copy Path', '--type', 'MenuItem', '-a', "$($app.Id)")
            if ($copyPaths.matchCount -ne 1) { throw 'Context menu Copy Path was not found.' }
            $null = Invoke-Ui -Arguments @('ui', 'invoke', $copyPaths.matches[0].selector, '-a', "$($app.Id)")
            Start-Sleep -Milliseconds 250
            $lastClipboardText = [Windows.Forms.Clipboard]::GetText()
            if ($lastClipboardText -ne $expectedPath) { throw 'Context menu Copy Path did not copy the selected path.' }
            $null = Invoke-Ui -Arguments @('ui', 'invoke', 'Edit', '--type', 'MenuItem', '-a', "$($app.Id)")
            $editCopies = Invoke-Ui -Arguments @('ui', 'search', 'Copy', '--type', 'MenuItem', '-a', "$($app.Id)")
            $editCopy = @($editCopies.matches | Where-Object name -eq 'Copy')
            if ($editCopy.Count -ne 1) { throw 'Edit menu Copy was not found.' }
            $null = Invoke-Ui -Arguments @('ui', 'invoke', $editCopy[0].selector, '-a', "$($app.Id)")
            Start-Sleep -Milliseconds 250
            $lastClipboardText = [Windows.Forms.Clipboard]::GetText()
            if (-not $lastClipboardText.Contains("Repository: Fixture`r`n")) {
                throw 'Edit menu Copy did not copy the selected row.'
            }
        } else {
            $null = Invoke-Ui -Arguments @('ui', 'send-keys', 'esc', '--via', 'send-input', '-a', "$($app.Id)")
        }
        if ($VerifyClipboard) { Restore-TestClipboard }
        $env:GITNEST_UIA_TEST_ACTIVITY = 'gitnest.preview'
        $env:GITNEST_UIA_TEST_TEXT = 'Preparing synchronization preview.'
        $listenerProcess = Start-Process -FilePath $Listener -ArgumentList '--ignored', '--nocapture' -PassThru `
            -NoNewWindow -RedirectStandardOutput $listenerOutput -RedirectStandardError $listenerError
        $wait.Restart()
        do {
            if ($listenerProcess.HasExited) { throw 'The preview listener exited before subscribing.' }
            if ((Get-Content -LiteralPath $listenerOutput -Raw) -match 'GITNEST_UIA_READY') { break }
            Start-Sleep -Milliseconds 100
        } while ($wait.ElapsedMilliseconds -lt 10000)
        if ($wait.ElapsedMilliseconds -ge 10000) { throw 'The preview listener did not become ready.' }
        $null = Invoke-Ui -Arguments @('ui', 'send-keys', 'ctrl+r', '--via', 'send-input', '-a', "$($app.Id)")
        if (-not $listenerProcess.WaitForExit(12000) -or $listenerProcess.ExitCode -ne 0) {
            throw "Preview announcement was not delivered:`n$(Get-Content -LiteralPath $listenerOutput -Raw)`n$(Get-Content -LiteralPath $listenerError -Raw)"
        }
        $previewReady = Invoke-Ui -Arguments @('ui', 'wait-for', 'Preview synchronization',
            '-a', "$($app.Id)", '--timeout', '10000')
        if (-not $previewReady.found) { throw 'Manual Sync did not open the preview dialog.' }
        $previewDetails = Invoke-Ui -Arguments @('ui', 'get-value', 'Sync preview details',
            '-a', "$($app.Id)")
        if (-not $previewDetails.text.Contains('Missing')) {
            throw 'The preview dialog did not show the missing-folder blocker.'
        }
        $previewWindows = Invoke-Ui -Arguments @('ui', 'list-windows', '-a', "$($app.Id)")
        $previewDialog = $previewWindows | Where-Object { $_.title -eq 'Preview synchronization' } |
            Select-Object -First 1
        if (-not $previewDialog) { throw 'The preview window was not discoverable.' }
        $null = Invoke-Ui -Arguments @(
            'ui', 'invoke', 'Cancel sync preview', '--type', 'Button',
            '-w', "$($previewDialog.hwnd)"
        )
    }
    $null = Invoke-Ui -Arguments @('ui', 'send-keys', 'ctrl+,', '--via', 'send-input', '-a', "$($app.Id)")
    $settings = Invoke-Ui -Arguments @('ui', 'wait-for', 'Enable automatic synchronization',
        '-a', "$($app.Id)", '--timeout', '5000')
    if (-not $settings.found) { throw 'Ctrl+, did not open Preferences.' }
    $null = Invoke-Ui -Arguments @('ui', 'send-keys', 'ctrl+alt+x', '--via', 'send-input', '-a', "$($app.Id)")
    $stillOpen = Invoke-Ui -Arguments @('ui', 'search', 'Enable automatic synchronization', '-a', "$($app.Id)")
    if ($stillOpen.matchCount -ne 1 -or $app.HasExited) { throw 'Exit shortcut interrupted Preferences.' }
    $null = Invoke-Ui -Arguments @('ui', 'focus', 'Synchronization policy',
        '-a', "$($app.Id)")
    $null = Invoke-Ui -Arguments @('ui', 'send-keys', 'home down', '--via', 'send-input',
        '-a', "$($app.Id)")
    $syncMode = Invoke-Ui -Arguments @('ui', 'get-value',
        'Synchronization policy', '-a', "$($app.Id)")
    if ($syncMode.text -ne 'Push only') {
        throw "The global synchronization policy did not select Push only: $($syncMode.text)"
    }
    $null = Invoke-Ui -Arguments @('ui', 'focus', 'Automatic sync notifications',
        '-a', "$($app.Id)")
    $null = Invoke-Ui -Arguments @('ui', 'send-keys', 'home down', '--via', 'send-input',
        '-a', "$($app.Id)")
    $notification = Invoke-Ui -Arguments @('ui', 'get-value',
        'Automatic sync notifications', '-a', "$($app.Id)")
    if ($notification.text -ne 'All results') {
        throw "The global notification policy did not select All results: $($notification.text)"
    }
    $null = Invoke-Ui -Arguments @('ui', 'focus', 'Automatic sync window',
        '-a', "$($app.Id)")
    $null = Invoke-Ui -Arguments @('ui', 'send-keys', 'down', '--via', 'send-input',
        '-a', "$($app.Id)")
    $window = Invoke-Ui -Arguments @('ui', 'get-value', 'Automatic sync window',
        '-a', "$($app.Id)")
    if ($window.text -ne 'Use sync window') {
        throw "The global sync window mode was not selected: $($window.text)"
    }
    $null = Invoke-Ui -Arguments @('ui', 'invoke', 'Save', '--type', 'Button', '-a', "$($app.Id)")
    $wait.Restart()
    do {
        $saved = Get-Content -LiteralPath (Join-Path $work 'config.toml') -Raw
        if ($saved -match 'sync_mode = "push_only"' -and
            $saved -match 'notification_policy = "all"' -and
            $saved -match 'start_minute = 540' -and
            $saved -match 'end_minute = 1020') { break }
        Start-Sleep -Milliseconds 100
    } while ($wait.ElapsedMilliseconds -lt 5000)
    if ($wait.ElapsedMilliseconds -ge 5000) {
        throw 'The notification policy and sync window were not saved.'
    }
    $null = Invoke-Ui -Arguments @('ui', 'wait-for', 'Search repositories', '-a', "$($app.Id)", '--timeout', '5000')
    $null = Invoke-Ui -Arguments @('ui', 'focus', '-a', "$($app.Id)")
    $null = Invoke-Ui -Arguments @('ui', 'send-keys', 'ctrl+alt+x', '--via', 'send-input', '-a', "$($app.Id)")
    if (-not $app.WaitForExit(10000)) { throw 'Ctrl+Alt+X did not exit the main window.' }
    Write-Output 'Initial list focus, subscribed UIA notifications, Preferences persistence, modal protection, and foreground exit passed.'
}
finally {
    & winapp ui yield | Out-Null
    if ($clipboardTouched) {
        try {
            Restore-TestClipboard
        }
        catch {
            $clipboardRestoreError = $_
            Write-Warning "Could not restore the original clipboard: $_"
        }
    }
    if ($listenerProcess -and -not $listenerProcess.HasExited) { Stop-Process -Id $listenerProcess.Id }
    if ($app -and -not $app.HasExited) { Stop-Process -Id $app.Id }
    if ($listenerProcess -and $listenerProcess.HasExited -and $listenerProcess.ExitCode -ne 0 -and
        (Test-Path -LiteralPath (Join-Path $work 'listener-out.txt'))) {
        Get-Content -LiteralPath (Join-Path $work 'listener-out.txt')
        Get-Content -LiteralPath (Join-Path $work 'listener-err.txt')
    }
    if (Test-Path -LiteralPath (Join-Path $work 'app-err.txt')) {
        Get-Content -LiteralPath (Join-Path $work 'app-err.txt') -Tail 30
    }
    try { Play-DesktopCue End }
    catch { Write-Warning "Desktop audio cues unavailable: $_" }
    if ([IO.Path]::GetFileName($work).StartsWith('gitnest-accessibility-')) {
        Remove-Item -LiteralPath $work -Recurse -Force
    }
    if ($clipboardRestoreError) { throw "Clipboard restoration failed: $clipboardRestoreError" }
}
