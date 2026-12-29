@echo off
setlocal
pushd "%~dp0" || exit /b 1
call "tools\build.cmd" installer
set "SIONI_RESULT=%errorlevel%"
popd
if not "%SIONI_RESULT%"=="0" echo Build fehlgeschlagen. Die letzte Meldung oben zeigt den betroffenen Schritt.
if not defined SIONI_NO_PAUSE pause
exit /b %SIONI_RESULT%

