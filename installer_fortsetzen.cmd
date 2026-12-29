@echo off
setlocal
pushd "%~dp0" || exit /b 1
set "SIONI_PROGRAM=%CD%\Programm"
if exist "build\Onedir\SioniMailStudio.exe" set "SIONI_PROGRAM=%CD%\build\Onedir"
call "tools\pack.cmd" "%SIONI_PROGRAM%" installer
set "SIONI_RESULT=%errorlevel%"
popd
if not defined SIONI_NO_PAUSE pause
exit /b %SIONI_RESULT%

