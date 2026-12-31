; Installs for the current user, so no administrator rights are needed.
; Built by package.ps1, which passes Version, Stage (the files) and Output.

[Setup]
; Never change the AppId: it ties updates and the uninstaller together.
AppId={{A2C4F0C1-6C0B-4E0E-9E0C-3B7D5E1F47A8}
AppName=Roomcast
AppVersion={#Version}
AppVerName=Roomcast {#Version}
AppPublisher=Roomcast
VersionInfoVersion={#Version}
VersionInfoProductName=Roomcast
VersionInfoDescription=Roomcast Setup
DefaultDirName={autopf}\Roomcast
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
LicenseFile={#Stage}\LICENSE.txt
SetupIconFile=..\..\crates\app\icons\roomcast.ico
UninstallDisplayIcon={app}\roomcast.exe
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
OutputDir={#Output}
OutputBaseFilename=Roomcast-{#Version}-setup

[Tasks]
Name: startup; Description: "Start Roomcast when I sign in to Windows"

[Files]
Source: "{#Stage}\*"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Roomcast"; Filename: "{app}\roomcast.exe"

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Roomcast"; ValueData: """{app}\roomcast.exe"" --background"; Tasks: startup; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "Roomcast"; Tasks: not startup; Flags: deletevalue

[Run]
Filename: "{app}\roomcast.exe"; Description: "Open Roomcast"; Flags: nowait postinstall skipifsilent

[UninstallRun]
; Let it stop Sonos and unmute the computer instead of being killed.
Filename: "{app}\roomcast.exe"; Parameters: "--quit"; RunOnceId: "Quit"

[Code]
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
begin
  { Any running copy, installed or not, has to quit: only one can run at a time. }
  ExtractTemporaryFile('roomcast.exe');
  Exec(ExpandConstant('{tmp}\roomcast.exe'), '--quit', '', SW_HIDE, ewWaitUntilTerminated, Code);
  Result := '';
end;
