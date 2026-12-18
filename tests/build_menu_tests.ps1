$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$fixture = Join-Path ([IO.Path]::GetTempPath()) "gitnest-build-menu-$([guid]::NewGuid().ToString('N'))"

try {
    $buildTools = Join-Path $fixture 'program-files\Microsoft Visual Studio\18\BuildTools\VC\Auxiliary\Build'
    $bin = Join-Path $fixture 'bin'
    $null = New-Item -ItemType Directory -Path $buildTools, $bin -Force
    Copy-Item -LiteralPath (Join-Path $root 'build.bat') -Destination $fixture
    Set-Content -LiteralPath (Join-Path $buildTools 'vcvars64.bat') -Value '@exit /b 0'
    Add-Type -TypeDefinition 'public static class CargoStub { public static int Main(string[] args) { return 0; } }' `
        -OutputAssembly (Join-Path $bin 'cargo.exe') -OutputType ConsoleApplication

    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = $env:ComSpec
    $start.Arguments = '/d /c build.bat release'
    $start.WorkingDirectory = $fixture
    $start.UseShellExecute = $false
    $start.RedirectStandardInput = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.EnvironmentVariables['ProgramFiles(x86)'] = Join-Path $fixture 'program-files'
    $start.EnvironmentVariables['ProgramFiles'] = Join-Path $fixture 'program-files'
    $start.EnvironmentVariables['LIBCLANG_PATH'] = $fixture
    $start.EnvironmentVariables['PATH'] = "$bin;$env:PATH"
    $start.EnvironmentVariables['INTERACTIVE'] = '1'
    $start.EnvironmentVariables['ACTION'] = 'installer'

    $process = [Diagnostics.Process]::Start($start)
    $stdout = $process.StandardOutput.ReadToEndAsync()
    $stderr = $process.StandardError.ReadToEndAsync()
    $process.StandardInput.WriteLine('0')
    $process.StandardInput.WriteLine('0')
    $process.StandardInput.Close()
    if (-not $process.WaitForExit(15000)) {
        Stop-Process -Id $process.Id -Force
        throw 'Nested release build did not exit.'
    }
    $output = $stdout.GetAwaiter().GetResult()
    $errors = $stderr.GetAwaiter().GetResult()
    if ($process.ExitCode -ne 0 -or $output -notmatch 'Release executable:' -or
        $output -match 'Press any key|Select an option:') {
        throw "Nested release build was not unattended.`n$output`n$errors"
    }

    $start.Arguments = '/d /c build.bat'
    $process = [Diagnostics.Process]::Start($start)
    $stdout = $process.StandardOutput.ReadToEndAsync()
    $stderr = $process.StandardError.ReadToEndAsync()
    $process.StandardInput.WriteLine('0')
    $process.StandardInput.Close()
    if (-not $process.WaitForExit(15000)) {
        Stop-Process -Id $process.Id -Force
        throw 'Interactive build menu did not exit.'
    }
    $output = $stdout.GetAwaiter().GetResult()
    $errors = $stderr.GetAwaiter().GetResult()
    if ($process.ExitCode -ne 0 -or $output -notmatch 'Select an option:' -or
        $output -match 'Building Velopack installer') {
        throw "Build menu inherited an action.`n$output`n$errors"
    }
    Write-Output 'Nested release builds do not inherit interactive menu state.'
}
finally {
    if (Test-Path -LiteralPath $fixture) {
        Remove-Item -LiteralPath $fixture -Recurse -Force
    }
}
