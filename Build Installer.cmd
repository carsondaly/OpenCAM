@echo off
setlocal
pushd "%~dp0" || exit /b 1

if not defined ISCC_EXE (
    for /f "delims=" %%I in ('where.exe ISCC.exe 2^>nul') do if not defined ISCC_EXE set "ISCC_EXE=%%I"
)
if not defined ISCC_EXE if exist "%ProgramFiles(x86)%\Inno Setup 6\ISCC.exe" set "ISCC_EXE=%ProgramFiles(x86)%\Inno Setup 6\ISCC.exe"
if not defined ISCC_EXE if exist "%ProgramFiles%\Inno Setup 7\ISCC.exe" set "ISCC_EXE=%ProgramFiles%\Inno Setup 7\ISCC.exe"
if not defined ISCC_EXE if exist "%LocalAppData%\Programs\Inno Setup 6\ISCC.exe" set "ISCC_EXE=%LocalAppData%\Programs\Inno Setup 6\ISCC.exe"
if not defined ISCC_EXE if exist "%LocalAppData%\Programs\Inno Setup 7\ISCC.exe" set "ISCC_EXE=%LocalAppData%\Programs\Inno Setup 7\ISCC.exe"
if not defined ISCC_EXE (
    echo Inno Setup 6.4 or later is required. Install it or set ISCC_EXE to its compiler path.
    popd
    exit /b 1
)

call "Build OpenCAM.cmd" --no-pause
if errorlevel 1 (
    popd
    exit /b 1
)

"%ISCC_EXE%" "OpenCAM.iss"
set "OPENCAM_INSTALLER_RESULT=%ERRORLEVEL%"
popd
exit /b %OPENCAM_INSTALLER_RESULT%
