@echo off
setlocal EnableExtensions

cd /d "%~dp0" || exit /b 1
cargo run --quiet --manifest-path tools\line-limit\Cargo.toml --bin install-line-limit-hook -- %*
exit /b %errorlevel%
