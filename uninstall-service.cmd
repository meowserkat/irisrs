@echo off
rem Remove the IrisRS Windows service. Settings and recordings are kept.
net session >nul 2>&1 || (powershell -NoProfile -Command "Start-Process -Verb RunAs -FilePath '%~f0'" & exit /b)
cd /d "%~dp0"
target\release\irisrs.exe --uninstall-service
pause
