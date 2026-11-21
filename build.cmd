@echo off
rem IrisRS build helper for Windows.
rem rustc on some Windows PCs crashes with STATUS_ACCESS_VIOLATION (0xc0000005) while optimizing.
rem This tries the normal build, then progressively safer settings, until one works.
setlocal
cd /d "%~dp0"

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
exit /b 1

:ok
echo.
echo ================================================================
echo  Build OK  (step %STEP%)
echo  Start IrisRS with:  .\target\release\irisrs.exe
echo ================================================================
exit /b 0
