; Feedless per-user installer (Inno Setup 6).
; build inputs are passed by the release workflow:
;   /DDistDir=<absolute path to staged dist/>
;   /DAppVersion=<version without leading v>
; secrets are embedded in feedless-yt.exe at build time; no config or
; secret files are shipped.

#ifndef DistDir
  #define DistDir "..\dist"
#endif
#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif

[Setup]
AppId={{6240905C-58DF-4385-81AF-6B77390B8105}
AppName=Feedless
AppPublisher=Feedless
AppVersion={#AppVersion}
DefaultDirName={localappdata}\Programs\Feedless
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=Output
OutputBaseFilename=FeedlessSetup-{#AppVersion}
Compression=lzma2
SolidCompression=yes
SetupIconFile=..\assets\icon.ico
WizardStyle=modern

[Files]
Source: "{#DistDir}\feedless-yt.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#DistDir}\WebView2Loader.dll"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Feedless"; Filename: "{app}\feedless-yt.exe"
Name: "{autodesktop}\Feedless"; Filename: "{app}\feedless-yt.exe"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional icons:"; Flags: unchecked

[Run]
Filename: "{app}\feedless-yt.exe"; Description: "Launch Feedless"; Flags: nowait postinstall skipifsilent unchecked
