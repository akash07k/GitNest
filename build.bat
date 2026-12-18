@echo off
setlocal EnableExtensions
set "ACTION="
set "INTERACTIVE="

cd /d "%~dp0" || (
    echo [ERROR] Could not open the GitNest project folder.
    exit /b 1
)

if /i "%~1"=="debug" set "ACTION=debug"
if /i "%~1"=="release" set "ACTION=release"
if /i "%~1"=="verify" set "ACTION=verify"
if /i "%~1"=="release-verify" set "ACTION=release_verify"
if /i "%~1"=="clean" set "ACTION=clean"
if /i "%~1"=="installer" set "ACTION=installer"

if not defined ACTION if not "%~1"=="" (
    echo Usage: %~nx0 [debug^|release^|verify^|release-verify^|installer^|clean]
    exit /b 2
)

if not defined ACTION set "INTERACTIVE=1"

call :prepare_environment
if errorlevel 1 goto :failed

if defined ACTION goto :%ACTION%

:menu
cls
echo ==========================================
echo              GitNest build
echo ==========================================
echo.
echo   [1] Debug build
echo   [2] Release build
echo   [3] Verify source
echo   [4] Verify and build Release
echo   [5] Clean build output
echo   [6] Build installer and portable updater package
echo   [0] Exit
echo.
choice /c 1234560 /n /m "Select an option: "
if errorlevel 7 goto :exit
if errorlevel 6 goto :installer
if errorlevel 5 goto :clean
if errorlevel 4 goto :release_verify
if errorlevel 3 goto :verify
if errorlevel 2 goto :release
if errorlevel 1 goto :debug
goto :menu

:debug
echo.
echo Building GitNest Debug...
cargo build
if errorlevel 1 goto :failed
echo.
echo Debug executable: target\debug\gitnest.exe
goto :finished

:release
echo.
echo Building portable GitNest Release...
cargo build --release
if errorlevel 1 goto :failed
echo.
echo Release executable: target\release\gitnest.exe
goto :finished

:verify
call :run_verify
if errorlevel 1 goto :failed
goto :finished

:run_verify
echo.
echo Checking source line limits...
cargo test --manifest-path tools\line-limit\Cargo.toml
if errorlevel 1 exit /b %errorlevel%
cargo run --quiet --manifest-path tools\line-limit\Cargo.toml
if errorlevel 1 exit /b %errorlevel%
echo.
echo Checking formatting...
cargo fmt --check
if errorlevel 1 exit /b %errorlevel%
echo.
echo Running strict Clippy...
cargo clippy --all-targets --all-features -- -D warnings
if errorlevel 1 exit /b %errorlevel%
echo.
echo Running tests...
cargo test
if errorlevel 1 exit /b %errorlevel%
echo.
echo Building documentation...
cargo doc --no-deps
if errorlevel 1 exit /b %errorlevel%
echo.
echo Verification passed.
exit /b 0

:release_verify
call :run_verify
if errorlevel 1 goto :failed
goto :release

:clean
echo.
echo Removing Cargo build output...
cargo clean
if errorlevel 1 goto :failed
echo Build output removed.
goto :finished

:installer
echo.
echo Building Velopack installer and portable update package...
powershell.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -File ".\packaging\pack.ps1"
if errorlevel 1 goto :failed
echo.
echo Velopack release artifacts: Releases\velopack
goto :finished

:finished
if defined INTERACTIVE (
    echo.
    pause
    goto :menu
)
exit /b 0

:failed
set "RESULT=%errorlevel%"
echo.
echo [ERROR] The selected command failed with exit code %RESULT%.
if defined INTERACTIVE (
    pause
    goto :menu
)
exit /b %RESULT%

:exit
exit /b 0

:prepare_environment
where cargo >nul 2>nul
if errorlevel 1 (
    echo [ERROR] Rust is not available on PATH. Install the stable MSVC Rust toolchain first.
    exit /b 1
)

set "VSINSTALL="
set "VSWHERE=%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe"
if exist "%VSWHERE%" (
    for /f "usebackq tokens=*" %%I in (`"%VSWHERE%" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath`) do set "VSINSTALL=%%I"
)

if not defined VSINSTALL if exist "%ProgramFiles(x86)%\Microsoft Visual Studio\18\BuildTools\VC\Auxiliary\Build\vcvars64.bat" set "VSINSTALL=%ProgramFiles(x86)%\Microsoft Visual Studio\18\BuildTools"
if not defined VSINSTALL if exist "%ProgramFiles%\Microsoft Visual Studio\18\BuildTools\VC\Auxiliary\Build\vcvars64.bat" set "VSINSTALL=%ProgramFiles%\Microsoft Visual Studio\18\BuildTools"

set "VCVARS=%VSINSTALL%\VC\Auxiliary\Build\vcvars64.bat"
if not exist "%VCVARS%" (
    echo [ERROR] Visual Studio Build Tools with the x64 C++ workload were not found.
    echo Install Microsoft Visual C++ Build Tools, then run this script again.
    exit /b 1
)

call "%VCVARS%" >nul
if errorlevel 1 (
    echo [ERROR] Visual Studio environment setup failed.
    exit /b 1
)

set "LLVM_BIN=%VSINSTALL%\VC\Tools\Llvm\x64\bin"
if exist "%LLVM_BIN%\libclang.dll" set "LIBCLANG_PATH=%LLVM_BIN%"
if not defined LIBCLANG_PATH if not exist "C:\Program Files\LLVM\bin\libclang.dll" (
    echo [ERROR] libclang was not found in the Visual Studio Build Tools or C:\Program Files\LLVM.
    exit /b 1
)
if not defined LIBCLANG_PATH set "LIBCLANG_PATH=C:\Program Files\LLVM\bin"

echo Build environment ready.
exit /b 0
