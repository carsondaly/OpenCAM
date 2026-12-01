#define AppVersion ReadIni(SourcePath + "Cargo.toml", "package", "version", "")
#if AppVersion == ""
  #error OpenCAM version is missing from Cargo.toml
#endif

[Setup]
AppId=OpenCAM
AppName=OpenCAM
AppVersion={#AppVersion}
DefaultDirName={localappdata}\Programs\OpenCAM
DefaultGroupName=OpenCAM
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
LicenseFile=LICENSE
OutputDir=dist
OutputBaseFilename=OpenCAM-{#AppVersion}-Windows-x64-Setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
SetupIconFile=assets\opencam.ico
UninstallDisplayIcon={app}\opencam.exe

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked

[Files]
Source: "target\release\opencam.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "Test Files\*.step"; DestDir: "{userdocs}\OpenCAM Test Files"; Flags: onlyifdoesntexist uninsneveruninstall

[Icons]
Name: "{autoprograms}\OpenCAM"; Filename: "{app}\opencam.exe"
Name: "{autodesktop}\OpenCAM"; Filename: "{app}\opencam.exe"; Tasks: desktopicon

[UninstallDelete]
Type: files; Name: "{app}\opencam-updates.txt"

[Code]
var
  LaunchCheck: TNewCheckBox;
  UpdateCheck: TNewCheckBox;

function FinishedOption(const Caption: String): TNewCheckBox;
begin
  Result := TNewCheckBox.Create(WizardForm);
  Result.Parent := WizardForm.FinishedLabel.Parent;
  Result.Left := WizardForm.FinishedLabel.Left;
  Result.Width := WizardForm.FinishedLabel.Width;
  Result.Height := ScaleY(22);
  Result.Caption := Caption;
  Result.Checked := True;
end;

procedure InitializeWizard;
begin
  LaunchCheck := FinishedOption('Launch OpenCAM');
  UpdateCheck := FinishedOption('Automatically check for updates on startup');
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  if CurPageID = wpFinished then begin
    LaunchCheck.Top := WizardForm.FinishedLabel.Top + WizardForm.FinishedLabel.Height + ScaleY(10);
    UpdateCheck.Top := LaunchCheck.Top + LaunchCheck.Height;
  end;
end;

function SaveUpdatePreference: Boolean;
var
  Value: String;
begin
  if UpdateCheck.Checked then Value := '1' else Value := '0';
  Result := SaveStringToFile(ExpandConstant('{app}\opencam-updates.txt'), Value, False);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and WizardSilent then
    if not SaveUpdatePreference then
      RaiseException('Could not save the OpenCAM update setting.');
end;

function NextButtonClick(CurPageID: Integer): Boolean;
var
  ResultCode: Integer;
begin
  Result := True;
  if (CurPageID = wpFinished) and not WizardSilent then begin
    Result := SaveUpdatePreference;
    if not Result then begin
      MsgBox('Could not save the OpenCAM update setting.', mbError, MB_OK);
      Exit;
    end;
    if LaunchCheck.Checked then
      if not ExecAsOriginalUser(ExpandConstant('{app}\opencam.exe'), '',
        ExpandConstant('{app}'), SW_SHOWNORMAL, ewNoWait, ResultCode) then
        MsgBox('Setup could not launch OpenCAM. You can open it from the Start menu.', mbError, MB_OK);
  end;
end;
