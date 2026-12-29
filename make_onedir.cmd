@echo off
setlocal
pushd "%~dp0" || exit /b 1
call "tools\build.cmd" portable
set "SIONI_RESULT=%errorlevel%"
popd
if not defined SIONI_NO_PAUSE pause
exit /b %SIONI_RESULT%

