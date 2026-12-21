@echo off
call "C:\Program Files (x86)\Microsoft Visual Studio\18\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul
cd /d C:\Users\bruno\projects\sensme-macroquad-poc-win
C:\Users\bruno\.cargo\bin\cargo.exe build --release -p sensme-poc
