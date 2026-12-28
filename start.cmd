@echo off
setlocal DisableDelayedExpansion
if /i "%~1"=="--help" goto help
if not "%~1"=="" (
    echo This launcher only opens the local desktop. Run start.cmd --help for usage. 1>&2
    exit /b 2
)
pushd "%~dp0" || exit /b 1
cargo.exe run --locked -p bridge-desktop
set "result=%errorlevel%"
popd
exit /b %result%

:help
echo start.cmd opens the local Tauri desktop. Close its window to exit.
echo For the phone and Web gateway, run bridge-cli in a Linux terminal.
exit /b 0
