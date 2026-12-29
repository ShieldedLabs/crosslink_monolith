@echo off
rem Runs formal\tools\verify.py with the build settings of the ph* wrappers, so that it
rem shares their build directory and compiles nothing they have already built.
rem     pherify --property FC-S001 --strict
setlocal
set "RUSTFLAGS="
set "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS=-Awarnings"
set "SOURCE_DATE_EPOCH=0"
set "PROTOC=%~dp0\protoc.exe"
set "FORMAL_CARGO_PROFILE=release-iter"
set "PYTHONUTF8=1"
if not defined CARGO_BUILD_JOBS set "CARGO_BUILD_JOBS=5"
where tlc >nul 2>nul || if exist "%~dp0..\tlc_tools\tlc.cmd" set "PATH=%~dp0..\tlc_tools;%PATH%"
python -B "%~dp0formal\tools\verify.py" %*
