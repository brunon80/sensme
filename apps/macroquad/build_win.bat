@echo off
rem Windows release build of the sensme-poc shell (workspace member).
rem The canonical source lives in the production workspace; this script
rem builds the Windows-local mirror at C:\Users\bruno\projects\sensme-win
rem (rsync'd from the WSL tree — see tools/README.md). The standalone-era
rem sensme-macroquad-poc-win copy is discontinued.
call "C:\Program Files (x86)\Microsoft Visual Studio\18\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul
cd /d C:\Users\bruno\projects\sensme-win
C:\Users\bruno\.cargo\bin\cargo.exe build --release -p sensme-poc
