#ifndef AppVersion
  #define AppVersion "0.2.1"
#endif

[Setup]
AppName=ZenCAD
AppVersion={#AppVersion}
AppPublisher=ZenCAD Open Source
AppPublisherURL=https://github.com/alaonx/ZenCAD
AppSupportURL=https://github.com/alaonx/ZenCAD/issues
AppUpdatesURL=https://github.com/alaonx/ZenCAD/releases
DefaultDirName={autopf}\ZenCAD
DefaultGroupName=ZenCAD
OutputDir=..\..\dist
OutputBaseFilename=zencad-{#AppVersion}-windows-x64-setup
SetupIconFile=..\..\assets\app_icon.ico
UninstallDisplayIcon={app}\zencad.exe
Compression=lzma2/max
SolidCompression=yes
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
ChangesAssociations=yes
LicenseFile=..\..\LICENSE

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional icons:"
Name: "context_menu"; Description: "Register Windows right-click menu & 'Open with' for .dwg/.dxf/.zencad & folders"; GroupDescription: "System integration:"
Name: "assoc_dwg"; Description: "Set ZenCAD as default viewer for .dwg files"; GroupDescription: "File associations:"; Flags: unchecked
Name: "assoc_dxf"; Description: "Set ZenCAD as default viewer for .dxf files"; GroupDescription: "File associations:"; Flags: unchecked

[Files]
Source: "..\..\target\x86_64-pc-windows-msvc\release\zencad.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\ZenCAD"; Filename: "{app}\zencad.exe"
Name: "{autodesktop}\ZenCAD"; Filename: "{app}\zencad.exe"; Tasks: desktopicon

[Registry]
; ProgIDs (OpenWithProgids + DefaultIcon + FriendlyTypeName)
Root: HKA; Subkey: "Software\Classes\ZenCAD.dwg"; ValueType: string; ValueName: ""; ValueData: "CAD Drawing (DWG)"; Flags: uninsdeletekey; Tasks: context_menu assoc_dwg
Root: HKA; Subkey: "Software\Classes\ZenCAD.dwg"; ValueType: string; ValueName: "FriendlyTypeName"; ValueData: "CAD Drawing (DWG)"; Tasks: context_menu assoc_dwg
Root: HKA; Subkey: "Software\Classes\ZenCAD.dwg\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu assoc_dwg
Root: HKA; Subkey: "Software\Classes\ZenCAD.dwg\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu assoc_dwg
Root: HKA; Subkey: "Software\Classes\.dwg\OpenWithProgids"; ValueType: string; ValueName: "ZenCAD.dwg"; ValueData: ""; Flags: uninsdeletevalue; Tasks: context_menu assoc_dwg

Root: HKA; Subkey: "Software\Classes\ZenCAD.dxf"; ValueType: string; ValueName: ""; ValueData: "CAD Drawing (DXF)"; Flags: uninsdeletekey; Tasks: context_menu assoc_dxf
Root: HKA; Subkey: "Software\Classes\ZenCAD.dxf"; ValueType: string; ValueName: "FriendlyTypeName"; ValueData: "CAD Drawing (DXF)"; Tasks: context_menu assoc_dxf
Root: HKA; Subkey: "Software\Classes\ZenCAD.dxf\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu assoc_dxf
Root: HKA; Subkey: "Software\Classes\ZenCAD.dxf\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu assoc_dxf
Root: HKA; Subkey: "Software\Classes\.dxf\OpenWithProgids"; ValueType: string; ValueName: "ZenCAD.dxf"; ValueData: ""; Flags: uninsdeletevalue; Tasks: context_menu assoc_dxf

Root: HKA; Subkey: "Software\Classes\ZenCAD.workspace"; ValueType: string; ValueName: ""; ValueData: "ZenCAD Workspace"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\ZenCAD.workspace\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"",0"
Root: HKA; Subkey: "Software\Classes\ZenCAD.workspace\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.zencad\OpenWithProgids"; ValueType: string; ValueName: "ZenCAD.workspace"; ValueData: ""; Flags: uninsdeletevalue

; Windows Explorer context menu & OpenWithList
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.dwg\shell\ZenCAD"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.dwg\shell\ZenCAD"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.dwg\shell\ZenCAD\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu

Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.dxf\shell\ZenCAD"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.dxf\shell\ZenCAD"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.dxf\shell\ZenCAD\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu

Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.zencad\shell\ZenCAD"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.zencad\shell\ZenCAD"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.zencad\shell\ZenCAD\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu

Root: HKA; Subkey: "Software\Classes\Directory\shell\ZenCAD"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开此文件夹图纸"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\Directory\shell\ZenCAD"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\Directory\shell\ZenCAD\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu

Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\ZenCAD"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开此文件夹图纸"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\ZenCAD"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\ZenCAD\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%V"""; Tasks: context_menu

Root: HKA; Subkey: "Software\Classes\Applications\zencad.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "ZenCAD"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\Applications\zencad.exe\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\Applications\zencad.exe\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\.dwg\OpenWithList\zencad.exe"; ValueType: string; ValueName: ""; ValueData: ""; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\.dxf\OpenWithList\zencad.exe"; ValueType: string; ValueName: ""; ValueData: ""; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\.zencad\OpenWithList\zencad.exe"; ValueType: string; ValueName: ""; ValueData: ""; Flags: uninsdeletekey; Tasks: context_menu

[Run]
Filename: "{app}\zencad.exe"; Description: "Launch ZenCAD"; Flags: nowait postinstall skipifsilent
