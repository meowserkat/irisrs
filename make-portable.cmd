@echo off
rem Creates a self-contained "portable" folder you can copy to any Windows PC.
rem Contents: irisrs.exe (static C runtime, no installs needed) + ffmpeg.exe (+ your settings if present).
setlocal
cd /d "%~dp0"
if not exist target\release\irisrs.exe (
  echo Building release first...
  cargo build --release || exit /b 1
)
if not exist ffmpeg.exe (
  echo ffmpeg.exe not found in this folder - downloading a portable copy...
  target\release\irisrs.exe --install-ffmpeg || exit /b 1
)
if not exist portable mkdir portable
copy /y target\release\irisrs.exe portable\ >nul
copy /y ffmpeg.exe portable\ >nul
if exist irisrs.json if not exist portable\irisrs.json copy /y irisrs.json portable\ >nul
copy /y README.md portable\ >nul
copy /y CHANGELOG.md portable\ >nul
echo.
echo Portable copy ready in "%cd%\portable"
echo Copy that folder anywhere (USB stick, another PC) and run irisrs.exe - nothing to install.
endlocal
