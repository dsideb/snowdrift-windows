; Inno Setup 6 script for Snowdrift. Build it with scripts\package.ps1, which
; builds the exe and the icon first and passes the version from Cargo.toml.
;
; Per-user install: no administrator rights, installs to
; %LOCALAPPDATA%\Programs\Snowdrift. Settings live in %APPDATA%\Snowdrift and
; are kept on uninstall.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef SourceDir
  #define SourceDir "..\target\release"
#endif

[Setup]
AppId={{6B0F3C2A-6E4D-4E43-9B4E-5C1D0B7A8F21}
AppName=Snowdrift
AppVersion={#AppVersion}
AppVerName=Snowdrift {#AppVersion}
AppPublisher=dsideb
AppPublisherURL=https://github.com/dsideb/snowdrift-windows
DefaultDirName={autopf}\Snowdrift
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputBaseFilename=snowdrift-setup-{#AppVersion}
OutputDir=..\dist
SetupIconFile={#SourceDir}\snowdrift.ico
UninstallDisplayIcon={app}\snowdrift.exe
UninstallDisplayName=Snowdrift
LicenseFile=..\LICENSE
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
; Snowdrift runs from the tray; close it before replacing or removing the exe.
CloseApplications=force
RestartApplications=no

[Tasks]
Name: "startup"; Description: "Start Snowdrift when I sign in to Windows"

[Files]
Source: "{#SourceDir}\snowdrift.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\snowdrift.ico"; DestDir: "{app}"; Flags: ignoreversion
; Symbols, so that crash reports name functions and source lines.
Source: "{#SourceDir}\snowdrift.pdb"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion

[Icons]
; Straight in the Start menu's app list, not in a folder of its own; uninstall
; is in Settings > Apps like any other app.
Name: "{autoprograms}\Snowdrift"; Filename: "{app}\snowdrift.exe"; IconFilename: "{app}\snowdrift.ico"; \
  AppUserModelID: "dsideb.Snowdrift"; Comment: "Falling snow over the desktop"

[InstallDelete]
; Version 0.1.0 put its shortcuts in a Snowdrift folder.
Type: filesandordirs; Name: "{autoprograms}\Snowdrift"

[Registry]
; The same value the settings window's "Start with Windows" switch writes.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; \
  ValueName: "Snowdrift"; ValueData: """{app}\snowdrift.exe"""; Tasks: startup; Flags: uninsdeletevalue
; Remove it on uninstall even when it was switched on later from the app.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; \
  ValueName: "Snowdrift"; Flags: uninsdeletevalue

[Run]
Filename: "{app}\snowdrift.exe"; Description: "Start Snowdrift now"; Flags: postinstall nowait skipifsilent

[UninstallRun]
Filename: "{sys}\taskkill.exe"; Parameters: "/IM snowdrift.exe /F"; Flags: runhidden; RunOnceId: "StopSnowdrift"
