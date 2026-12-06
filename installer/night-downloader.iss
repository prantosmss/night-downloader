; Night Downloader setup.
;
; Build with:
;   ISCC.exe /DAppVersion=0.10.2-alpha /DStageDir="D:\...\dist\Night-Downloader-0.10.2-alpha" night-downloader.iss
;
; The setup installs only for the current user. It copies the app and the
; browser add-on and registers the native messaging helper. The app offers the
; one-time add-on setup after the first normal launch, because Chrome, Edge and
; Brave do not allow a setup program to add a local add-on.

#define AppName "Night Downloader"
#define AppPublisher "Night Downloader"
#define AppExeName "night-downloader.exe"
#define ExtensionId "koemigncogohaicglclenpkldhlcbomk"
#define FirefoxId "app@night.downloader"

#ifndef AppVersion
  #define AppVersion "0.10.2-alpha"
#endif
#ifndef VersionInfoVersion
  #define VersionInfoVersion "0.10.1.0"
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
function AutoUpdateRequested(): Boolean;
begin
  Result := ExpandConstant('{param:AUTOUPDATE|0}') = '1';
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
    WriteBrowserManifests();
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
