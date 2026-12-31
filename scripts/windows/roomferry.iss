; Installs for the current user, so no administrator rights are needed.
; Built by package.ps1, which passes Version, Stage (the files) and Output.

[Setup]
; Never change the AppId: it ties updates and the uninstaller together.
AppId={{A2C4F0C1-6C0B-4E0E-9E0C-3B7D5E1F47A8}
AppName=RoomFerry
AppVersion={#Version}
AppVerName=RoomFerry {#Version}
AppPublisher=RoomFerry
VersionInfoVersion={#Version}
VersionInfoProductName=RoomFerry
VersionInfoDescription=RoomFerry Setup
DefaultDirName={autopf}\RoomFerry
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
LicenseFile={#Stage}\LICENSE.txt
SetupIconFile=..\..\crates\app\icons\roomferry.ico
UninstallDisplayIcon={app}\roomferry.exe
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
OutputDir={#Output}
OutputBaseFilename=RoomFerry-{#Version}-setup

[Tasks]
Name: startup; Description: "Start RoomFerry when I sign in to Windows"

[Files]
Source: "{#Stage}\*"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\RoomFerry"; Filename: "{app}\roomferry.exe"

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "RoomFerry"; ValueData: """{app}\roomferry.exe"" --background"; Tasks: startup; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "RoomFerry"; Tasks: not startup; Flags: deletevalue

[Run]
Filename: "{app}\roomferry.exe"; Description: "Open RoomFerry"; Flags: nowait postinstall skipifsilent
; The app updates itself by running this installer silently with /RELAUNCH=<argument>.
Filename: "{app}\roomferry.exe"; Parameters: "{param:RELAUNCH}"; Flags: nowait; Check: Relaunch

[UninstallDelete]
; Downloaded updates.
Type: filesandordirs; Name: "{localappdata}\roomferry\update"
Type: dirifempty; Name: "{localappdata}\roomferry"

[UninstallRun]
; Let it stop Sonos and unmute the computer instead of being killed.
Filename: "{app}\roomferry.exe"; Parameters: "--quit"; RunOnceId: "Quit"

[Code]
function Relaunch: Boolean;
begin
  Result := ExpandConstant('{param:RELAUNCH}') <> '';
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
begin
  { Any running copy, installed or not, has to quit: only one can run at a time. }
  ExtractTemporaryFile('roomferry.exe');
  Exec(ExpandConstant('{tmp}\roomferry.exe'), '--quit', '', SW_HIDE, ewWaitUntilTerminated, Code);
  Result := '';
end;
