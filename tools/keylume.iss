#ifndef MyAppVersion
  #define MyAppVersion "0.1.0-rc.9"
#endif

#define MyAppName "KeyLume"
#define MyAppPublisher "KeyLume"
#define MyAppExeName "keylume.exe"

[Setup]
AppId={{6F2B5C6E-7B7A-4F2A-9B39-5B9B7D6A2C11}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
DefaultDirName={autopf}\KeyLume
DefaultGroupName=KeyLume
DisableProgramGroupPage=yes
UninstallFilesDir={app}
PrivilegesRequired=lowest
OutputDir=..\dist
OutputBaseFilename=KeyLume-{#MyAppVersion}-setup
SetupIconFile=..\assets\keylume.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
UninstallDisplayName={#MyAppName}
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.22621
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "chinesesimplified"; MessagesFile: "ChineseSimplified.isl"

[CustomMessages]
english.CreateDesktopIcon=Create a desktop shortcut
english.AdditionalTasks=Additional tasks:
english.LaunchKeyLume=Launch KeyLume
chinesesimplified.CreateDesktopIcon=创建桌面快捷方式
chinesesimplified.AdditionalTasks=附加任务：
chinesesimplified.LaunchKeyLume=启动 KeyLume

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalTasks}"; Flags: unchecked

[Files]
Source: "..\target\release\keylume.exe"; DestDir: "{app}"; Flags: ignoreversion

[InstallDelete]
Type: files; Name: "{app}\LICENSE"
Type: files; Name: "{app}\README.md"
Type: files; Name: "{app}\unins*.exe"
Type: files; Name: "{app}\unins*.dat"
Type: filesandordirs; Name: "{app}\uninstall"
Type: files; Name: "{localappdata}\KeyLume\unins*.exe"
Type: files; Name: "{localappdata}\KeyLume\unins*.dat"

[Icons]
Name: "{group}\KeyLume"; Filename: "{app}\{#MyAppExeName}"
Name: "{group}\{cm:UninstallProgram,KeyLume}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\KeyLume"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[UninstallRun]
Filename: "{sys}\schtasks.exe"; Parameters: "/Delete /TN ""KeyLume AutoStart"" /F"; Flags: runhidden; RunOnceId: "KeyLumeRemoveTask"
Filename: "{sys}\reg.exe"; Parameters: "delete ""HKCU\Software\Microsoft\Windows\CurrentVersion\Run"" /v KeyLume /f"; Flags: runhidden; RunOnceId: "KeyLumeRemoveRun"
Filename: "{sys}\reg.exe"; Parameters: "delete ""HKCU\Software\Microsoft\Windows\CurrentVersion\Run"" /v SmartKey /f"; Flags: runhidden; RunOnceId: "KeyLumeRemoveLegacyRun"

[UninstallDelete]
Type: filesandordirs; Name: "{userappdata}\KeyLume"
Type: filesandordirs; Name: "{userappdata}\SmartKey"
Type: filesandordirs; Name: "{localappdata}\KeyLume"
Type: filesandordirs; Name: "{localappdata}\SmartKey"
Type: dirifempty; Name: "{app}"

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchKeyLume}"; Flags: nowait postinstall