; Senritsu (旋律) — Modern Multi-Language Windows Installer (Inno Setup 6)
; Build in CI: iscc /DAppVersion=0.1.1 installer\senritsu.iss

#ifndef AppVersion
  #define AppVersion "0.1.1"
#endif

#define AppName "Senritsu"
#define AppPublisher "Egehan Şımarık"
#define AppURL "https://github.com/egehansimarikk/Senritsu"
#define AppUserModelId "com.egehansimarikk.senritsu"
#define AppExeName "senritsu.exe"
#define AuthExeName "senritsu-auth.exe"
#define YtDlpExeName "yt-dlp.exe"

[Setup]
AppId={{8F6C2B9A-7E14-4C6D-9B01-5E8E7A2D4F11}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} v{#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppURL}
AppSupportURL={#AppURL}/issues
AppUpdatesURL={#AppURL}/releases
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
LicenseFile=..\LICENSE
OutputDir=..\dist
OutputBaseFilename=Senritsu-Setup-v{#AppVersion}-windows-x64
SetupIconFile=senritsu.ico
UninstallDisplayIcon={app}\{#AppExeName}
UninstallDisplayName={#AppName} (旋律)
Compression=lzma2/ultra64
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog

; Modern Anime-Themed Wizard Styling
WizardStyle=modern
WizardImageFile=wizard-banner.bmp
WizardSmallImageFile=wizard-small.bmp
WizardImageStretch=yes
BackColor=$00261418
BackColor2=$003A1B24
BackColorDirection=toptobottom

; Graceful Upgrade & Running Process Handling
CloseApplications=yes
CloseApplicationsFilter=senritsu.exe,senritsu-auth.exe
RestartApplications=no
AppMutex=SenritsuSingleInstanceMutex

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "turkish"; MessagesFile: "compiler:Languages\Turkish.isl"
Name: "japanese"; MessagesFile: "compiler:Languages\Japanese.isl"

[CustomMessages]
english.LaunchApp=Launch Senritsu now
english.CreateDesktopIcon=Create a desktop shortcut
english.AppDescription=Native Rust YouTube Music Desktop Client (旋律)
english.ClosingRunningApp=Closing running Senritsu instance before upgrading...

turkish.LaunchApp=Senritsu'yu Şimdi Başlat
turkish.CreateDesktopIcon=Masaüstü kısayolu oluştur
turkish.AppDescription=Native Rust YouTube Music Masaüstü İstemcisi (旋律)
turkish.ClosingRunningApp=Yükseltme öncesi çalışan Senritsu kapatılıyor...

japanese.LaunchApp=今すぐ Senritsu を起動する
japanese.CreateDesktopIcon=デスクトップにショートカットを作成する
japanese.AppDescription=ネイティブ Rust 製 YouTube Music デスクトップクライアント (旋律)
japanese.ClosingRunningApp=アップグレード前に起動中の Senritsu を終了しています...

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\target\release\{#AppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\{#AuthExeName}"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "..\target\release\{#YtDlpExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "senritsu.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[UninstallDelete]
Type: files; Name: "{app}\{#YtDlpExeName}"
Type: dirifempty; Name: "{app}"

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExeName}"; IconFilename: "{app}\senritsu.ico"; Comment: "{cm:AppDescription}"; AppUserModelID: "{#AppUserModelId}"
Name: "{group}\{cm:UninstallProgram,{#AppName}}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; IconFilename: "{app}\senritsu.ico"; Comment: "{cm:AppDescription}"; AppUserModelID: "{#AppUserModelId}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExeName}"; Description: "{cm:LaunchApp}"; Flags: nowait postinstall skipifsilent

[Code]
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ResultCode: Integer;
begin
  // Ensure any running Senritsu instance exits cleanly before overwriting binaries
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM senritsu.exe /T', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM senritsu-auth.exe /T', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Result := '';
end;
