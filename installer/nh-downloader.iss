; NH Downloader setup.
;
; Build with:
;   ISCC.exe /DAppVersion=0.6.0-alpha /DStageDir="D:\...\dist\NH-Downloader-0.6.0-alpha" nh-downloader.iss
;
; The setup installs only for the current user. It copies the app and the
; browser add-on and registers the native messaging helper. The app guides the
; one-time "Load unpacked" step from Settings > Browser, because Chrome, Edge
; and Brave do not allow a setup program to add a local add-on.

#define AppName "NH Downloader"
#define AppPublisher "NH Downloader"
#define AppExeName "nh-downloader.exe"
#define ExtensionId "koemigncogohaicglclenpkldhlcbomk"
#define FirefoxId "nh-downloader@nh.app"

#ifndef AppVersion
  #define AppVersion "0.6.0-alpha"
#endif
#ifndef VersionInfoVersion
  #define VersionInfoVersion "0.6.0.0"
#endif
#ifndef StageDir
  #define StageDir "..\dist\NH-Downloader-" + AppVersion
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
DefaultDirName={localappdata}\Programs\NH Downloader
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=..\dist
OutputBaseFilename=NH-Downloader-{#AppVersion}-Setup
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
CloseApplicationsFilter=nh-downloader.exe,nh-host.exe,aria2c.exe
RestartApplications=no
AllowNoIcons=yes
SetupLogging=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Messages]
WelcomeLabel1=Welcome to NH Downloader
WelcomeLabel2=A download manager that cares about you.%n%nThis will install NH Downloader for you only. No administrator password is needed.

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Shortcuts:"; Flags: checkedonce

[Files]
Source: "{#StageDir}\nh-downloader.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\nh-host.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\aria2c.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\aria2-COPYING.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\README.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\browser\*"; DestDir: "{app}\browser"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{userprograms}\{#AppName}"; Filename: "{app}\{#AppExeName}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; Tasks: desktopicon

; An update replaces an earlier copy in place under the same product folder, so
; the former "NH Downloader Alpha" shortcuts would otherwise linger beside the
; new ones.
[InstallDelete]
Type: files; Name: "{userprograms}\NH Downloader Alpha.lnk"
Type: files; Name: "{autodesktop}\NH Downloader Alpha.lnk"

[Registry]
Root: HKCU; Subkey: "Software\Google\Chrome\NativeMessagingHosts\com.nhdownloader.host"; ValueType: string; ValueName: ""; ValueData: "{app}\browser\com.nhdownloader.host.json"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Microsoft\Edge\NativeMessagingHosts\com.nhdownloader.host"; ValueType: string; ValueName: ""; ValueData: "{app}\browser\com.nhdownloader.host.json"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\com.nhdownloader.host"; ValueType: string; ValueName: ""; ValueData: "{app}\browser\com.nhdownloader.host.json"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Mozilla\NativeMessagingHosts\com.nhdownloader.host"; ValueType: string; ValueName: ""; ValueData: "{app}\browser\com.nhdownloader.host.firefox.json"; Flags: uninsdeletekey

[Run]
Filename: "{app}\{#AppExeName}"; Description: "Launch {#AppName}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: files; Name: "{app}\browser\com.nhdownloader.host.json"
Type: files; Name: "{app}\browser\com.nhdownloader.host.firefox.json"
Type: dirifempty; Name: "{app}\browser"
Type: dirifempty; Name: "{app}"

[UninstallRun]
Filename: "{sys}\taskkill.exe"; Parameters: "/F /IM nh-downloader.exe"; Flags: runhidden; RunOnceId: "CloseNH"
Filename: "{sys}\taskkill.exe"; Parameters: "/F /IM nh-host.exe"; Flags: runhidden; RunOnceId: "CloseHost"
Filename: "{sys}\taskkill.exe"; Parameters: "/F /IM aria2c.exe"; Flags: runhidden; RunOnceId: "CloseEngine"

[Code]
function JsonEscape(const Value: String): String;
begin
  Result := Value;
  StringChangeEx(Result, '\', '\\', True);
end;

function JsonManifest(const Origins: String): String;
begin
  Result := '{' + #13#10 +
    '  "name": "com.nhdownloader.host",' + #13#10 +
    '  "description": "NH Downloader browser handover",' + #13#10 +
    '  "path": "' + JsonEscape(ExpandConstant('{app}\nh-host.exe')) + '",' + #13#10 +
    '  "type": "stdio",' + #13#10 +
    '  "allowed_origins": ["' + Origins + '"]' + #13#10 +
    '}';
end;

function FirefoxManifest(): String;
begin
  Result := '{' + #13#10 +
    '  "name": "com.nhdownloader.host",' + #13#10 +
    '  "description": "NH Downloader browser handover",' + #13#10 +
    '  "path": "' + JsonEscape(ExpandConstant('{app}\nh-host.exe')) + '",' + #13#10 +
    '  "type": "stdio",' + #13#10 +
    '  "allowed_extensions": ["{#FirefoxId}"]' + #13#10 +
    '}';
end;

procedure WriteBrowserManifests();
var
  BrowserDir: String;
  ChromeFile: String;
  FirefoxFile: String;
begin
  BrowserDir := ExpandConstant('{app}\browser');
  ChromeFile := BrowserDir + '\com.nhdownloader.host.json';
  FirefoxFile := BrowserDir + '\com.nhdownloader.host.firefox.json';
  if not SaveStringToFile(ChromeFile, JsonManifest('chrome-extension://{#ExtensionId}/'), False) then
    MsgBox('The browser helper file could not be written. The app still works; browser handover will need a repair install.', mbError, MB_OK);
  if not SaveStringToFile(FirefoxFile, FirefoxManifest(), False) then
    MsgBox('The Firefox helper file could not be written. The app still works; browser handover will need a repair install.', mbError, MB_OK);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ResultCode: Integer;
begin
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM nh-downloader.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM nh-host.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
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
    Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM nh-downloader.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM nh-host.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM aria2c.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  end;
end;
