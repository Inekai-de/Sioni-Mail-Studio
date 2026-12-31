#ifndef BuildDir
  #define BuildDir "Programm"
#endif
#define FileVersion "2.8.0.0"
#define WebViewFullName "MicrosoftEdgeWebView2RuntimeInstallerX64.exe"
#define WebViewManifest AddBackslash(SourcePath) + "assets\webview2-standalone.ini"
#define WebViewFullURL ReadIni(WebViewManifest, "x64", "url", "")
#define WebViewFullSHA ReadIni(WebViewManifest, "x64", "sha256", "")
#if Len(WebViewFullSHA) != 64 || Len(WebViewFullURL) == 0
  #error "Missing WebView2 x64 release metadata"
#endif
#define DisplayVersion GetStringFileInfo(AddBackslash(BuildDir) + "SioniMailStudio.exe", "ProductVersion")
#ifdef PortableUpdate
  #define OutputName "Sioni_Mail_Studio_" + DisplayVersion + "_Portable_Update_x64"
#else
  #define OutputName "Sioni_Mail_Studio_" + DisplayVersion + "_Setup_Windows_x64"
#endif

[Setup]
AppId={{5B90D0DC-2DBA-4B86-944C-FD1486B731D8}
AppName=Sioni Mail Studio
AppVersion={#DisplayVersion}
AppVerName=Sioni Mail Studio {#DisplayVersion}
AppPublisher=Sioni
AppCopyright=© 2026 by Chris Dimperl
AppPublisherURL=https://github.com/Inekai-de/Sioni-Mail-Studio
AppSupportURL=https://github.com/Inekai-de/Sioni-Mail-Studio
AppComments=E-Mails, Kalender und Kontakte im Sioni-Design
#ifdef PortableUpdate
DefaultDirName={code:PortableDefaultDir}
AppendDefaultDirName=no
UsePreviousAppDir=no
PrivilegesRequired=lowest
Uninstallable=no
CreateUninstallRegKey=no
#else
DefaultDirName={autopf}\Sioni Mail Studio
DefaultGroupName=Sioni Mail Studio
UsePreviousAppDir=yes
PrivilegesRequired=admin
#endif
UsePreviousGroup=yes
UsePreviousTasks=yes
DisableDirPage=no
DisableProgramGroupPage=yes
SetupArchitecture=x64
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19041
OutputDir=Ausgabe
OutputBaseFilename={#OutputName}
; Use Inno's built-in Setup/Uninstall icon. Sioni branding is provided by the wizard images and application.
UninstallDisplayIcon={app}\SioniMailStudio.exe
UninstallDisplayName=Sioni Mail Studio
VersionInfoVersion={#FileVersion}
VersionInfoProductVersion={#FileVersion}
VersionInfoTextVersion={#DisplayVersion}
VersionInfoProductTextVersion={#DisplayVersion}
VersionInfoProductName=Sioni Mail Studio
#ifdef PortableUpdate
VersionInfoDescription=Sioni Mail Studio Portable Update
#else
VersionInfoDescription=Sioni Mail Studio Installer
#endif
VersionInfoCompany=Sioni
WizardStyle=modern dark hidebevels
WizardSizePercent=110
WizardImageFile=assets\installer\wizard.bmp
WizardSmallImageFile=assets\installer\wizard_small.bmp
WizardImageBackColor=$211A13
WizardSmallImageBackColor=$211A13
DefaultDialogFontName=Segoe UI
Compression=lzma2/fast
SolidCompression=yes
CloseApplications=yes
CloseApplicationsFilter=SioniMailStudio.exe,WebView2Loader.dll
RestartApplications=no
SetupMutex=SioniMailStudio.Setup
UninstallLogging=yes
UninstallLogMode=append
AllowNoIcons=yes
DisableWelcomePage=no

[Languages]
Name: "german"; MessagesFile: "compiler:Languages\German.isl"

Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "french"; MessagesFile: "compiler:Languages\French.isl"
Name: "italian"; MessagesFile: "compiler:Languages\Italian.isl"
Name: "portuguese"; MessagesFile: "compiler:Languages\Portuguese.isl"

[Messages]
german.WelcomeLabel1=Willkommen bei Sioni Mail Studio
german.WelcomeLabel2=Der Assistent installiert Sioni Mail Studio {#DisplayVersion} auf deinem Computer.%n%nDeine Konten und persönlichen Daten werden bei einer Aktualisierung beibehalten.
german.FinishedHeadingLabel=Sioni Mail Studio {#DisplayVersion} ist installiert
german.FinishedLabelNoIcons=Die Installation ist abgeschlossen. Sioni Mail Studio kann jetzt gestartet werden.

#ifndef PortableUpdate
[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

#endif

[Files]
#ifdef PortableUpdate
Source: "assets\updates\portable.flag"; DestDir: "{app}"; Flags: ignoreversion
#endif
Source: "{#BuildDir}\SioniMailStudio.exe"; DestDir: "{app}"; Flags: ignoreversion solidbreak
Source: "{#BuildDir}\tools\MicrosoftEdgeWebview2Setup.exe"; DestDir: "{app}\tools"; Flags: ignoreversion solidbreak
Source: "{#BuildDir}\WebView2Loader.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BuildDir}\README_START_HIER.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BuildDir}\FUNKTIONSVERGLEICH.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BuildDir}\THIRD_PARTY_NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BuildDir}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BuildDir}\tools\outlook.ps1"; DestDir: "{app}\tools"; Flags: ignoreversion
Source: "{#BuildDir}\tools\outlook-mailboxes.ps1"; DestDir: "{app}\tools"; Flags: ignoreversion
Source: "{#BuildDir}\licenses\*"; DestDir: "{app}\licenses"; Flags: ignoreversion recursesubdirs createallsubdirs

Source: "{#BuildDir}\OpenPGP\*"; DestDir: "{app}\OpenPGP"; Flags: ignoreversion recursesubdirs createallsubdirs

#ifndef PortableUpdate
[Icons]
Name: "{group}\Sioni Mail Studio"; Filename: "{app}\SioniMailStudio.exe"; WorkingDir: "{app}"; IconFilename: "{app}\SioniMailStudio.exe"; AppUserModelID: "Sioni.MailStudio"
Name: "{autodesktop}\Sioni Mail Studio"; Filename: "{app}\SioniMailStudio.exe"; WorkingDir: "{app}"; IconFilename: "{app}\SioniMailStudio.exe"; AppUserModelID: "Sioni.MailStudio"; Tasks: desktopicon

#endif

[CustomMessages]
german.UsageNotice=Die Benutzung dieser Software erfolgt auf eigene Gefahr.
english.UsageNotice=Use this software at your own risk.
spanish.UsageNotice=El uso de este software corre por tu cuenta y riesgo.
french.UsageNotice=Vous utilisez ce logiciel à vos propres risques.
italian.UsageNotice=L’utilizzo di questo software è a proprio rischio.
portuguese.UsageNotice=A utilização deste software é por tua conta e risco.
german.WebViewFullProgress=Das vollständige WebView2-Installationspaket wird von Microsoft heruntergeladen.
german.WebViewStillMissing=Die Laufzeit fehlt nach der Installation weiterhin.
german.WebViewCancelled=Die WebView2-Einrichtung wurde abgebrochen.
german.WebViewOfflineHint=Du kannst auch die Evergreen Standalone Runtime (x64) von Microsoft installieren und das Setup erneut starten.
english.WebViewFullProgress=Downloading the full WebView2 installer from Microsoft.
english.WebViewStillMissing=The runtime is still missing after installation.
english.WebViewCancelled=WebView2 setup was cancelled.
english.WebViewOfflineHint=You can also install the Evergreen Standalone Runtime (x64) from Microsoft and run setup again.
spanish.WebViewFullProgress=Descargando el instalador completo de WebView2 de Microsoft.
spanish.WebViewStillMissing=El componente sigue sin estar disponible tras la instalación.
spanish.WebViewCancelled=Se ha cancelado la instalación de WebView2.
spanish.WebViewOfflineHint=También puedes instalar Evergreen Standalone Runtime (x64) de Microsoft y volver a ejecutar el instalador.
french.WebViewFullProgress=Téléchargement du programme d’installation complet de WebView2 depuis Microsoft.
french.WebViewStillMissing=Le composant reste introuvable après l’installation.
french.WebViewCancelled=L’installation de WebView2 a été annulée.
french.WebViewOfflineHint=Vous pouvez également installer Evergreen Standalone Runtime (x64) de Microsoft, puis relancer le programme d’installation.
italian.WebViewFullProgress=Download del programma di installazione completo di WebView2 da Microsoft.
italian.WebViewStillMissing=Il componente continua a mancare dopo l’installazione.
italian.WebViewCancelled=Installazione di WebView2 annullata.
italian.WebViewOfflineHint=Puoi anche installare Evergreen Standalone Runtime (x64) di Microsoft e riavviare il programma di installazione.
portuguese.WebViewFullProgress=A transferir o instalador completo do WebView2 da Microsoft.
portuguese.WebViewStillMissing=O componente continua indisponível após a instalação.
portuguese.WebViewCancelled=A instalação do WebView2 foi cancelada.
portuguese.WebViewOfflineHint=Também podes instalar o Evergreen Standalone Runtime (x64) da Microsoft e executar a instalação novamente.
german.WebViewTitle=Microsoft Edge WebView2 wird eingerichtet
german.WebViewProgress=Das Setup lädt die fehlende WebView2-Laufzeit von Microsoft und installiert sie.
german.WebViewFailed=Microsoft Edge WebView2 konnte nicht eingerichtet werden (Code %1). Prüfe die Internetverbindung und klicke auf „Installieren“, um es erneut zu versuchen.
english.WebViewTitle=Setting up Microsoft Edge WebView2
english.WebViewProgress=Setup is downloading and installing the missing WebView2 Runtime from Microsoft.
english.WebViewFailed=Microsoft Edge WebView2 could not be installed (code %1). Check your internet connection and click Install to try again.
spanish.WebViewTitle=Instalando Microsoft Edge WebView2
spanish.WebViewProgress=El instalador está descargando de Microsoft e instalando el componente WebView2 que falta.
spanish.WebViewFailed=No se pudo instalar Microsoft Edge WebView2 (código %1). Comprueba la conexión a Internet y pulsa Instalar para volver a intentarlo.
french.WebViewTitle=Installation de Microsoft Edge WebView2
french.WebViewProgress=Le programme télécharge le composant WebView2 manquant auprès de Microsoft et l’installe.
french.WebViewFailed=Impossible d’installer Microsoft Edge WebView2 (code %1). Vérifiez votre connexion Internet et cliquez sur Installer pour réessayer.
italian.WebViewTitle=Installazione di Microsoft Edge WebView2
italian.WebViewProgress=Il programma scarica da Microsoft e installa il componente WebView2 mancante.
italian.WebViewFailed=Impossibile installare Microsoft Edge WebView2 (codice %1). Verifica la connessione Internet e fai clic su Installa per riprovare.
portuguese.WebViewTitle=A instalar o Microsoft Edge WebView2
portuguese.WebViewProgress=O instalador está a transferir da Microsoft o componente WebView2 em falta e a instalá-lo.
portuguese.WebViewFailed=Não foi possível instalar o Microsoft Edge WebView2 (código %1). Verifica a ligação à Internet e clica em Instalar para tentar novamente.
german.UpdateHandoffFailed=Die laufende App konnte das Update nicht freigeben. Starte die Installation erneut über Sioni Mail Studio.
english.UpdateHandoffFailed=The running app could not hand over the update. Start the installation again from Sioni Mail Studio.
spanish.UpdateHandoffFailed=La aplicación no pudo dar paso a la actualización. Vuelve a iniciar la instalación desde Sioni Mail Studio.
french.UpdateHandoffFailed=L’application n’a pas pu passer la main au programme de mise à jour. Relancez l’installation depuis Sioni Mail Studio.
italian.UpdateHandoffFailed=L’app non ha potuto avviare l’aggiornamento. Riavvia l’installazione da Sioni Mail Studio.
portuguese.UpdateHandoffFailed=A aplicação não conseguiu iniciar a atualização. Volta a iniciar a instalação a partir do Sioni Mail Studio.

[Run]
Filename: "{app}\SioniMailStudio.exe"; Parameters: "{code:RestartArguments}"; WorkingDir: "{app}"; Flags: nowait runasoriginaluser; Check: IsInAppUpdate
Filename: "{app}\SioniMailStudio.exe"; Description: "{cm:LaunchProgram,Sioni Mail Studio}"; WorkingDir: "{app}"; Flags: nowait postinstall unchecked skipifsilent runasoriginaluser; Check: not IsInAppUpdate

; There is intentionally no UninstallDelete entry for user data.

[Code]
var
  AppHasExited: Boolean;

function SioniOpenProcess(Access: LongWord; Inherit: BOOL; Pid: LongWord): THandle;
  external 'OpenProcess@kernel32.dll stdcall';
function SioniOpenEvent(Access: LongWord; Inherit: BOOL; Name: String): THandle;
  external 'OpenEventW@kernel32.dll stdcall';
function SioniSetEvent(Handle: THandle): BOOL;
  external 'SetEvent@kernel32.dll stdcall';
function SioniWait(Handle: THandle; Milliseconds: LongWord): LongWord;
  external 'WaitForSingleObject@kernel32.dll stdcall';
function SioniClose(Handle: THandle): BOOL;
  external 'CloseHandle@kernel32.dll stdcall';

#ifdef PortableUpdate
function PortableDefaultDir(Param: String): String;
var
  SourceDir: String;
begin
  SourceDir := ExpandConstant('{src}');
  if FileExists(AddBackslash(SourceDir) + 'portable.flag') then
    Result := SourceDir
  else
    Result := AddBackslash(SourceDir) + 'Sioni Mail Studio Portable';
end;
#endif

function IsInAppUpdate: Boolean;
begin
  Result := ExpandConstant('{param:SIONIUPDATE|}') <> '';
end;

function WaitForSioniExit: String;
var
  Token: String;
  Pid, I: Integer;
  App, Ready: THandle;
begin
  Result := '';
  if (not IsInAppUpdate) or AppHasExited then Exit;
  Result := CustomMessage('UpdateHandoffFailed');
  Token := ExpandConstant('{param:SIONIUPDATE|}');
  if Length(Token) <> 36 then Exit;
  for I := 1 to Length(Token) do
    if Pos(Token[I], '0123456789abcdef-') = 0 then Exit;
  Pid := StrToIntDef(ExpandConstant('{param:SIONIPID|}'), 0);
  if Pid <= 0 then Exit;
  { Obtain a handle to this instance before acknowledging readiness. Never terminate it. }
  App := SioniOpenProcess($00100000, False, Pid);
  if App = 0 then Exit;
  try
    Ready := SioniOpenEvent($0002, False, 'Local\SioniMailStudio.Update.' + Token);
    if Ready = 0 then Exit;
    try
      if not SioniSetEvent(Ready) then Exit;
      if SioniWait(App, 120000) <> 0 then Exit;
      Log('Sioni update: previous application process has exited.');
      AppHasExited := True;
      Result := '';
    finally
      SioniClose(Ready);
    end;
  finally
    SioniClose(App);
  end;
end;

function RuntimeRegistered(RootKey: HKEY): Boolean;
var
  ProductVersion: String;
  Version: Int64;
begin
  Result := False;
  if RegQueryStringValue(RootKey, 'SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}', 'pv', ProductVersion) then
    if StrToVersion(ProductVersion, Version) then
      Result := Version <> 0;
end;

function HasWebViewRuntime: Boolean;
begin
  Result := RuntimeRegistered(HKLM32) or RuntimeRegistered(HKCU);
end;

function RunWebViewInstaller(const Filename: String; var Detail: String; var Cancelled: Boolean): Boolean;
var
  Code, I: Integer;
begin
  Result := False;
  Cancelled := False;
  Code := -1;
  if Exec(Filename, '/silent /install', '', SW_HIDE, ewWaitUntilTerminated, Code) then begin
    for I := 1 to 10 do begin
      if HasWebViewRuntime then begin
        Result := True;
        Exit;
      end;
      if Code <> 0 then Break;
      Sleep(500);
    end;
  end;
  Cancelled := (Code = 1602) or (Code = 1223) or (Code = -2147023673);
  if Code = 0 then Detail := CustomMessage('WebViewStillMissing')
  else Detail := IntToStr(Code);
  Log('WebView2: ' + ExtractFileName(Filename) + ': ' + Detail);
end;

function StageStandalone(const Target: String): Boolean;
var
  Local: String;
  DownloadPage: TDownloadWizardPage;
begin
  Result := True;
  Local := ExpandConstant('{src}\{#WebViewFullName}');
  if FileExists(Local) then begin
    if CopyFile(Local, Target, False) then begin
      if CompareText(GetSHA256OfFile(Target), '{#WebViewFullSHA}') = 0 then begin
        Log('WebView2: verified local standalone installer.');
        Exit;
      end;
      DeleteFile(Target);
    end;
  end;
  Log('WebView2: downloading the full standalone installer from Microsoft.');
  DownloadPage := CreateDownloadPage(CustomMessage('WebViewTitle'), CustomMessage('WebViewFullProgress'), nil);
  DownloadPage.ShowBaseNameInsteadOfUrl := True;
  DownloadPage.Add('{#WebViewFullURL}', '{#WebViewFullName}', '{#WebViewFullSHA}');
  DownloadPage.Show;
  try
    try
      DownloadPage.Download;
    except
      if DownloadPage.AbortedByUser then Result := False
      else RaiseException(GetExceptionMessage);
    end;
  finally
    DownloadPage.Hide;
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Page: TOutputMarqueeProgressWizardPage;
  Cancelled: Boolean;
  Detail, Target: String;
begin
  Result := WaitForSioniExit;
  if Result <> '' then Exit;
  if HasWebViewRuntime then begin
    Log('WebView2: existing Evergreen Runtime found.');
    Exit;
  end;
  Page := CreateOutputMarqueeProgressPage(CustomMessage('WebViewTitle'), '');
  Page.SetText(CustomMessage('WebViewProgress'), '');
  Page.Show;
  try
    Page.Animate;
    try
      ExtractTemporaryFile('MicrosoftEdgeWebview2Setup.exe');
      if RunWebViewInstaller(ExpandConstant('{tmp}\MicrosoftEdgeWebview2Setup.exe'), Detail, Cancelled) then Exit;
      if Cancelled then begin Result := CustomMessage('WebViewCancelled'); Exit; end;
    except
      Detail := GetExceptionMessage;
    end;
  finally
    Page.Hide;
  end;
  Log('WebView2: bootstrapper did not provide a runtime; switching to standalone. ' + Detail);
  Target := ExpandConstant('{tmp}\{#WebViewFullName}');
  try
    if not StageStandalone(Target) then begin Result := CustomMessage('WebViewCancelled'); Exit; end;
    Page.SetText(CustomMessage('WebViewTitle'), '{#WebViewFullName}');
    Page.Show;
    try
      Page.Animate;
      if RunWebViewInstaller(Target, Detail, Cancelled) then Exit;
      if Cancelled then begin Result := CustomMessage('WebViewCancelled'); Exit; end;
    finally
      Page.Hide;
    end;
  except
    Detail := GetExceptionMessage;
  end;
  Result := FmtMessage(CustomMessage('WebViewFailed'), [Detail]) + #13#10 +
    CustomMessage('WebViewOfflineHint') + #13#10 + 'https://developer.microsoft.com/microsoft-edge/webview2/';
end;

function RestartArguments(Param: String): String;
var
  DataDir: String;
begin
  Result := '';
  DataDir := ExpandConstant('{param:SIONIPROFILE|}');
  if DataDir <> '' then Result := '--data-dir "' + DataDir + '"';
  if ExpandConstant('{param:SIONIDEMO|}') = '1' then Result := Trim(Result + ' --demo');
end;

procedure CurPageChanged(CurPageID: Integer);
var
  Installed: Boolean;
  Notice: String;
begin
  if CurPageID <> wpReady then Exit;
  Installed := FileExists(ExpandConstant('{app}\SioniMailStudio.exe'));
#ifndef PortableUpdate
  Installed := Installed or
    RegKeyExists(HKLM64, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{5B90D0DC-2DBA-4B86-944C-FD1486B731D8}_is1') or
    RegKeyExists(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{5B90D0DC-2DBA-4B86-944C-FD1486B731D8}_is1');
#endif
  if not Installed then begin
    Notice := CustomMessage('UsageNotice');
    if WizardForm.ReadyMemo.Lines.IndexOf(Notice) < 0 then begin
      WizardForm.ReadyMemo.Lines.Add('');
      WizardForm.ReadyMemo.Lines.Add(Notice);
    end;
    Log('Sioni first installation: ' + Notice);
  end;
end;
