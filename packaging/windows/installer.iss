#ifndef AppVersion
  #define AppVersion "1.0.1"
#endif

[Setup]
AppId={{9A3E5D12-4C71-4B8E-91D4-2F6C8B0E5A10}
AppName=ZenCAD
AppVersion={#AppVersion}
AppPublisher=ZenCAD Open Source
AppPublisherURL=https://github.com/alaonx/ZenCAD
AppSupportURL=https://github.com/alaonx/ZenCAD/issues
AppUpdatesURL=https://github.com/alaonx/ZenCAD/releases
DefaultDirName={autopf}\ZenCAD
DefaultGroupName=ZenCAD
AllowNoIcons=yes
OutputDir=..\..\dist
OutputBaseFilename=zencad-{#AppVersion}-windows-x64-setup
SetupIconFile=..\..\assets\app_icon.ico
UninstallDisplayIcon={app}\zencad.exe
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
ChangesAssociations=yes
LicenseFile=..\..\LICENSE

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional icons:"
Name: "context_menu"; Description: "Register Windows right-click menu & 'Open with' for 2D/3D CAD formats"; GroupDescription: "System integration:"
Name: "assoc_zencad"; Description: "Set ZenCAD as default application for .zencad project files"; GroupDescription: "File associations:"

[Files]
Source: "..\..\target\x86_64-pc-windows-msvc\release\zencad.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\native\occt-kernel\build\zencad_occt.dll"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\native\occt-kernel\LICENSE.LGPL-2.1"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist

[Icons]
Name: "{group}\ZenCAD"; Filename: "{app}\zencad.exe"
Name: "{autodesktop}\ZenCAD"; Filename: "{app}\zencad.exe"; Tasks: desktopicon

[Registry]
; Default association for .zencad project files
Root: HKA; Subkey: "Software\Classes\.zencad"; ValueType: string; ValueName: ""; ValueData: "ZenCAD.zencad"; Flags: uninsdeletevalue; Tasks: assoc_zencad

; ProgIDs, OpenWithProgids, OpenWithList and Explorer context menu (13 formats)
; 1. .zencad
Root: HKA; Subkey: "Software\Classes\ZenCAD.zencad"; ValueType: string; ValueName: ""; ValueData: "ZenCAD 2D/3D Project"; Flags: uninsdeletekey; Tasks: context_menu assoc_zencad
Root: HKA; Subkey: "Software\Classes\ZenCAD.zencad"; ValueType: string; ValueName: "FriendlyTypeName"; ValueData: "ZenCAD 2D/3D Project"; Tasks: context_menu assoc_zencad
Root: HKA; Subkey: "Software\Classes\ZenCAD.zencad\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu assoc_zencad
Root: HKA; Subkey: "Software\Classes\ZenCAD.zencad\shell\open"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Tasks: context_menu assoc_zencad
Root: HKA; Subkey: "Software\Classes\ZenCAD.zencad\shell\open"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu assoc_zencad
Root: HKA; Subkey: "Software\Classes\ZenCAD.zencad\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu assoc_zencad
Root: HKA; Subkey: "Software\Classes\.zencad\OpenWithProgids"; ValueType: string; ValueName: "ZenCAD.zencad"; ValueData: ""; Flags: uninsdeletevalue; Tasks: context_menu assoc_zencad
Root: HKA; Subkey: "Software\Classes\.zencad\OpenWithList\zencad.exe"; ValueType: string; ValueName: ""; ValueData: ""; Flags: uninsdeletekey; Tasks: context_menu assoc_zencad
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.zencad\shell\ZenCAD"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.zencad\shell\ZenCAD"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.zencad\shell\ZenCAD\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu

; 2. .dwg
Root: HKA; Subkey: "Software\Classes\ZenCAD.dwg"; ValueType: string; ValueName: ""; ValueData: "CAD Drawing (DWG)"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.dwg"; ValueType: string; ValueName: "FriendlyTypeName"; ValueData: "CAD Drawing (DWG)"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.dwg\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.dwg\shell\open"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.dwg\shell\open"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.dwg\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\.dwg\OpenWithProgids"; ValueType: string; ValueName: "ZenCAD.dwg"; ValueData: ""; Flags: uninsdeletevalue; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\.dwg\OpenWithList\zencad.exe"; ValueType: string; ValueName: ""; ValueData: ""; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.dwg\shell\ZenCAD"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.dwg\shell\ZenCAD"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.dwg\shell\ZenCAD\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu

; 3. .dxf
Root: HKA; Subkey: "Software\Classes\ZenCAD.dxf"; ValueType: string; ValueName: ""; ValueData: "CAD Drawing (DXF)"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.dxf"; ValueType: string; ValueName: "FriendlyTypeName"; ValueData: "CAD Drawing (DXF)"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.dxf\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.dxf\shell\open"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.dxf\shell\open"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.dxf\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\.dxf\OpenWithProgids"; ValueType: string; ValueName: "ZenCAD.dxf"; ValueData: ""; Flags: uninsdeletevalue; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\.dxf\OpenWithList\zencad.exe"; ValueType: string; ValueName: ""; ValueData: ""; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.dxf\shell\ZenCAD"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.dxf\shell\ZenCAD"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.dxf\shell\ZenCAD\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu

; 4. .step
Root: HKA; Subkey: "Software\Classes\ZenCAD.step"; ValueType: string; ValueName: ""; ValueData: "STEP 3D CAD Model"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.step"; ValueType: string; ValueName: "FriendlyTypeName"; ValueData: "STEP 3D CAD Model"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.step\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.step\shell\open"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.step\shell\open"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.step\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\.step\OpenWithProgids"; ValueType: string; ValueName: "ZenCAD.step"; ValueData: ""; Flags: uninsdeletevalue; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\.step\OpenWithList\zencad.exe"; ValueType: string; ValueName: ""; ValueData: ""; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.step\shell\ZenCAD"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.step\shell\ZenCAD"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.step\shell\ZenCAD\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu

; 5. .stp
Root: HKA; Subkey: "Software\Classes\ZenCAD.stp"; ValueType: string; ValueName: ""; ValueData: "STEP 3D CAD Model"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.stp"; ValueType: string; ValueName: "FriendlyTypeName"; ValueData: "STEP 3D CAD Model"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.stp\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.stp\shell\open"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.stp\shell\open"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.stp\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\.stp\OpenWithProgids"; ValueType: string; ValueName: "ZenCAD.stp"; ValueData: ""; Flags: uninsdeletevalue; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\.stp\OpenWithList\zencad.exe"; ValueType: string; ValueName: ""; ValueData: ""; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.stp\shell\ZenCAD"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.stp\shell\ZenCAD"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.stp\shell\ZenCAD\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu

; 6. .igs
Root: HKA; Subkey: "Software\Classes\ZenCAD.igs"; ValueType: string; ValueName: ""; ValueData: "IGES 3D CAD Model"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.igs"; ValueType: string; ValueName: "FriendlyTypeName"; ValueData: "IGES 3D CAD Model"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.igs\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.igs\shell\open"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.igs\shell\open"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.igs\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\.igs\OpenWithProgids"; ValueType: string; ValueName: "ZenCAD.igs"; ValueData: ""; Flags: uninsdeletevalue; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\.igs\OpenWithList\zencad.exe"; ValueType: string; ValueName: ""; ValueData: ""; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.igs\shell\ZenCAD"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.igs\shell\ZenCAD"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.igs\shell\ZenCAD\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu

; 7. .iges
Root: HKA; Subkey: "Software\Classes\ZenCAD.iges"; ValueType: string; ValueName: ""; ValueData: "IGES 3D CAD Model"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.iges"; ValueType: string; ValueName: "FriendlyTypeName"; ValueData: "IGES 3D CAD Model"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.iges\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.iges\shell\open"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.iges\shell\open"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.iges\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\.iges\OpenWithProgids"; ValueType: string; ValueName: "ZenCAD.iges"; ValueData: ""; Flags: uninsdeletevalue; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\.iges\OpenWithList\zencad.exe"; ValueType: string; ValueName: ""; ValueData: ""; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.iges\shell\ZenCAD"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.iges\shell\ZenCAD"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.iges\shell\ZenCAD\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu

; 8. .stl
Root: HKA; Subkey: "Software\Classes\ZenCAD.stl"; ValueType: string; ValueName: ""; ValueData: "STL 3D Mesh"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.stl"; ValueType: string; ValueName: "FriendlyTypeName"; ValueData: "STL 3D Mesh"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.stl\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.stl\shell\open"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.stl\shell\open"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.stl\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\.stl\OpenWithProgids"; ValueType: string; ValueName: "ZenCAD.stl"; ValueData: ""; Flags: uninsdeletevalue; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\.stl\OpenWithList\zencad.exe"; ValueType: string; ValueName: ""; ValueData: ""; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.stl\shell\ZenCAD"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.stl\shell\ZenCAD"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.stl\shell\ZenCAD\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu

; 9. .obj
Root: HKA; Subkey: "Software\Classes\ZenCAD.obj"; ValueType: string; ValueName: ""; ValueData: "OBJ 3D Mesh"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.obj"; ValueType: string; ValueName: "FriendlyTypeName"; ValueData: "OBJ 3D Mesh"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.obj\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.obj\shell\open"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.obj\shell\open"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.obj\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\.obj\OpenWithProgids"; ValueType: string; ValueName: "ZenCAD.obj"; ValueData: ""; Flags: uninsdeletevalue; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\.obj\OpenWithList\zencad.exe"; ValueType: string; ValueName: ""; ValueData: ""; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.obj\shell\ZenCAD"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.obj\shell\ZenCAD"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.obj\shell\ZenCAD\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu

; 10. .3mf
Root: HKA; Subkey: "Software\Classes\ZenCAD.3mf"; ValueType: string; ValueName: ""; ValueData: "3MF 3D Model"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.3mf"; ValueType: string; ValueName: "FriendlyTypeName"; ValueData: "3MF 3D Model"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.3mf\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.3mf\shell\open"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.3mf\shell\open"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.3mf\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\.3mf\OpenWithProgids"; ValueType: string; ValueName: "ZenCAD.3mf"; ValueData: ""; Flags: uninsdeletevalue; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\.3mf\OpenWithList\zencad.exe"; ValueType: string; ValueName: ""; ValueData: ""; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.3mf\shell\ZenCAD"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.3mf\shell\ZenCAD"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.3mf\shell\ZenCAD\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu

; 11. .glb
Root: HKA; Subkey: "Software\Classes\ZenCAD.glb"; ValueType: string; ValueName: ""; ValueData: "glTF Binary 3D Model"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.glb"; ValueType: string; ValueName: "FriendlyTypeName"; ValueData: "glTF Binary 3D Model"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.glb\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.glb\shell\open"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.glb\shell\open"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.glb\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\.glb\OpenWithProgids"; ValueType: string; ValueName: "ZenCAD.glb"; ValueData: ""; Flags: uninsdeletevalue; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\.glb\OpenWithList\zencad.exe"; ValueType: string; ValueName: ""; ValueData: ""; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.glb\shell\ZenCAD"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.glb\shell\ZenCAD"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.glb\shell\ZenCAD\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu

; 12. .gltf
Root: HKA; Subkey: "Software\Classes\ZenCAD.gltf"; ValueType: string; ValueName: ""; ValueData: "glTF 3D Model"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.gltf"; ValueType: string; ValueName: "FriendlyTypeName"; ValueData: "glTF 3D Model"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.gltf\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.gltf\shell\open"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.gltf\shell\open"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.gltf\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\.gltf\OpenWithProgids"; ValueType: string; ValueName: "ZenCAD.gltf"; ValueData: ""; Flags: uninsdeletevalue; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\.gltf\OpenWithList\zencad.exe"; ValueType: string; ValueName: ""; ValueData: ""; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.gltf\shell\ZenCAD"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.gltf\shell\ZenCAD"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.gltf\shell\ZenCAD\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu

; 13. .ply
Root: HKA; Subkey: "Software\Classes\ZenCAD.ply"; ValueType: string; ValueName: ""; ValueData: "PLY 3D Model"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.ply"; ValueType: string; ValueName: "FriendlyTypeName"; ValueData: "PLY 3D Model"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.ply\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.ply\shell\open"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.ply\shell\open"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\ZenCAD.ply\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\.ply\OpenWithProgids"; ValueType: string; ValueName: "ZenCAD.ply"; ValueData: ""; Flags: uninsdeletevalue; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\.ply\OpenWithList\zencad.exe"; ValueType: string; ValueName: ""; ValueData: ""; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.ply\shell\ZenCAD"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Flags: uninsdeletekey; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.ply\shell\ZenCAD"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\.ply\shell\ZenCAD\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu

; Applications\zencad.exe registration & SupportedTypes
Root: HKA; Subkey: "Software\Classes\Applications\zencad.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "ZenCAD"; Flags: uninsdeletekey; Tasks: context_menu assoc_zencad
Root: HKA; Subkey: "Software\Classes\Applications\zencad.exe\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu assoc_zencad
Root: HKA; Subkey: "Software\Classes\Applications\zencad.exe\shell\open"; ValueType: string; ValueName: ""; ValueData: "用 ZenCAD 打开"; Tasks: context_menu assoc_zencad
Root: HKA; Subkey: "Software\Classes\Applications\zencad.exe\shell\open"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\zencad.exe"",0"; Tasks: context_menu assoc_zencad
Root: HKA; Subkey: "Software\Classes\Applications\zencad.exe\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zencad.exe"" ""%1"""; Tasks: context_menu assoc_zencad
Root: HKA; Subkey: "Software\Classes\Applications\zencad.exe\SupportedTypes"; ValueType: string; ValueName: ".zencad"; ValueData: ""; Tasks: context_menu assoc_zencad
Root: HKA; Subkey: "Software\Classes\Applications\zencad.exe\SupportedTypes"; ValueType: string; ValueName: ".dwg"; ValueData: ""; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\Applications\zencad.exe\SupportedTypes"; ValueType: string; ValueName: ".dxf"; ValueData: ""; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\Applications\zencad.exe\SupportedTypes"; ValueType: string; ValueName: ".step"; ValueData: ""; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\Applications\zencad.exe\SupportedTypes"; ValueType: string; ValueName: ".stp"; ValueData: ""; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\Applications\zencad.exe\SupportedTypes"; ValueType: string; ValueName: ".igs"; ValueData: ""; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\Applications\zencad.exe\SupportedTypes"; ValueType: string; ValueName: ".iges"; ValueData: ""; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\Applications\zencad.exe\SupportedTypes"; ValueType: string; ValueName: ".stl"; ValueData: ""; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\Applications\zencad.exe\SupportedTypes"; ValueType: string; ValueName: ".obj"; ValueData: ""; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\Applications\zencad.exe\SupportedTypes"; ValueType: string; ValueName: ".3mf"; ValueData: ""; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\Applications\zencad.exe\SupportedTypes"; ValueType: string; ValueName: ".glb"; ValueData: ""; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\Applications\zencad.exe\SupportedTypes"; ValueType: string; ValueName: ".gltf"; ValueData: ""; Tasks: context_menu
Root: HKA; Subkey: "Software\Classes\Applications\zencad.exe\SupportedTypes"; ValueType: string; ValueName: ".ply"; ValueData: ""; Tasks: context_menu

[UninstallRun]
Filename: "{app}\zencad.exe"; Parameters: "--unregister-context-menu --silent"; Flags: runhidden; RunOnceId: "UnregisterZenCADContextMenu"

[Run]
Filename: "{app}\zencad.exe"; Description: "Launch ZenCAD"; Flags: nowait postinstall skipifsilent
