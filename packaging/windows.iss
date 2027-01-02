; Installs for the current user, so it asks for no administrator.
[Setup]
AppId={{6B0E6C1E-3E57-4C0B-9B3B-5C1D0C9B7A41}
AppName=Atalaya
AppVersion={#Version}
AppPublisher=johnny4young
AppPublisherURL=https://github.com/johnny4young/atalaya
DefaultDirName={autopf}\Atalaya
PrivilegesRequired=lowest
DisableProgramGroupPage=yes
DisableDirPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SetupIconFile=..\assets\atalaya.ico
UninstallDisplayIcon={app}\Atalaya.exe
OutputDir=..\dist\release
OutputBaseFilename=Atalaya-{#Version}-windows-x86_64-setup
WizardStyle=modern

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "es"; MessagesFile: "compiler:Languages\Spanish.isl"

[Files]
Source: "..\dist\Atalaya\*"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\dist\installed\*"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Atalaya"; Filename: "{app}\Atalaya.exe"; AppUserModelID: "io.github.johnny4young.atalaya"

[Run]
Filename: "{app}\Atalaya.exe"; Description: "{cm:LaunchProgram,Atalaya}"; Flags: nowait postinstall skipifsilent
; After an update, the program that asked for it comes back.
Filename: "{app}\Atalaya.exe"; Flags: nowait skipifnotsilent; Check: Relaunch

[Code]
function Relaunch: Boolean;
begin
  Result := ExpandConstant('{param:relaunch|0}') = '1';
end;
