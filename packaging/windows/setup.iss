; iscc /DAppVersion=0.1.0 /DArch=x64 /DSource=<folder> /DOutput=<folder> setup.iss

[Setup]
AppId={{7B0E3E0B-5C0B-4C9E-9C53-0C2F3B1D9A67}
AppName=Hollerboard
AppVersion={#AppVersion}
AppPublisher=Tsprnay
AppCopyright=Copyright 2026 Tsprnay
VersionInfoVersion={#AppVersion}
VersionInfoDescription=Hollerboard setup
AppPublisherURL=https://github.com/Tsprnay/hollerboard
DefaultDirName={autopf}\Hollerboard
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
#if Arch == "arm64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#else
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#endif
OutputDir={#Output}
OutputBaseFilename=hollerboard-{#AppVersion}-windows-{#Arch}-setup
SetupIconFile=..\..\assets\icon.ico
UninstallDisplayIcon={app}\hollerboard.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "{#Source}\*"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Hollerboard"; Filename: "{app}\hollerboard.exe"
Name: "{autodesktop}\Hollerboard"; Filename: "{app}\hollerboard.exe"; Tasks: desktopicon

[UninstallRun]
Filename: "{app}\hollerboard.exe"; Parameters: "--mic-effect remove"; Verb: runas; Flags: shellexec waituntilterminated; RunOnceId: "RemoveEffect"; Check: EffectInstalled

[Run]
Filename: "{app}\hollerboard.exe"; Description: "{cm:LaunchProgram,Hollerboard}"; Flags: nowait postinstall skipifsilent

[Code]
function EffectInstalled: Boolean;
begin
  Result := RegKeyExists(HKLM64, 'SOFTWARE\Hollerboard\Microphones');
end;
