; Night Downloader setup.
;
; Build with:
;   ISCC.exe /DAppVersion=0.8.0-alpha /DStageDir="D:\...\dist\Night-Downloader-0.8.0-alpha" night-downloader.iss
;
; The setup installs only for the current user. It copies the app and the
; browser add-on and registers the native messaging helper. The app guides the
; one-time "Load unpacked" step from Settings > Browser, because Chrome, Edge
; and Brave do not allow a setup program to add a local add-on.

#define AppName "Night Downloader"
#define AppPublisher "Night Downloader"
#define AppExeName "night-downloader.exe"
#define ExtensionId "koemigncogohaicglclenpkldhlcbomk"
#define FirefoxId "app@night.downloader"

#ifndef AppVersion
  #define AppVersion "0.8.0-alpha"
#endif
#ifndef VersionInfoVersion
  #define VersionInfoVersion "0.8.0.0"
#endif
#ifndef StageDir
  #define StageDir "..\dist\Night-Downloader-" + AppVersion
#endif

[Setup]
AppId={{2F62EA13-CED2-4B01-8201-A809D5445F7A}
AppName={#AppName}
AppVersion={#AppVersion}
; Windows file versions are numeric, so the setup carries the release part
; while AppVersion keeps the prerelease label in Apps & Features. build.ps1
; passes the numeric version from Cargo.toml.
VersionInfoVersion={#VersionInfoVersion}
AppPublisher={#AppPublisher}
DefaultDirName={localappdata}\Programs\Night Downloader
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=..\dist
OutputBaseFilename=Night-Downloader-{#AppVersion}-Setup
SetupIconFile=..\assets\app.ico
UninstallDisplayIcon={app}\{#AppExeName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern dynamic
WizardImageFile=wizard-large.bmp
WizardSmallImageFile=wizard-small.bmp
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes
CloseApplicationsFilter=night-downloader.exe,night-host.exe,aria2c.exe
RestartApplications=no
AllowNoIcons=yes
SetupLogging=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Messages]
WelcomeLabel1=Welcome to Night Downloader
WelcomeLabel2=A download manager that cares about you.%n%nThis will install Night Downloader for you only. No administrator password is needed.

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Shortcuts:"; Flags: checkedonce

[Files]
Source: "{#StageDir}\night-downloader.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\night-host.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\aria2c.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\aria2-COPYING.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\README.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\install-extension.ps1"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\browser\*"; DestDir: "{app}\browser"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{userprograms}\{#AppName}"; Filename: "{app}\{#AppExeName}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Google\Chrome\NativeMessagingHosts\night.downloader.host"; ValueType: string; ValueName: ""; ValueData: "{app}\browser\night.downloader.host.json"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Microsoft\Edge\NativeMessagingHosts\night.downloader.host"; ValueType: string; ValueName: ""; ValueData: "{app}\browser\night.downloader.host.json"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\night.downloader.host"; ValueType: string; ValueName: ""; ValueData: "{app}\browser\night.downloader.host.json"; Flags: uninsdeletekey
; Add-ons loaded before 0.7.0 still ask for this older name.
Root: HKCU; Subkey: "Software\Google\Chrome\NativeMessagingHosts\com.nhdownloader.host"; ValueType: string; ValueName: ""; ValueData: "{app}\browser\com.nhdownloader.host.json"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Microsoft\Edge\NativeMessagingHosts\com.nhdownloader.host"; ValueType: string; ValueName: ""; ValueData: "{app}\browser\com.nhdownloader.host.json"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\com.nhdownloader.host"; ValueType: string; ValueName: ""; ValueData: "{app}\browser\com.nhdownloader.host.json"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Mozilla\NativeMessagingHosts\night.downloader.host"; ValueType: string; ValueName: ""; ValueData: "{app}\browser\night.downloader.host.firefox.json"; Flags: uninsdeletekey

[Run]
Filename: "{app}\{#AppExeName}"; Description: "Launch {#AppName}"; Flags: nowait postinstall skipifsilent
; The in-app updater runs setup silently with /AUTOUPDATE=1. The normal entry
; above is skipped in silent mode, so this one reopens the app after installing.
Filename: "{app}\{#AppExeName}"; Flags: nowait; Check: AutoUpdateRequested

[UninstallDelete]
Type: files; Name: "{app}\browser\night.downloader.host.json"
Type: files; Name: "{app}\browser\com.nhdownloader.host.json"
Type: files; Name: "{app}\browser\night.downloader.host.firefox.json"
Type: dirifempty; Name: "{app}\browser"
Type: dirifempty; Name: "{app}"

[UninstallRun]
Filename: "{sys}\taskkill.exe"; Parameters: "/F /IM night-downloader.exe"; Flags: runhidden; RunOnceId: "CloseNight"
Filename: "{sys}\taskkill.exe"; Parameters: "/F /IM night-host.exe"; Flags: runhidden; RunOnceId: "CloseHost"
Filename: "{sys}\taskkill.exe"; Parameters: "/F /IM aria2c.exe"; Flags: runhidden; RunOnceId: "CloseEngine"

[Code]
var
  ChromeOptionPage: TInputOptionWizardPage;
  ChromeFoundPath: String;
  ChromeDefaultSet: Boolean;

function AutoUpdateRequested(): Boolean;
begin
  Result := ExpandConstant('{param:AUTOUPDATE|0}') = '1';
end;

function FindChromePath(): String;
var
  Value: String;
begin
  Result := '';

  if RegQueryStringValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\App Paths\chrome.exe', '', Value) then
  begin
    Value := RemoveQuotes(Value);
    if FileExists(Value) then
    begin
      Result := Value;
      Exit;
    end;
  end;

  if RegQueryStringValue(HKLM64, 'Software\Microsoft\Windows\CurrentVersion\App Paths\chrome.exe', '', Value) then
  begin
    Value := RemoveQuotes(Value);
    if FileExists(Value) then
    begin
      Result := Value;
      Exit;
    end;
  end;

  if RegQueryStringValue(HKLM32, 'Software\Microsoft\Windows\CurrentVersion\App Paths\chrome.exe', '', Value) then
  begin
    Value := RemoveQuotes(Value);
    if FileExists(Value) then
    begin
      Result := Value;
      Exit;
    end;
  end;

  Value := ExpandConstant('{localappdata}\Google\Chrome\Application\chrome.exe');
  if FileExists(Value) then
  begin
    Result := Value;
    Exit;
  end;

  Value := ExpandConstant('{commonpf}\Google\Chrome\Application\chrome.exe');
  if FileExists(Value) then
  begin
    Result := Value;
    Exit;
  end;

  Value := ExpandConstant('{commonpf32}\Google\Chrome\Application\chrome.exe');
  if FileExists(Value) then
    Result := Value;
end;

procedure ChromeHowItWorksClicked(Sender: TObject; const Link: String; LinkType: TSysLinkType);
begin
  TaskDialogMsgBox(
    'How automatic setup works',
    'Opens Chrome with your current profile.' + #13#10 +
    'Goes to the extensions page and turns on Developer mode.' + #13#10 +
    'Adds Night Downloader through Chrome''s own "Load unpacked" step.' + #13#10 +
    'Leaves Developer mode on. Chrome needs it for add-ons installed this way, and turning it off disables the add-on.' + #13#10#13#10 +
    'Chrome may show a developer-mode notice; that''s expected. Everything happens on this PC.',
    mbInformation, MB_OK, [], 0);
end;

procedure InitializeWizard();
var
  Note: TNewStaticText;
  HelpLink: TNewLinkLabel;
begin
  ChromeFoundPath := FindChromePath();

  ChromeOptionPage := CreateInputOptionPage(
    wpSelectTasks,
    'Add the Chrome add-on?',
    'Want downloads from Chrome to come straight to Night Downloader? We can set it up for you in a few seconds.',
    '',
    True, False);
  ChromeOptionPage.Add('Set it up for me');
  ChromeOptionPage.Add('I''ll do it myself');
  // Automatic setup stays off unless the user explicitly picks it.
  ChromeOptionPage.SelectedValueIndex := 1;

  Note := TNewStaticText.Create(ChromeOptionPage);
  Note.Parent := ChromeOptionPage.Surface;
  Note.Left := 0;
  Note.Top := ScaleY(84);
  Note.Width := ChromeOptionPage.SurfaceWidth;
  Note.Caption := 'Uses our automation system to open Chrome and add it for you. Chrome stays in Developer mode while the add-on is installed.';
  Note.WordWrap := True;
  Note.AdjustHeight;

  HelpLink := TNewLinkLabel.Create(ChromeOptionPage);
  HelpLink.Parent := ChromeOptionPage.Surface;
  HelpLink.Caption := '<a href="how">How it works</a>';
  HelpLink.UseVisualStyle := True;
  HelpLink.OnLinkClick := @ChromeHowItWorksClicked;
  HelpLink.AdjustHeight;
  HelpLink.Left := 0;
  HelpLink.Top := Note.Top + Note.Height + ScaleY(6);
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  if (ChromeOptionPage <> nil) and (CurPageID = ChromeOptionPage.ID) and (not ChromeDefaultSet) then
  begin
    ChromeOptionPage.SelectedValueIndex := 1;
    ChromeDefaultSet := True;
  end;
end;

function ShouldSkipPage(PageID: Integer): Boolean;
begin
  Result := False;
  if (ChromeOptionPage <> nil) and (PageID = ChromeOptionPage.ID) then
    Result := (ChromeFoundPath = '') or WizardSilent;
end;

function ChromeSetupRequested(): Boolean;
begin
  Result :=
    (not WizardSilent) and
    (ChromeFoundPath <> '') and
    (ChromeOptionPage <> nil) and
    (ChromeOptionPage.SelectedValueIndex = 0);
end;

function RunChromeSetup(): Boolean;
var
  Params: String;
  ResultCode: Integer;
  StatusFile: String;
begin
  StatusFile := ExpandConstant('{tmp}\night-chrome-addon.json');
  DeleteFile(StatusFile);

  WizardForm.StatusLabel.Caption := 'Adding the Chrome add-on...';
  WizardForm.FilenameLabel.Caption := '';
  WizardForm.Update;

  Params :=
    '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "' +
    ExpandConstant('{app}\install-extension.ps1') + '"' +
    ' -ExtensionDir "' + ExpandConstant('{app}\browser') + '"' +
    ' -ChromePath "' + ChromeFoundPath + '"' +
    ' -StatusFile "' + StatusFile + '"' +
    ' -TimeoutSeconds 60';

  Result := Exec('powershell.exe', Params, '', SW_HIDE, ewWaitUntilTerminated, ResultCode) and (ResultCode = 0);
  DeleteFile(StatusFile);
end;

procedure ShowChromeManualSteps();
var
  Message: String;
  Params: String;
  ResultCode: Integer;
begin
  Message :=
    '1. Open Chrome.' + #13#10 +
    '2. Go to chrome://extensions.' + #13#10 +
    '3. Turn on Developer mode.' + #13#10 +
    '4. Choose Load unpacked, then pick this folder:' + #13#10 +
    ExpandConstant('{app}\browser');

  if TaskDialogMsgBox(
    'Add the Chrome add-on yourself',
    Message + #13#10#13#10 + 'Open Chrome on the add-on page now?',
    mbInformation, MB_YESNO, ['Open Chrome', 'Not now'], 0) = IDYES then
  begin
    Params :=
      '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "' +
      ExpandConstant('{app}\install-extension.ps1') + '"' +
      ' -OpenExtensionsOnly' +
      ' -ChromePath "' + ChromeFoundPath + '"';
    Exec('powershell.exe', Params, '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    ShellExec('open', ExpandConstant('{app}\browser'), '', '', SW_SHOWNORMAL, ewNoWait, ResultCode);
  end;
end;

procedure DoChromeSetup();
begin
  while True do
  begin
    if RunChromeSetup() then
    begin
      WizardForm.FinishedLabel.Caption :=
        WizardForm.FinishedLabel.Caption + #13#10#13#10 + 'The Chrome add-on is ready.';
      Exit;
    end;

    if TaskDialogMsgBox(
      'Chrome didn''t finish adding the add-on',
      'You can try again, or add it yourself from Settings > Browser.',
      mbError, MB_RETRYCANCEL, ['Try again', 'Not now'], 0) <> IDRETRY then
    begin
      ShowChromeManualSteps();
      Exit;
    end;
  end;
end;

function JsonEscape(const Value: String): String;
begin
  Result := Value;
  StringChangeEx(Result, '\', '\\', True);
end;

function JsonManifest(const ManifestName, Origins: String): String;
begin
  Result := '{' + #13#10 +
    '  "name": "' + ManifestName + '",' + #13#10 +
    '  "description": "Night Downloader browser handover",' + #13#10 +
    '  "path": "' + JsonEscape(ExpandConstant('{app}\night-host.exe')) + '",' + #13#10 +
    '  "type": "stdio",' + #13#10 +
    '  "allowed_origins": ["' + Origins + '"]' + #13#10 +
    '}';
end;

function FirefoxManifest(): String;
begin
  Result := '{' + #13#10 +
    '  "name": "night.downloader.host",' + #13#10 +
    '  "description": "Night Downloader browser handover",' + #13#10 +
    '  "path": "' + JsonEscape(ExpandConstant('{app}\night-host.exe')) + '",' + #13#10 +
    '  "type": "stdio",' + #13#10 +
    '  "allowed_extensions": ["{#FirefoxId}"]' + #13#10 +
    '}';
end;

procedure WriteBrowserManifests();
var
  BrowserDir: String;
  ChromeFile: String;
  ChromeLegacyFile: String;
  FirefoxFile: String;
begin
  BrowserDir := ExpandConstant('{app}\browser');
  ChromeFile := BrowserDir + '\night.downloader.host.json';
  ChromeLegacyFile := BrowserDir + '\com.nhdownloader.host.json';
  FirefoxFile := BrowserDir + '\night.downloader.host.firefox.json';
  if not SaveStringToFile(ChromeFile, JsonManifest('night.downloader.host', 'chrome-extension://{#ExtensionId}/'), False) then
    MsgBox('The browser helper file could not be written. The app still works; browser handover will need a repair install.', mbError, MB_OK);
  // An add-on loaded before 0.7.0 still asks for the older helper name.
  if not SaveStringToFile(ChromeLegacyFile, JsonManifest('com.nhdownloader.host', 'chrome-extension://{#ExtensionId}/'), False) then
    MsgBox('The older browser helper file could not be written. The app still works; browser handover will need a repair install.', mbError, MB_OK);
  if not SaveStringToFile(FirefoxFile, FirefoxManifest(), False) then
    MsgBox('The Firefox helper file could not be written. The app still works; browser handover will need a repair install.', mbError, MB_OK);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ResultCode: Integer;
begin
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM night-downloader.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM night-host.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM aria2c.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Result := '';
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
  begin
    WriteBrowserManifests();
    if ChromeSetupRequested() then
      DoChromeSetup()
    else if (not WizardSilent) and (ChromeFoundPath <> '') then
      ShowChromeManualSteps();
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  ResultCode: Integer;
begin
  if CurUninstallStep = usUninstall then
  begin
    Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM night-downloader.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM night-host.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM aria2c.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  end;
end;
