; OpenMode installer (Inno Setup 6). Built by the Release workflow; to build it
; locally, after `cargo build --release -p om-app -p om-cli`:
;   iscc /DAppVersion=0.3.0 installer\OpenMode.iss
; The installer lands in dist\.

#ifndef AppVersion
  #define AppVersion "0.0.0-dev"
#endif
; The file version needs plain numbers: 0.3.0 for 0.3.0-beta.1.
#ifndef NumericVersion
  #define NumericVersion "0.0.0"
#endif
#ifndef OutputName
  #define OutputName "OpenMode-v" + AppVersion + "-setup"
#endif

#define AppName "OpenMode"
#define AppExe "OpenMode.exe"
#define RunKey "Software\Microsoft\Windows\CurrentVersion\Run"

[Setup]
; Never change AppId: Windows uses it to find the installed copy on upgrade.
AppId={{B16AC34A-BE6E-4D08-9BFA-72363BB302A1}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
VersionInfoVersion={#NumericVersion}
AppPublisher=OpenMode contributors
AppPublisherURL=https://github.com/jcrlescano/OpenMode
AppSupportURL=https://github.com/jcrlescano/OpenMode/issues
AppUpdatesURL=https://github.com/jcrlescano/OpenMode/releases
; Per-user install: no admin prompt, into %LOCALAPPDATA%\Programs\OpenMode.
PrivilegesRequired=lowest
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
LicenseFile=..\LICENSE
SetupIconFile=..\crates\om-app\assets\OpenMode.ico
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
OutputDir=..\dist
OutputBaseFilename={#OutputName}
; The tray app and the control window each hold a mutex while running; setup
; asks the user to close OpenMode before it replaces the files.
AppMutex=Local\OpenMode.tray,Local\OpenMode.window
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "autostart"; Description: "Start OpenMode with &Windows"; GroupDescription: "Startup:"
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Shortcuts:"; Flags: unchecked

[Files]
Source: "..\target\release\OpenMode.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\om.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Registry]
; The same value the app's own "Start with Windows" setting writes.
Root: HKCU; Subkey: "{#RunKey}"; ValueType: string; ValueName: "{#AppName}"; \
  ValueData: """{app}\{#AppExe}"" --autostart"; Tasks: autostart

[Run]
Filename: "{app}\{#AppExe}"; Description: "Launch OpenMode"; Flags: nowait postinstall skipifsilent

[Code]
// Remove the Run value on uninstall even if it was turned on from the app's
// Settings rather than by setup. Profiles and config in %APPDATA%\OpenMode
// are kept, so a reinstall picks them up.
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
    RegDeleteValue(HKEY_CURRENT_USER, '{#RunKey}', '{#AppName}');
end;
