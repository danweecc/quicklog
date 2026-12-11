; Inno Setup script for the QuickLog installer (Windows, 64-bit).
; Build: iscc /DAppVersion=0.1.0 /DSourceExe=path\to\quicklog.exe /DOutDir=dist packaging\windows\quicklog.iss
; Installs for the current user only, so no administrator rights are needed.
; The log and settings live in %APPDATA%\QuickLog and are never touched by install or uninstall.

#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif
#ifndef SourceExe
  #define SourceExe "..\..\target\release\quicklog.exe"
#endif
#ifndef OutDir
  #define OutDir "..\..\dist"
#endif

[Setup]
AppId={{6E0B3C55-2F0B-4E57-9F1D-6C1E0B7A51C4}
AppName=QuickLog
AppVersion={#AppVersion}
AppVerName=QuickLog {#AppVersion}
AppPublisher=QuickLog
AppPublisherURL=https://github.com/danweecc/quicklog
DefaultDirName={localappdata}\Programs\QuickLog
DefaultGroupName=QuickLog
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#OutDir}
OutputBaseFilename=QuickLog-{#AppVersion}-windows-x64-setup
SetupIconFile=..\..\app\assets\quicklog.ico
UninstallDisplayIcon={app}\QuickLog.exe
LicenseFile=..\..\LICENSE
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; DestName: "QuickLog.exe"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\..\docs\manual.md"; DestDir: "{app}\docs"; Flags: ignoreversion

[Icons]
Name: "{group}\QuickLog"; Filename: "{app}\QuickLog.exe"
Name: "{group}\Uninstall QuickLog"; Filename: "{uninstallexe}"
Name: "{autodesktop}\QuickLog"; Filename: "{app}\QuickLog.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\QuickLog.exe"; Description: "{cm:LaunchProgram,QuickLog}"; Flags: nowait postinstall skipifsilent
