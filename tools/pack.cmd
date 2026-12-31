@echo off
setlocal EnableExtensions DisableDelayedExpansion
set "SIONI_DIR=%~1"
set "SIONI_BASE=Sioni_Mail_Studio_2.7.1"
set "SIONI_OUT=%CD%\Ausgabe"
set "SIONI_TMP=%SIONI_OUT%\pack-%RANDOM%-%RANDOM%"
mkdir "%SIONI_TMP%" || exit /b 1
type nul >"%SIONI_TMP%\portable.flag" || exit /b 1
tar.exe -cf "%SIONI_TMP%\Portable.zip" --format zip -C "%SIONI_DIR%" SioniMailStudio.exe WebView2Loader.dll LICENSE README_START_HIER.md FUNKTIONSVERGLEICH.md THIRD_PARTY_NOTICES.md licenses OpenPGP tools/outlook.ps1 tools/outlook-mailboxes.ps1 tools/MicrosoftEdgeWebview2Setup.exe -C "%SIONI_TMP%" portable.flag
if errorlevel 1 exit /b 1
move /Y "%SIONI_TMP%\Portable.zip" "%SIONI_OUT%\%SIONI_BASE%_Portable_x64.zip" >nul || exit /b 1
echo Portable: "%SIONI_OUT%\%SIONI_BASE%_Portable_x64.zip"
if /I "%~2"=="portable" goto fertig
set "SIONI_COMPILER=%SIONI_ISCC%"
if defined SIONI_COMPILER goto kompilieren
for %%C in ("%ProgramFiles%\Inno Setup 7\ISCC.exe" "%ProgramFiles(x86)%\Inno Setup 7\ISCC.exe" "%LOCALAPPDATA%\Programs\Inno Setup 7\ISCC.exe") do if not defined SIONI_COMPILER if exist "%%~C" set "SIONI_COMPILER=%%~C"
if not defined SIONI_COMPILER set "SIONI_COMPILER=ISCC.exe"
:kompilieren
"%SIONI_COMPILER%" "/DBuildDir=%SIONI_DIR%" "/O%SIONI_TMP%" "%CD%\installer.iss"
if errorlevel 1 (
  echo Inno-Bau abgebrochen. Nach Behebung laesst sich installer_fortsetzen.cmd erneut aufrufen.
  exit /b 1
)
for %%F in ("%SIONI_TMP%\*_Setup_Windows_x64.exe") do (
  move /Y "%%~fF" "%SIONI_OUT%\%%~nxF" >nul || exit /b 1
  echo Setup: "%SIONI_OUT%\%%~nxF"
)
"%SIONI_COMPILER%" /DPortableUpdate "/DBuildDir=%SIONI_DIR%" "/O%SIONI_TMP%" "%CD%\installer.iss"
if errorlevel 1 exit /b 1
for %%F in ("%SIONI_TMP%\*_Portable_Update_x64.exe") do (
  move /Y "%%~fF" "%SIONI_OUT%\%%~nxF" >nul || exit /b 1
  echo Portables Update: "%SIONI_OUT%\%%~nxF"
)
:fertig
del "%SIONI_TMP%\portable.flag"
rmdir "%SIONI_TMP%"
exit /b 0

