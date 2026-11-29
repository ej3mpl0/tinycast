; Tinycast for Windows: per-user installer (no admin rights needed).
;
;   iscc installer\tinycast.iss                       (uses target\release\tinycast.exe)
;   iscc /DSourceExe=path\to\tinycast.exe /DAppVersion=0.1.0 installer\tinycast.iss
;
; Installs to %LOCALAPPDATA%\Programs\Tinycast, adds a Start menu entry and the "Installed apps"
; entry with an uninstaller. Launch at login is the app's own setting (`launch_at_login` in its
; settings file, on by default); uninstalling removes it.

#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif
#ifndef SourceExe
  #define SourceExe "..\target\release\tinycast.exe"
#endif

[Setup]
AppId={{EC4B9C04-F8A9-4C6C-BEB9-54FC588F5DB2}
AppName=Tinycast
AppVersion={#AppVersion}
AppVerName=Tinycast {#AppVersion}
AppPublisher=Tinycast for Windows
AppPublisherURL=https://github.com/ej3mpl0/tinycast
AppSupportURL=https://github.com/ej3mpl0/tinycast/issues
AppUpdatesURL=https://github.com/ej3mpl0/tinycast/releases
AppComments=A fast, keyboard-first launcher
DefaultDirName={autopf}\Tinycast
DisableDirPage=auto
DisableProgramGroupPage=yes
DisableReadyPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\target-dist\installer
OutputBaseFilename=Tinycast-Setup-{#AppVersion}
SetupIconFile=..\assets\tinycast.ico
UninstallDisplayIcon={app}\Tinycast.exe
UninstallDisplayName=Tinycast
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=force
RestartApplications=no
VersionInfoVersion={#AppVersion}
VersionInfoProductName=Tinycast

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "es"; MessagesFile: "compiler:Languages\Spanish.isl"

[CustomMessages]
en.DeleteData=Also delete your Tinycast settings, clipboard history, snippets and imported Raycast extensions?
es.DeleteData=¿Borrar también tu configuración de Tinycast, el historial del portapapeles, los fragmentos y las extensiones de Raycast importadas?

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; DestName: "Tinycast.exe"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\Tinycast"; Filename: "{app}\Tinycast.exe"; Comment: "Tinycast launcher (Alt+Space)"

[Run]
Filename: "{app}\Tinycast.exe"; Description: "{cm:LaunchProgram,Tinycast}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; Caches and logs only; settings are asked about below.
Type: filesandordirs; Name: "{localappdata}\Tinycast"

[Code]
procedure StopTinycast();
var
  Code: Integer;
begin
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM Tinycast.exe', '', SW_HIDE, ewWaitUntilTerminated, Code);
  Sleep(400);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  StopTinycast();
  Result := '';
end;

function InitializeUninstall(): Boolean;
begin
  StopTinycast();
  Result := True;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
  begin
    { The app writes this value itself, even when the task was left unticked. }
    RegDeleteValue(HKEY_CURRENT_USER, 'Software\Microsoft\Windows\CurrentVersion\Run', 'Tinycast');
    if not UninstallSilent and
       (MsgBox(CustomMessage('DeleteData'), mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES) then
      DelTree(ExpandConstant('{userappdata}\Tinycast'), True, True, True);
  end;
end;
