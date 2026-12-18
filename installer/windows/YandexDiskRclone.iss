; Inno Setup — сборка установщика Яндекс.Диск (rclone) для Windows.
;
; Устанавливается per-user (без прав администратора): в
; %LOCALAPPDATA%\Programs\yandex-rclone. Конфигурация и авторизация
; выполняются мастером YandexDiskConfigurator.exe после копирования файлов.
; Из трея YandexDiskConfigurator.exe --panel открывает панель управления.

#define MyAppName "Яндекс.Диск (rclone)"
#ifndef MyAppVersion
#define MyAppVersion "2.1.3"
#endif
#define MyAppPublisher "yandex-rclone"
#define MyAppTrayExe "yandex-rclone-tray.exe"
#define MyConfigurator "YandexDiskConfigurator.exe"

[Setup]
AppId={{B7E4F1A2-9C3D-4E8A-B5D6-1F0E7A2C9B4D}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
DefaultDirName={localappdata}\Programs\yandex-rclone
DefaultGroupName=Яндекс.Диск
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=..\dist
OutputBaseFilename=YandexDiskRclone-Setup-{#MyAppVersion}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesInstallIn64BitMode=x64compatible
UninstallDisplayIcon={app}\{#MyAppTrayExe}
SetupIconFile=icons\yd-idle.ico

[Languages]
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"

[Tasks]
Name: "desktopicon"; Description: "Ярлык на рабочем столе"; GroupDescription: "Дополнительно:"

[Files]
Source: "..\dist\rclone.exe"; DestDir: "{app}"
Source: "..\dist\yandex-rclone-sync.exe"; DestDir: "{app}"
Source: "..\dist\yandex-rclone-tray.exe"; DestDir: "{app}"
Source: "..\dist\yandex-rclone-control.exe"; DestDir: "{app}"
Source: "..\dist\yandex-rclone-link.exe"; DestDir: "{app}"
Source: "..\dist\yandex-rclone-menu.exe"; DestDir: "{app}"
Source: "..\dist\yandex-rclone-setup-oauth.exe"; DestDir: "{app}"
Source: "..\dist\yandex-rclone-setup-webdav.exe"; DestDir: "{app}"
Source: "..\dist\yandex-rclone-installer.exe"; DestDir: "{app}"
Source: "..\dist\YandexDiskConfigurator.exe"; DestDir: "{app}"
Source: "..\..\python\installer\VERSION"; DestDir: "{app}"
Source: "icons\*.png"; DestDir: "{app}\icons"
Source: "icons\*.ico"; DestDir: "{app}\icons"

[Icons]
Name: "{group}\Яндекс.Диск — панель"; Filename: "{app}\{#MyConfigurator}"; Parameters: "--panel"
Name: "{group}\Яндекс.Диск — настройки"; Filename: "{app}\{#MyConfigurator}"; Parameters: "--panel --tab settings"
Name: "{group}\Яндекс.Диск"; Filename: "{app}\{#MyAppTrayExe}"
Name: "{group}\{cm:UninstallProgram,{#MyAppName}}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\Яндекс.Диск"; Filename: "{app}\{#MyAppTrayExe}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#MyConfigurator}"; Parameters: "--payload ""{app}"" --prefix ""{app}"""; \
    Description: "Настроить подключение и папки синхронизации"; \
    Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{app}\yandex-rclone-control.exe"; Parameters: "stop"; Flags: runhidden; RunOnceId: "StopService"
Filename: "{app}\yandex-rclone-control.exe"; Parameters: "autostart off"; Flags: runhidden; RunOnceId: "DisableAutostart"
Filename: "{app}\yandex-rclone-control.exe"; Parameters: "link-menu off"; Flags: runhidden; RunOnceId: "RemoveContextMenu"
Filename: "{sys}\taskkill.exe"; Parameters: "/F /IM yandex-rclone-sync.exe"; Flags: runhidden; RunOnceId: "KillSync"
Filename: "{sys}\taskkill.exe"; Parameters: "/F /IM yandex-rclone-tray.exe"; Flags: runhidden; RunOnceId: "KillTray"
Filename: "{sys}\taskkill.exe"; Parameters: "/F /IM YandexDiskConfigurator.exe"; Flags: runhidden; RunOnceId: "KillConfigurator"

[Registry]
; Автозапуск индикатора в трее (демон синхронизации снимает control autostart off выше).
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; \
    ValueType: none; ValueName: "Яндекс.Диск (индикатор)"; Flags: dontcreatekey uninsdeletevalue

[UninstallDelete]
Type: filesandordirs; Name: "{app}\icons"

[Code]
// Перед копированием файлов останавливаем работающие процессы прошлой версии:
// занятый exe нельзя перезаписать (os error 32).
procedure StopOldProcesses();
var
  ResultCode: Integer;
begin
  if FileExists(ExpandConstant('{app}\yandex-rclone-control.exe')) then
    Exec(ExpandConstant('{app}\yandex-rclone-control.exe'), 'stop', '',
         SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM yandex-rclone-sync.exe', '',
       SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM yandex-rclone-tray.exe', '',
       SW_HIDE, ewWaitUntilTerminated, ResultCode);
  // Старый мастер или панель могли остаться открытыми.
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM YandexDiskConfigurator.exe', '',
       SW_HIDE, ewWaitUntilTerminated, ResultCode);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  StopOldProcesses();
  Result := '';
end;
