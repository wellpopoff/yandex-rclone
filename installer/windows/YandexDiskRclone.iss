; Inno Setup — сборка установщика Яндекс.Диск (rclone) для Windows.
;
; Устанавливается per-user (без прав администратора): в
; %LOCALAPPDATA%\Programs\yandex-rclone. Конфигурация и авторизация
; выполняются мастером YandexDiskConfigurator.exe после копирования файлов.

#define MyAppName "Яндекс.Диск (rclone)"
#define MyAppVersion "2.0.11"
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
Source: "..\dist\YandexDiskConfigurator.exe"; DestDir: "{app}"
Source: "..\..\python\installer\VERSION"; DestDir: "{app}"
Source: "..\windows\icons\*.png"; DestDir: "{app}\icons"
Source: "..\windows\icons\*.ico"; DestDir: "{app}\icons"
Source: "..\..\python\installer\share\icons\*.svg"; DestDir: "{app}\share\icons"
Source: "..\windows\icons\*.png"; DestDir: "{app}\share\icons"

[Icons]
Name: "{group}\Яндекс.Диск — настройки"; Filename: "{app}\{#MyConfigurator}"; Parameters: "--payload ""{app}"" --prefix ""{app}"""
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
