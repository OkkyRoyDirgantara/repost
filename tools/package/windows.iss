; The installer for Windows, made with Inno Setup. `windows.ps1` calls this and gives Name, Id,
; Version, Processor, Source (the folder with the programs) and Output (the file, without .exe).
;
; It installs for one user and needs no administrator. What the user made in the application lies
; in another folder, and neither an update nor the uninstaller touches it.

#if Processor == "arm64"
  #define Allowed "arm64"
#else
  #define Allowed "x64compatible"
#endif

[Setup]
; Never change it: an update finds the older version by it.
AppId={#Id}
AppName={#Name}
AppVersion={#Version}
AppVerName={#Name} {#Version}
AppPublisher={#Name}
AppPublisherURL=https://github.com/OkkyRoyDirgantara/repost
VersionInfoVersion={#Version}
UninstallDisplayName={#Name}
UninstallDisplayIcon={app}\{#Name}.exe

PrivilegesRequired=lowest
DefaultDirName={autopf}\{#Name}
DisableProgramGroupPage=yes
ArchitecturesAllowed={#Allowed}
ArchitecturesInstallIn64BitMode={#Allowed}
MinVersion=10.0

; The application makes this name while it is open (`crates/app/src/platform/windows.rs`). The user
; closes it, not the installer, so that everything typed is stored.
AppMutex={#Id}
CloseApplications=no
; Without administrator rights it protects nothing, and the application that is opened on the last
; page would inherit it: some linked folders of the user could not be read until the next start.
RedirectionGuard=no

SetupIconFile=..\..\bins\desktop\icon.ico
WizardStyle=modern dynamic
Compression=lzma2/max
SolidCompression=yes
OutputDir={#ExtractFileDir(Output)}
OutputBaseFilename={#ExtractFileName(Output)}

[Tasks]
Name: desktopicon; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
; Also over a newer version, so that the two programs always belong together.
Source: "{#Source}\{#Name}.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Source}\script-host.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#Name}"; Filename: "{app}\{#Name}.exe"
Name: "{autodesktop}\{#Name}"; Filename: "{app}\{#Name}.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\{#Name}.exe"; Description: "{cm:LaunchProgram,{#Name}}"; Flags: nowait postinstall skipifsilent
