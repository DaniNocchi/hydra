; autoscan fork: the Windows installer (Inno Setup 6), beside the zip.
;
; Installs for the current user only (no admin prompt) into
; %LOCALAPPDATA%\Programs\Hydra Autoscan: a folder the user can write, so
; the Patch button can update it in place like the zip. Start menu
; shortcut, optional desktop shortcut, an uninstaller in Settings > Apps.
; Hydra's data (library, settings) lives elsewhere and is kept on
; uninstall.
;
; iscc /DAppVersion=5.0.2 /DAppTag=v5.0.2-07 (shown without the v) /DSourceDir=<the Hydra folder>
;      /DOutputName=<file name without .exe> /DOutputDir=<dir> hydra-fork.iss

#ifndef AppVersion
  #error AppVersion is required
#endif
#ifndef AppTag
  #define AppTag AppVersion
#endif
; Settings > Apps shows the fork's version (5.0.2-07); the app keeps it
; current after a Patch (services/installed_version.rs)
#if Copy(AppTag, 1, 1) == "v"
  #define ShownVersion Copy(AppTag, 2)
#else
  #define ShownVersion AppTag
#endif

[Setup]
AppId={{6E1B8C52-3F0A-4C3B-9D1E-A7A5F0C2B9D4}
AppName=Hydra Autoscan
AppVersion={#ShownVersion}
VersionInfoVersion={#AppVersion}
AppVerName=Hydra Autoscan {#AppTag}
AppPublisher=DaniNocchi (unofficial fork of Hydra)
AppPublisherURL=https://github.com/DaniNocchi/hydra
AppSupportURL=https://github.com/DaniNocchi/hydra/issues
AppUpdatesURL=https://github.com/DaniNocchi/hydra/releases
DefaultDirName={localappdata}\Programs\Hydra Autoscan
DefaultGroupName=Hydra Autoscan
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#OutputDir}
OutputBaseFilename={#OutputName}
SetupIconFile={#SourcePath}\..\..\crates\hydra-gpui\resources\hydra.ico
UninstallDisplayIcon={app}\Hydra Neo.exe
UninstallDisplayName=Hydra Autoscan
LicenseFile={#SourcePath}\..\..\LICENSE
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
; Hydra running: the installer asks to close it
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "ptbr"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\Hydra Autoscan"; Filename: "{app}\Hydra Neo.exe"
Name: "{group}\{cm:UninstallProgram,Hydra Autoscan}"; Filename: "{uninstallexe}"
Name: "{userdesktop}\Hydra Autoscan"; Filename: "{app}\Hydra Neo.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\Hydra Neo.exe"; Description: "{cm:LaunchProgram,Hydra Autoscan}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; what Patch added after the install (the installer only knows its own files)
Type: filesandordirs; Name: "{app}"
