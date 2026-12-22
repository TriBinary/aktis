; Inno Setup script for the Windows installer (ADR 0021). The release workflow runs:
;
;   iscc /DAppVersion=<version> /DSourceDir=<folder with aktis.exe> /DOutputDir=<dir>
;        /DOutputBaseFilename=<name> scripts\aktis.iss
;
; <folder with aktis.exe> is the packaged release folder: the binary, the OIDN DLLs
; (scripts/bundle-oidn.sh), ffmpeg.exe (scripts/build-ffmpeg.sh), dxcompiler.dll (ADR 0055),
; README, CHANGELOG, the licences, licenses/fonts/, licenses/ffmpeg/ and licenses/dxc/.

#ifndef AppVersion
  #error Pass /DAppVersion=<version>
#endif
#ifndef SourceDir
  #error Pass /DSourceDir=<folder with aktis.exe>
#endif
#ifndef OutputDir
  #define OutputDir "dist"
#endif
#ifndef OutputBaseFilename
  #define OutputBaseFilename "aktis-" + AppVersion + "-windows-x64-setup"
#endif

[Setup]
; Never change AppId: Windows uses it to recognise upgrades and the uninstaller.
AppId={{D04F1961-2D4E-400A-AA5A-811EF90BC4C5}
AppName=Aktis
AppVersion={#AppVersion}
AppVerName=Aktis {#AppVersion}
AppPublisher=Trilleo
AppPublisherURL=https://github.com/TriBinary/aktis
AppSupportURL=https://github.com/TriBinary/aktis/issues
AppUpdatesURL=https://github.com/TriBinary/aktis/releases
; Per-user install into %LOCALAPPDATA%\Programs\Aktis: no administrator prompt.
PrivilegesRequired=lowest
DefaultDirName={autopf}\Aktis
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#OutputDir}
OutputBaseFilename={#OutputBaseFilename}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
; The installer's own icon; aktis.exe carries the same one as a resource (build.rs).
SetupIconFile={#SourcePath}\..\crates\aktis-app\assets\icon\aktis.ico
UninstallDisplayIcon={app}\aktis.exe
UninstallDisplayName=Aktis

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\Aktis"; Filename: "{app}\aktis.exe"
Name: "{autodesktop}\Aktis"; Filename: "{app}\aktis.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\aktis.exe"; Description: "{cm:LaunchProgram,Aktis}"; Flags: nowait postinstall skipifsilent
; The app's own update runs this installer silently with /RELAUNCH=1 to be started again
; afterwards (ADR 0057).
Filename: "{app}\aktis.exe"; Flags: nowait; Check: RelaunchAfterUpdate

[Code]
function RelaunchAfterUpdate: Boolean;
begin
  Result := ExpandConstant('{param:RELAUNCH|0}') = '1';
end;
