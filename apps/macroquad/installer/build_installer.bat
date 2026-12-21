@echo off
rem ============================================================================
rem Moodwave Windows installer build -- run from anywhere, on Windows.
rem
rem Steps:
rem   1. MSVC environment (vcvars64 -- same Build Tools path as build_win.bat)
rem   2. cargo build --release -p sensme-poc   (workspace root target\)
rem   3. ISCC moodwave.iss  ->  installer\dist\Moodwave-<ver>-Setup.exe
rem
rem One-time prereq: Inno Setup 6 --  winget install -e --id JRSoftware.InnoSetup
rem ============================================================================
setlocal EnableExtensions

call "C:\Program Files (x86)\Microsoft Visual Studio\18\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul 2>nul
if errorlevel 1 (
  echo [installer] vcvars64.bat not found -- is Visual Studio Build Tools installed?
  exit /b 1
)

rem Repo root = three levels up (installer/ sits in apps/macroquad/).
set "REPO=%~dp0..\..\.."
pushd "%REPO%" || exit /b 1

rem Inject the crate version into the .iss (installer / exe / script never drift).
rem `findstr /b version` matches only the column-0 `version = "..."` line of
rem [package] (dependency lines are indented or start with the dep name).
set "APP_VERSION="
for /f "usebackq tokens=1,* delims==" %%a in (`findstr /b version apps\macroquad\Cargo.toml`) do if not defined APP_VERSION set "APP_VERSION=%%b"
set "APP_VERSION=%APP_VERSION:"=%"
set "APP_VERSION=%APP_VERSION: =%"
if not defined APP_VERSION (
  echo [installer] could not read version from apps\macroquad\Cargo.toml
  popd
  exit /b 1
)

cargo build --release -p sensme-poc %*
if errorlevel 1 (
  echo [installer] cargo build failed
  popd
  exit /b 1
)

rem Locate ISCC: PATH first, then the standard install dirs (winget installs
rem per-user under %LOCALAPPDATA%\Programs when elevation is not forced).
set "ISCC="
where ISCC.exe >nul 2>nul && set "ISCC=ISCC.exe"
if not defined ISCC if exist "%ProgramFiles(x86)%\Inno Setup 6\ISCC.exe" set "ISCC=%ProgramFiles(x86)%\Inno Setup 6\ISCC.exe"
if not defined ISCC if exist "%ProgramFiles%\Inno Setup 6\ISCC.exe" set "ISCC=%ProgramFiles%\Inno Setup 6\ISCC.exe"
if not defined ISCC if exist "%LOCALAPPDATA%\Programs\Inno Setup 6\ISCC.exe" set "ISCC=%LOCALAPPDATA%\Programs\Inno Setup 6\ISCC.exe"
if not defined ISCC (
  echo [installer] Inno Setup 6 not found. Install it once with:
  echo             winget install -e --id JRSoftware.InnoSetup
  popd
  exit /b 1
)

"%ISCC%" /DMyAppVersion=%APP_VERSION% "%~dp0moodwave.iss"
set "RC=%ERRORLEVEL%"
popd
if not "%RC%"=="0" (
  echo [installer] ISCC failed
  exit /b 1
)

echo.
echo [installer] OK: %~dp0dist\Moodwave-%APP_VERSION%-Setup.exe
exit /b 0