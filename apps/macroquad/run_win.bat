@echo off
rem Run the Windows build with stderr captured to logs\last.log, then echo
rem it. CWD is apps\macroquad because the shell loads assets/ relative to
rem the process CWD (workspace layout: the exe lives in the workspace-root
rem target\). Music binding: the persisted %APPDATA%\moodwave settings
rem (or --music <dir> via the args below).
cd /d C:\Users\bruno\projects\sensme-win\apps\macroquad
if not exist logs mkdir logs
..\..\target\release\sensme-poc.exe %* 2> logs\last.log
type logs\last.log
