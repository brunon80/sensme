@echo off
rem Windows test run: the shell + its engine crates (the workspace members
rem the standalone-era workspace contained — the frozen sensme-orig stays
rem excluded and is gated separately: cargo test --manifest-path
rem crates\sensme-orig\Cargo.toml).
call "C:\Program Files (x86)\Microsoft Visual Studio\18\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul
cd /d C:\Users\bruno\projects\sensme-win
C:\Users\bruno\.cargo\bin\cargo.exe test --release -p sensme-poc -p moodwave-core -p moodwave-audio -p moodwave-psp-orig
