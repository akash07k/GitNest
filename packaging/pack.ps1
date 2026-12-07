param(
    [string]$Version,
    [string]$Output = "Releases\velopack",
    [switch]$Publish,
    [string]$GitHubToken = $env:GITHUB_TOKEN
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    $environmentFile = Join-Path $root ".env"
    if (-not $GitHubToken -and (Test-Path -LiteralPath $environmentFile)) {
        $lineNumber = 0
        foreach ($line in Get-Content -LiteralPath $environmentFile) {
            $lineNumber++
            $trimmed = $line.Trim()
            if (-not $trimmed -or $trimmed.StartsWith("#")) {
                continue
            }
            if ($trimmed -notmatch '^(?:export\s+)?GITHUB_TOKEN\s*=(.*)$') {
                continue
            }
            $value = $Matches[1].Trim()
            if ($value.Length -ge 2 -and
                (($value.StartsWith('"') -and $value.EndsWith('"')) -or
                 ($value.StartsWith("'") -and $value.EndsWith("'")))) {
                $value = $value.Substring(1, $value.Length - 2)
            }
            if (-not $value) {
                throw "$environmentFile line $lineNumber has an empty GITHUB_TOKEN."
            }
            $GitHubToken = $value
            break
        }
    }

    if (-not $GitHubToken -and (Get-Command gh -ErrorAction SilentlyContinue)) {
        $ghToken = & gh auth token 2>$null
        if ($LASTEXITCODE -eq 0 -and $ghToken) {
            $GitHubToken = ($ghToken -join "").Trim()
        }
    }

    if (-not $Version) {
        $metadata = & cargo metadata --format-version 1 --no-deps | ConvertFrom-Json
        $Version = $metadata.packages |
            Where-Object { $_.name -eq "gitnest" } |
            Select-Object -First 1 -ExpandProperty version
        if (-not $Version) {
            throw "Could not read the GitNest version from Cargo.toml."
        }
    }

    & dotnet tool restore
    if ($LASTEXITCODE -ne 0) { throw "Could not restore the Velopack CLI." }

    & .\build.bat release
    if ($LASTEXITCODE -ne 0) { throw "Release build failed." }

    $outputPath = Join-Path $root $Output
    if (Test-Path -LiteralPath $outputPath) {
        Remove-Item -LiteralPath $outputPath -Recurse -Force
    }
    $null = New-Item -ItemType Directory -Path $outputPath -Force

    if ($Publish) {
        if (-not $GitHubToken) {
            throw "Publishing needs authentication. Set GITHUB_TOKEN, configure .env, pass -GitHubToken, or sign in with 'gh auth login'."
        }
        & dotnet tool run vpk download github `
            --outputDir $outputPath `
            --channel stable `
            --repoUrl "https://github.com/akash07k/GitNest" `
            --token $GitHubToken
        if ($LASTEXITCODE -ne 0) {
            Write-Warning "No previous GitHub release was available; this will be a full release."
        }
    }

    $stage = Join-Path $root "target\velopack-pack"
    if (Test-Path -LiteralPath $stage) {
        Remove-Item -LiteralPath $stage -Recurse -Force
    }
    $null = New-Item -ItemType Directory -Path $stage
    Copy-Item -LiteralPath (Join-Path $root "target\release\gitnest.exe") -Destination $stage
    Copy-Item -LiteralPath (Join-Path $root "README.md") -Destination $stage
    Copy-Item -LiteralPath (Join-Path $root "LICENSE") -Destination $stage

    & dotnet tool run vpk pack `
        --packId GitNest `
        --packVersion $Version `
        --packDir $stage `
        --mainExe gitnest.exe `
        --aumid GitNest `
        --runtime win-x64 `
        --packTitle GitNest `
        --packAuthors akash07k `
        --channel stable `
        --outputDir $outputPath `
        --releaseNotes (Join-Path $root "CHANGELOG.md") `
        --instLicense (Join-Path $root "LICENSE")
    if ($LASTEXITCODE -ne 0) { throw "Velopack packaging failed." }

    if ($Publish) {
        & dotnet tool run vpk upload github `
            --outputDir $outputPath `
            --channel stable `
            --repoUrl "https://github.com/akash07k/GitNest" `
            --token $GitHubToken `
            --publish `
            --merge `
            --releaseName "GitNest $Version" `
            --tag "v$Version"
        if ($LASTEXITCODE -ne 0) { throw "GitHub release upload failed." }
    }

    Write-Output "Velopack artifacts: $outputPath"
}
finally {
    Pop-Location
}
