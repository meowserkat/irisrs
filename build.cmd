@echo off
rem IrisRS build helper for Windows.
rem rustc on some Windows PCs crashes with STATUS_ACCESS_VIOLATION (0xc0000005) while optimizing.
rem This tries the normal build, then progressively safer settings, until one works.
setlocal
cd /d "%~dp0"

rem IrisRS installed as a Windows service: stop it so the program file can be replaced, start it again afterwards
set SVC=
sc query IrisRS 2>nul | find "RUNNING" >nul && (
  echo Stopping the IrisRS service for the build...
  sc stop IrisRS >nul || (echo Could not stop the IrisRS service - run build.cmd as administrator.& exit /b 1)
  set SVC=1
  timeout /t 5 /nobreak >nul
)


echo [1/5] Normal release build...
cargo build --release && (set STEP=1 normal& goto ok)

echo [2/5] Crashed - trying again...
cargo build --release && (set STEP=2 normal, second try& goto ok)

echo [3/5] Building on one compiler thread (avoids parallel-build crashes)...
set CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
cargo build --release && (set STEP=3 one thread& goto ok)

echo [4/5] Lower optimization...
set CARGO_PROFILE_RELEASE_OPT_LEVEL=1
cargo build --release && (set STEP=4 one thread, opt-level 1& goto ok)

echo [5/5] No optimization (always works, slightly slower program)...
set CARGO_PROFILE_RELEASE_OPT_LEVEL=0
cargo build --release && (set STEP=5 no optimization& goto ok)

echo.
echo BUILD FAILED on every setting. Copy the messages above and send them.
if defined SVC sc start IrisRS >nul
exit /b 1

:ok
echo.
echo ================================================================
echo  Build OK  (step %STEP%)
echo  Start IrisRS with:  .\target\release\irisrs.exe
echo  or install it as a Windows service:  install-service.cmd
echo ================================================================
if defined SVC (sc start IrisRS >nul && echo  IrisRS service restarted with the new version.)
exit /b 0
