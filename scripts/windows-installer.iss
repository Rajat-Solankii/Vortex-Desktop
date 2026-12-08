; SPDX-License-Identifier: GPL-3.0-only
; Inno Setup script for the Windows installer. The workflow passes the values below with /D;
; to build by hand: ISCC /DAppVersion=0.1.0 /DSourceDir=<folder with vortex-desktop.exe> scripts\windows-installer.iss

#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif
#ifndef Publisher
  #define Publisher "Vortex"
#endif
#ifndef SourceDir
  #define SourceDir "..\stage"
#endif
#ifndef OutputDir
  #define OutputDir "..\dist"
#endif

[Setup]
AppId={{CFD8E14F-C40A-41D5-8B27-11140F8D5B34}
AppName=Vortex
AppVersion={#AppVersion}
AppVerName=Vortex {#AppVersion}
AppPublisher={#Publisher}
; A per-user install needs no administrator prompt, and libmpv-2.dll can be dropped next to the app.
PrivilegesRequired=lowest
DefaultDirName={autopf}\Vortex
DisableProgramGroupPage=yes
LicenseFile={#SourceDir}\LICENSE
OutputDir={#OutputDir}
OutputBaseFilename=Vortex-Setup-windows-x64
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
SetupIconFile=..\assets\vortex.ico
UninstallDisplayIcon={app}\vortex-desktop.exe
UninstallDisplayName=Vortex

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceDir}\vortex-desktop.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\libmpv-2.dll"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "{#SourceDir}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\Inter-OFL.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Vortex"; Filename: "{app}\vortex-desktop.exe"
Name: "{autodesktop}\Vortex"; Filename: "{app}\vortex-desktop.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\vortex-desktop.exe"; Description: "{cm:LaunchProgram,Vortex}"; Flags: nowait postinstall skipifsilent
