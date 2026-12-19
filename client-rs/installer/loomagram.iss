; Установщик Windows. Сборка: ISCC.exe loomagram.iss /DAppVersion=1.15.4 (рядом должны лежать Loomagram-windows-x64.exe и icon.ico).
#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif

[Setup]
AppId={{6F2A3C1E-5B7D-4E8A-9C41-1A2B3C4D5E6F}
AppName=Loomagram
AppVersion={#AppVersion}
AppPublisher=Loomagram
AppPublisherURL=https://loomagram.site
DefaultDirName={localappdata}\Programs\Loomagram
DefaultGroupName=Loomagram
PrivilegesRequired=lowest
OutputDir=.
OutputBaseFilename=Loomagram-Setup
SetupIconFile=icon.ico
UninstallDisplayIcon={app}\Loomagram.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesInstallIn64BitMode=x64compatible
; программа живёт в трее и на обычную просьбу закрыться не отвечает
CloseApplications=force
RestartApplications=no

[Languages]
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"

[Tasks]
Name: "desktopicon"; Description: "Значок на рабочем столе"; Flags: unchecked
Name: "removeold"; Description: "Удалить старую версию Loomagram (она больше не обновляется)"; Check: OldInstalled

[Files]
Source: "Loomagram-windows-x64.exe"; DestDir: "{app}"; DestName: "Loomagram.exe"; Flags: ignoreversion

[Icons]
Name: "{group}\Loomagram"; Filename: "{app}\Loomagram.exe"
Name: "{autodesktop}\Loomagram"; Filename: "{app}\Loomagram.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\Loomagram.exe"; Description: "Запустить Loomagram"; Flags: nowait postinstall

[Code]
const
  // Предыдущее приложение на Electron: его ключ в списке программ вычисляется из идентификатора и у всех один
  OldKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\45d4c353-d9f8-5cc9-9fd5-7a13487f14a5';

function OldUninstaller: String;
var
  Command: String;
  Quote: Integer;
begin
  Result := '';
  if not RegQueryStringValue(HKCU, OldKey, 'UninstallString', Command) then Exit;
  // строка вида: "C:\...\Uninstall Loomagram.exe" /currentuser
  if (Length(Command) > 2) and (Command[1] = '"') then
  begin
    Delete(Command, 1, 1);
    Quote := Pos('"', Command);
    if Quote > 0 then Result := Copy(Command, 1, Quote - 1);
  end
  else
    Result := Command;
  if (Result <> '') and not FileExists(Result) then Result := '';
end;

function OldInstalled: Boolean;
begin
  Result := OldUninstaller <> '';
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Path: String;
  Code: Integer;
begin
  if (CurStep = ssInstall) and WizardIsTaskSelected('removeold') then
  begin
    Path := OldUninstaller;
    if Path <> '' then
      Exec(Path, '/currentuser /S', '', SW_HIDE, ewWaitUntilTerminated, Code);
  end;
end;
