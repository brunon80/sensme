@echo off
rem Phase 9 check launcher — run this from your normal Windows session
rem (double-click it, or run it from a regular terminal) so the window
rem appears on your desktop.
rem
rem By default it scans the six synthetic test tones (probe_music).
rem To check with your real library, edit MOODWAVE_MUSIC_DIR below, or
rem pass a directory:  check_win.bat D:\path\to\music
cd /d C:\Users\bruno\projects\sensme-macroquad-poc-win
if "%~1"=="" (
  set MOODWAVE_MUSIC_DIR=C:\Users\bruno\projects\sensme-macroquad-poc-win\probe_music
  target\release\sensme-poc.exe
) else (
  target\release\sensme-poc.exe --music "%~1"
)
