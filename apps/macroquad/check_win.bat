@echo off
rem Phase 9 check launcher — run this from your normal Windows session
rem (double-click it, or run it from a regular terminal) so the window
rem appears on your desktop.
rem
rem By default it scans the repo's synthetic tone fixtures (quick
rem scan/classify check — no real library touched).
rem To check with your real library, edit MOODWAVE_MUSIC_DIR below, or
rem pass a directory:  check_win.bat D:\path\to\music
cd /d C:\Users\bruno\projects\sensme-win\apps\macroquad
if "%~1"=="" (
  set MOODWAVE_MUSIC_DIR=C:\Users\bruno\projects\sensme-win\fixtures\formats
  ..\..\target\release\sensme-poc.exe
) else (
  ..\..\target\release\sensme-poc.exe --music "%~1"
)
