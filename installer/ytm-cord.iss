; Inno Setup script for ytm-cord.
; Build locally or in CI after `cargo build --release -p ytm-cord`:
;   iscc installer\ytm-cord.iss
; Output: installer\Output\ytm-cord-setup-x86_64.exe

#define AppName "ytm-cord"
#ifndef AppVersion
  #define AppVersion "0.2.1"
#endif
#ifndef BinDir
  #define BinDir "..\target\release"
#endif
#define AppExe "ytm-cord.exe"
#define AppUrl "https://hemantkumar822.github.io/ytm-cord/"
#define RepoUrl "https://github.com/HemantKumar822/ytm-cord"

[Setup]
AppId={{8D4F62C1-9A3B-4E12-B7E4-5A9F3C218E02}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher=HemantKumar822
AppPublisherURL={#AppUrl}
AppSupportURL={#RepoUrl}/issues
AppUpdatesURL={#RepoUrl}/releases
DefaultDirName={localappdata}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
; Per-user install by default (no UAC prompt needed).
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir=Output
OutputBaseFilename=ytm-cord-setup-x86_64
Compression=lzma2/ultra
SolidCompression=yes
WizardStyle=modern
SetupIconFile=..\assets\icon\icon.ico
UninstallDisplayIcon={app}\{#AppExe}
CloseApplications=yes

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "autostart"; Description: "Start ytm-cord silently in the system tray when Windows logs in"; GroupDescription: "Startup options:"

[Files]
Source: "{#BinDir}\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BinDir}\WebView2Loader.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\CREDITS.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{group}\{#AppName} Setup"; Filename: "{app}\{#AppExe}"; Parameters: "--setup"
Name: "{group}\Uninstall {#AppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "ytm-cord"; ValueData: """{app}\{#AppExe}"" --background"; Flags: uninsdeletevalue; Tasks: autostart

[Run]
Filename: "{app}\{#AppExe}"; Description: "Launch {#AppName} Setup & System Tray"; Flags: nowait postinstall skipifsilent
