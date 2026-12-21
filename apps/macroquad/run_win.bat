@echo off
cd /d C:\Users\bruno\projects\sensme-macroquad-poc-win
if not exist logs mkdir logs
target\release\sensme-poc.exe %* 2> logs\last.log
type logs\last.log
