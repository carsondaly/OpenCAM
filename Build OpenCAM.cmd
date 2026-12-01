@echo off
setlocal
set "OPENCAM_CHECK=0"
set "OPENCAM_PAUSE=1"
:args
if "%~1"=="" goto locate
if /i "%~1"=="--check" (
    set "OPENCAM_CHECK=1"
    set "OPENCAM_PAUSE=0"
) else if /i "%~1"=="--no-pause" (
    set "OPENCAM_PAUSE=0"
) else (
    echo Usage: "%~nx0" [--check] [--no-pause]
    exit /b 2
)
shift
goto args

:locate
pushd "%~dp0" || exit /b 1
set "OPENCAM_CARGO="
set "OPENCAM_RESULT=0"
where.exe cargo.exe >nul 2>&1 && set "OPENCAM_CARGO=cargo.exe"
if not defined OPENCAM_CARGO if defined CARGO_HOME if exist "%CARGO_HOME%\bin\cargo.exe" set "OPENCAM_CARGO=%CARGO_HOME%\bin\cargo.exe"
if not defined OPENCAM_CARGO if exist "%USERPROFILE%\.cargo\bin\cargo.exe" set "OPENCAM_CARGO=%USERPROFILE%\.cargo\bin\cargo.exe"

if not defined OPENCAM_CARGO (
    echo [Missing] Rust and Cargo. Install stable Rust from https://rustup.rs/
    set "OPENCAM_RESULT=1"
) else (
    "%OPENCAM_CARGO%" --version
    if errorlevel 1 (
        echo [Error] Cargo could not start. Check that rustup has a stable toolchain installed.
        set "OPENCAM_RESULT=1"
    )
)

set "OPENCAM_MSVC="
where.exe cl.exe >nul 2>&1 && set "OPENCAM_MSVC=1"
set "OPENCAM_VSWHERE=%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe"
if not defined OPENCAM_MSVC if exist "%OPENCAM_VSWHERE%" (
    for /f "usebackq delims=" %%I in (`"%OPENCAM_VSWHERE%" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath`) do set "OPENCAM_MSVC=1"
)
if not defined OPENCAM_MSVC (
    echo [Missing] Microsoft C++ build tools for the Windows MSVC toolchain.
    echo Install Visual Studio Build Tools with Desktop development with C++ and a Windows SDK.
    set "OPENCAM_RESULT=1"
)

if not "%OPENCAM_RESULT%"=="0" goto finish
if "%OPENCAM_CHECK%"=="1" (
    echo Prerequisite check passed. No build was started.
    goto finish
)

if exist Cargo.lock (
    "%OPENCAM_CARGO%" build --release --locked
) else (
    "%OPENCAM_CARGO%" build --release
)
set "OPENCAM_RESULT=%ERRORLEVEL%"
if "%OPENCAM_RESULT%"=="0" (
    echo Built "%CD%\target\release\opencam.exe"
) else (
    echo OpenCAM build failed. See the Cargo error above.
)

:finish
popd
if not "%OPENCAM_RESULT%"=="0" if "%OPENCAM_PAUSE%"=="1" pause
exit /b %OPENCAM_RESULT%
