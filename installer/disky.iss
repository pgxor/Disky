; Inno Setup script for the Disky installer (Inno Setup 6.3 or later, including 7).
;
; tools/package.ps1 builds Disky and runs this for you. By hand:
;   ISCC.exe /DAppVersion=0.1.0 installer\disky.iss
;
; The installer is written to dist\Disky-<version>-setup-x64.exe.

#define AppName "Disky"
#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif
#ifndef SourceExe
  #define SourceExe "..\target\release\disky-app.exe"
#endif

[Setup]
; Never change AppId: Windows uses it to recognise upgrades.
AppId={{8E5B2C61-4D7A-4F3B-9C1E-5A2D7B0F4C93}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=Disky contributors
AppPublisherURL=https://github.com/your-name/disky
AppSupportURL=https://github.com/your-name/disky/issues
AppUpdatesURL=https://github.com/your-name/disky/releases
VersionInfoVersion={#AppVersion}
VersionInfoDescription=Disky installer
DefaultDirName={autopf}\Disky
DefaultGroupName=Disky
DisableProgramGroupPage=yes
LicenseFile=..\LICENSE
OutputDir=..\dist
OutputBaseFilename=Disky-{#AppVersion}-setup-x64
SetupIconFile=..\crates\disky-app\assets\disky.ico
UninstallDisplayIcon={app}\Disky.exe
UninstallDisplayName={#AppName}
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
; Disky reads the disk directly, so it is installed for all users, as administrator.
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
CloseApplications=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "explorermenu"; Description: "Add ""Analyze with Disky"" to the right-click menu of folders and drives"; GroupDescription: "Explorer:"

[Registry]
; Folders, the empty space inside a folder, and drives. %V is the folder or
; drive; Disky opens that drive's map at that folder.
Root: HKA; Subkey: "Software\Classes\Directory\shell\Disky"; ValueType: string; ValueName: ""; ValueData: "Analyze with Disky"; Flags: uninsdeletekey; Tasks: explorermenu
Root: HKA; Subkey: "Software\Classes\Directory\shell\Disky"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\Disky.exe,0"; Tasks: explorermenu
Root: HKA; Subkey: "Software\Classes\Directory\shell\Disky\command"; ValueType: string; ValueName: ""; ValueData: """{app}\Disky.exe"" ""%V"""; Tasks: explorermenu
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\Disky"; ValueType: string; ValueName: ""; ValueData: "Analyze with Disky"; Flags: uninsdeletekey; Tasks: explorermenu
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\Disky"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\Disky.exe,0"; Tasks: explorermenu
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\Disky\command"; ValueType: string; ValueName: ""; ValueData: """{app}\Disky.exe"" ""%V"""; Tasks: explorermenu
Root: HKA; Subkey: "Software\Classes\Drive\shell\Disky"; ValueType: string; ValueName: ""; ValueData: "Analyze with Disky"; Flags: uninsdeletekey; Tasks: explorermenu
Root: HKA; Subkey: "Software\Classes\Drive\shell\Disky"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\Disky.exe,0"; Tasks: explorermenu
Root: HKA; Subkey: "Software\Classes\Drive\shell\Disky\command"; ValueType: string; ValueName: ""; ValueData: """{app}\Disky.exe"" ""%V"""; Tasks: explorermenu

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; DestName: "Disky.exe"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\crates\disky-core\rules\WINAPP2-LICENSE.md"; DestDir: "{app}"; DestName: "WINAPP2-LICENSE.txt"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Disky"; Filename: "{app}\Disky.exe"; Comment: "Disk space analyzer and cleaner"
Name: "{autodesktop}\Disky"; Filename: "{app}\Disky.exe"; Tasks: desktopicon

[UninstallDelete]
; Saved scans and the crash log are per user, under %LOCALAPPDATA%\Disky;
; settings and history stay unless the user deletes that folder.
Type: filesandordirs; Name: "{localappdata}\Disky\cache"

[Run]
; shellexec, because Disky.exe asks for administrator rights itself.
Filename: "{app}\Disky.exe"; Description: "{cm:LaunchProgram,Disky}"; Flags: nowait postinstall skipifsilent shellexec
