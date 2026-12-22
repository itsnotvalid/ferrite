; SPDX-License-Identifier: LicenseRef-MITNC-1.0
; Copyright (c) 2026 James Ng
;
; Standard Inno Setup 6 installer definition for Ferrite on Windows 10/11 (x86_64 and ARM64).

#ifndef AppVersion
  #define AppVersion "0.3.0"
#endif
#ifndef AppArch
  #define AppArch "x86_64"
#endif
#ifndef BinDir
  #define BinDir "..\..\build\windows-x86_64-pc-windows-msvc"
#endif
#ifndef OutDir
  #define OutDir "..\..\dist"
#endif

[Setup]
AppId={{8F64D4A2-7D3A-4E9C-A7E5-391C2A5F4B10}
AppName=Ferrite
AppVersion={#AppVersion}
AppPublisher=James Ng
AppPublisherURL=https://github.com/ngjames/ferrite
DefaultDirName={autopf}\Ferrite
DefaultGroupName=Ferrite
DisableProgramGroupPage=yes
LicenseFile=..\..\LICENSE
OutputDir={#OutDir}
OutputBaseFilename=Ferrite-{#AppVersion}-windows-{#AppArch}-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
PrivilegesRequiredOverridesAllowed=dialog
UninstallDisplayIcon={app}\Ferrite.exe
#if AppArch == "arm64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#else
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#endif

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#BinDir}\Ferrite.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Ferrite"; Filename: "{app}\Ferrite.exe"
Name: "{autodesktop}\Ferrite"; Filename: "{app}\Ferrite.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\Ferrite.exe"; Description: "{cm:LaunchProgram,Ferrite}"; Flags: nowait postinstall skipifsilent runasoriginaluser
