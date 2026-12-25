#ifndef AppExe
  #define AppExe SourcePath + "..\target\release\TrayBrightness.exe"
#endif
#ifndef AppVersion
  #define AppVersion GetFileProductVersion(AppExe)
#endif
#if AppVersion == "" || AppVersion != GetFileProductVersion(AppExe)
  #error AppVersion must match the TrayBrightness executable
#endif

[Setup]
AppId=TrayBrightness
AppName=TrayBrightness
AppVersion={#AppVersion}
VersionInfoVersion={#AppVersion}
VersionInfoProductVersion={#AppVersion}
AppMutex=Local\TrayBrightness
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\TrayBrightness
DisableProgramGroupPage=yes
UninstallDisplayName=TrayBrightness
UninstallDisplayIcon={app}\TrayBrightness.exe
SetupIconFile=..\assets\sun.ico
OutputDir=..\dist\{#AppVersion}\packages
OutputBaseFilename=TrayBrightness-{#AppVersion}-win-x64-Setup

[Languages]
Name: "zhcn"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"

[Files]
Source: "{#AppExe}"; DestDir: "{app}"; DestName: "TrayBrightness.exe"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\TrayBrightness"; Filename: "{app}\TrayBrightness.exe"

[Code]
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Command: String;
begin
  if CurUninstallStep = usPostUninstall then
    if RegQueryStringValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', 'TrayBrightness', Command) then
      if CompareText(Command, '"' + ExpandConstant('{app}\TrayBrightness.exe') + '"') = 0 then
        RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', 'TrayBrightness');
end;
