#ifndef MyAppVersion
  #define MyAppVersion "0.1.0"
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
Name: "chinesesimplified"; MessagesFile: "ChineseSimplified.isl"

[Tasks]
Name: "desktopicon"; Description: "创建桌面快捷方式"; GroupDescription: "附加任务："; Flags: unchecked

[Files]
Source: "..\target\release\keylume.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\assets\win2d\*.dll"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\KeyLume"; Filename: "{app}\{#MyAppExeName}"
Name: "{group}\卸载 KeyLume"; Filename: "{uninstallexe}"
Name: "{autodesktop}\KeyLume"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "启动 KeyLume"; Flags: nowait postinstall skipifsilent
