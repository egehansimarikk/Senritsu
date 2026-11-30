; Inno Setup Script for Senritsu (旋律) — Windows x64 MSVC
#define AppName "Senritsu"
#define AppVersion "0.1.1"
#define AppPublisher "Senritsu Contributors"
#define AppExeName "senritsu.exe"

[Setup]
AppId={{7D8E1A42-9C4B-4F31-98E4-8B4A1E9C2026}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher={#AppPublisher}
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\..\target\packaging\windows
OutputBaseFilename=Senritsu-Setup-{#AppVersion}-x64
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
PrivilegesRequired=lowest

[Languages]
Name: "turkish"; MessagesFile: "compiler:Languages\Turkish.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "japanese"; MessagesFile: "compiler:Languages\Japanese.isl"

[Files]
Source: "..\..\target\release\senritsu.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\target\release\senritsu-auth.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\assets\brand\senritsu-logo.svg"; DestDir: "{app}\assets\brand"; Flags: ignoreversion

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExeName}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Run]
Filename: "{app}\{#AppExeName}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent
