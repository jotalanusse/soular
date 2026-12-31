#define Version GetEnv("SOULAR_VERSION")
#ifdef UpgradeSmokeTimeout
#define RestartParameters "--version"
#define RestartMode "logoutput"
#define ShutdownTimeout UpgradeSmokeTimeout
#else
#define RestartParameters ""
#define RestartMode "nowait"
#define ShutdownTimeout 120000
#endif

[Setup]
AppId=com.jotalanusse.soular
AppName=Soular
AppVersion={#Version}
VersionInfoVersion={#Version}
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\Soular
UsePreviousAppDir=yes
DisableDirPage=yes
DisableProgramGroupPage=yes
UninstallDisplayIcon={app}\soular-app.exe
#ifdef UpgradeSmokeTimeout
OutputBaseFilename=upgrade-smoke
Uninstallable=no
Compression=none
#else
OutputBaseFilename=soular
Compression=lzma2
SolidCompression=yes
#endif
WizardStyle=modern
CloseApplications=no
RestartApplications=no

[Files]
Source: "licenses\*"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "soular-app.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\Soular"; Filename: "{app}\soular-app.exe"

[Run]
Filename: "{app}\soular-app.exe"; Description: "Launch Soular"; Flags: nowait postinstall skipifsilent
Filename: "{app}\soular-app.exe"; Parameters: "{#RestartParameters}"; Flags: {#RestartMode} skipifnotsilent; Check: IsUpdate

[Code]
const
  Synchronize = $00100000;
  InvalidParameter = 87;

function OpenProcess(Access: Cardinal; Inherit: LongBool; ProcessId: Cardinal): THandle;
  external 'OpenProcess@kernel32.dll stdcall';
function WaitForSingleObject(Handle: THandle; Milliseconds: Cardinal): Cardinal;
  external 'WaitForSingleObject@kernel32.dll stdcall';
function CloseHandle(Handle: THandle): LongBool;
  external 'CloseHandle@kernel32.dll stdcall';

function IsUpdate: Boolean;
begin
  Result := ExpandConstant('{param:SOULARUPDATE}') <> '';
end;

function InitializeSetup: Boolean;
var
  ProcessId: Integer;
  ProcessHandle: THandle;
begin
  Result := True;
  if not IsUpdate then Exit;
  ProcessId := StrToIntDef(ExpandConstant('{param:SOULARUPDATE}'), 0);
  Result := ProcessId > 0;
  if not Result then Exit;
  ProcessHandle := OpenProcess(Synchronize, False, ProcessId);
  if ProcessHandle = 0 then
    Result := DLLGetLastError = InvalidParameter
  else begin
    Result := WaitForSingleObject(ProcessHandle, {#ShutdownTimeout}) = 0;
    CloseHandle(ProcessHandle);
  end;
end;
