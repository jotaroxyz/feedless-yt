; Feedless per-user installer (Inno Setup 6).
; build inputs are passed by the release workflow:
;   /DDistDir=<absolute path to staged dist/>
;   /DAppVersion=<version without leading v>
; AppVersion has no default: the version lives in Cargo.toml and the workflow
; derives it there (or from the release tag).
; secrets are embedded in feedless-yt.exe at build time; no config or
; secret files are shipped. {app} is the app-data dir
; (%LOCALAPPDATA%\jotaroxyz\feedless-yt): uninstall removes installed files,
; the complete app-data dir, and the saved Windows credential, while leaving
; the vendor folder (%LOCALAPPDATA%\jotaroxyz) in place.

#ifndef DistDir
  #define DistDir "..\dist"
#endif
#ifndef AppVersion
  #error AppVersion is required: pass /DAppVersion=<version without leading v>
#endif

[Setup]
AppId={{6240905C-58DF-4385-81AF-6B77390B8105}
AppName=FeedlessYT
AppPublisher=jotaroxyz
AppVersion={#AppVersion}
DefaultDirName={localappdata}\jotaroxyz\feedless-yt
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=Output
OutputBaseFilename=FeedlessSetup-{#AppVersion}
Compression=lzma2
SolidCompression=yes
SetupIconFile=..\assets\icon.ico
WizardStyle=modern
UninstallDisplayIcon={app}\feedless-yt.exe
; install dir is fixed (%LOCALAPPDATA%\jotaroxyz\feedless-yt): no
; dir page, the path is shown read-only on the shortcuts page instead.
; shortcuts page is custom [Code]; no [Tasks] page, no program-group page
; the ready memo lists the chosen shortcuts via {code:ShortcutsMemo}
DisableProgramGroupPage=yes
DisableDirPage=yes

[Files]
Source: "{#DistDir}\feedless-yt.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#DistDir}\WebView2Loader.dll"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Feedless"; Filename: "{app}\feedless-yt.exe"; Check: not IsUpdateMode and AddToStart
Name: "{autodesktop}\Feedless"; Filename: "{app}\feedless-yt.exe"; Check: not IsUpdateMode and CreateDesktopShortcut

[Run]
Filename: "{app}\feedless-yt.exe"; Description: "Launch Feedless"; Flags: nowait postinstall skipifsilent unchecked

[UninstallRun]
Filename: "{sys}\cmdkey.exe"; Parameters: "/delete:google-session.feedless-yt"; Flags: runhidden; RunOnceId: "DeleteFeedlessCredentials"

[UninstallDelete]
Type: filesandordirs; Name: "{app}"
Type: filesandordirs; Name: "{localappdata}\jotaroxyz\feedless-yt"

[Code]
var
  StartCheckBox: TNewCheckBox;
  DesktopCheckBox: TNewCheckBox;

procedure InitializeWizard;
var
  Page: TWizardPage;
  PathLabel: TNewStaticText;
begin
  Page := CreateCustomPage(wpWelcome,
    'Additional Shortcuts', 'Where should Setup place Feedless shortcuts?');

  PathLabel := TNewStaticText.Create(Page);
  PathLabel.Top := ScaleY(8);
  PathLabel.Width := Page.SurfaceWidth;
  PathLabel.AutoSize := False;
  PathLabel.WordWrap := True;
  PathLabel.Caption := 'Feedless will be installed to: ' +
    ExpandConstant('{localappdata}\jotaroxyz\feedless-yt');
  PathLabel.Parent := Page.Surface;

  StartCheckBox := TNewCheckBox.Create(Page);
  StartCheckBox.Top := PathLabel.Top + PathLabel.Height + ScaleY(16);
  StartCheckBox.Width := Page.SurfaceWidth;
  StartCheckBox.Height := ScaleY(17);
  StartCheckBox.Caption := '&Add to Start';
  StartCheckBox.Checked := True;
  StartCheckBox.Parent := Page.Surface;

  DesktopCheckBox := TNewCheckBox.Create(Page);
  DesktopCheckBox.Top := StartCheckBox.Top + StartCheckBox.Height + ScaleY(8);
  DesktopCheckBox.Width := Page.SurfaceWidth;
  DesktopCheckBox.Height := ScaleY(17);
  DesktopCheckBox.Caption := 'Create a Desktop &Shortcut';
  DesktopCheckBox.Parent := Page.Surface;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    ForceDirectories(ExpandConstant('{localappdata}\jotaroxyz'));
end;

function IsUpdateMode: Boolean;
begin
  Result := ExpandConstant('{param:FeedlessUpdate|0}') = '1';
end;

function AddToStart: Boolean;
begin
  Result := StartCheckBox.Checked;
end;

function CreateDesktopShortcut: Boolean;
begin
  Result := DesktopCheckBox.Checked;
end;

function ShortcutsMemo(Param: String): String;
var
  NL, S: String;
begin
  NL := #13#10;
  S := 'Destination:' + NL + '    ' + ExpandConstant('{localappdata}\jotaroxyz\feedless-yt');
  if AddToStart then
    S := S + NL + 'Add to Start';
  if CreateDesktopShortcut then
    S := S + NL + 'Create a Desktop Shortcut';
  Result := S;
end;
