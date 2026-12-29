@echo off
setlocal EnableExtensions DisableDelayedExpansion
set "SIONI_RUST=cargo.exe"
if exist "%USERPROFILE%\.cargo\bin\cargo.exe" set "SIONI_RUST=%USERPROFILE%\.cargo\bin\cargo.exe"
set "SIONI_CACHE=%LOCALAPPDATA%\Sioni\MailStudio\Rust"
set "CARGO_TARGET_DIR=%SIONI_CACHE%\target"
set "SIONI_REGISTRY=%SIONI_CACHE%\pakete"
echo [1/3] Lokalen Paketbestand abgleichen
robocopy "pakete" "%SIONI_REGISTRY%" /E /R:1 /W:1 /NP /NFL /NDL /NJH /NJS >nul
if errorlevel 8 exit /b 1
rem Run Cargo from the persistent registry directory. Quoting the manifest path also supports spaces.
set "SIONI_PROJECT=%CD%"
if not exist "%SIONI_CACHE%\.cargo" mkdir "%SIONI_CACHE%\.cargo"
copy /Y ".cargo\config.toml" "%SIONI_CACHE%\.cargo\config.toml" >nul || exit /b 1
pushd "%SIONI_CACHE%" || exit /b 1
echo [2/3] Sioni Mail Studio fuer Windows x64 bauen
"%SIONI_RUST%" build --manifest-path "%SIONI_PROJECT%\Cargo.toml" --locked --offline --release --target x86_64-pc-windows-msvc
set "SIONI_CODE=%errorlevel%"
popd
if not "%SIONI_CODE%"=="0" exit /b %SIONI_CODE%
if not exist "build\Onedir" mkdir "build\Onedir"
if errorlevel 1 exit /b 1
copy /B /Y "%CARGO_TARGET_DIR%\x86_64-pc-windows-msvc\release\SioniMailStudio.exe" "build\Onedir\SioniMailStudio.exe" >nul || exit /b 1
for %%F in (LICENSE README_START_HIER.md FUNKTIONSVERGLEICH.md THIRD_PARTY_NOTICES.md) do (
  copy /B /Y "%%F" "build\Onedir\%%F" >nul || exit /b 1
)
copy /B /Y "Programm\WebView2Loader.dll" "build\Onedir\WebView2Loader.dll" >nul || exit /b 1
robocopy "tools" "build\Onedir\tools" outlook.ps1 outlook-mailboxes.ps1 /R:1 /W:1 /NP /NFL /NDL /NJH /NJS >nul
if errorlevel 8 exit /b 1
copy /B /Y "Programm\tools\MicrosoftEdgeWebview2Setup.exe" "build\Onedir\tools\MicrosoftEdgeWebview2Setup.exe" >nul || exit /b 1
robocopy "Programm\OpenPGP" "build\Onedir\OpenPGP" /E /R:1 /W:1 /NP /NFL /NDL /NJH /NJS >nul
if errorlevel 8 exit /b 1
robocopy "licenses" "build\Onedir\licenses" /E /R:1 /W:1 /NP /NFL /NDL /NJH /NJS >nul
if errorlevel 8 exit /b 1
echo [3/3] Ausgabe erstellen
call "tools\pack.cmd" "%CD%\build\Onedir" "%~1"
exit /b %errorlevel%

