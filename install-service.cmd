@echo off
rem Install IrisRS as a Windows service that starts automatically with Windows.
rem Close any IrisRS window first (only one copy can run). Asks for administrator rights.
net session >nul 2>&1 || (powershell -NoProfile -Command "Start-Process -Verb RunAs -FilePath '%~f0'" & exit /b)
cd /d "%~dp0"
if not exist target\release\irisrs.exe (echo IrisRS is not built yet - run build.cmd first.& pause & exit /b 1)
taskkill /im irisrs.exe /f >nul 2>&1
target\release\irisrs.exe --install-service "%~dp0irisrs.json"
echo.
echo Manage it in services.msc ("IrisRS NVR") or with uninstall-service.cmd.
pause
