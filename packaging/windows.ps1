$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if ($env:SOULAR_VERSION -notmatch '^\d+\.\d+\.\d+$') {
    throw 'Set SOULAR_VERSION to a three-part version before packaging.'
}
if (!$IsWindows -or [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne 'X64' -or
    $env:SOULAR_TARGET -cne 'x86_64-pc-windows-msvc') {
    throw 'Native Windows x64 target required.'
}
if ($env:SOULAR_PACKAGE -cne "soular-windows-x64-$env:SOULAR_VERSION.exe") { throw 'Invalid installer name.' }
if ((Test-Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\com.jotalanusse.soular_is1') -or
    (Test-Path -LiteralPath (Join-Path ([Environment]::GetFolderPath('Programs')) 'Soular.lnk'))) {
    throw 'Test the installer in a Windows profile without an existing Soular installation.'
}

function Save-VerifiedFile([string]$Uri, [string]$Path, [string]$Digest) {
    Invoke-WebRequest -Uri $Uri -OutFile $Path
    if ((Get-FileHash $Path -Algorithm SHA256).Hash -ne $Digest) {
        throw "Checksum mismatch for $Uri."
    }
}

function Start-CheckedProcess(
    [string]$File,
    [string[]]$Arguments,
    [string]$OutputPath,
    [int]$ExpectedExitCode = 0,
    [int]$TimeoutSeconds = 0,
    [switch]$PassThru
) {
    $redirect = @{}
    if ($OutputPath) { $redirect.RedirectStandardOutput = $OutputPath }
    $process = Start-Process -FilePath $File -ArgumentList $Arguments -NoNewWindow -PassThru -Wait:(!$TimeoutSeconds) @redirect
    if ($TimeoutSeconds -and !$process.WaitForExit($TimeoutSeconds * 1000)) {
        $process.Kill($true)
        throw "$File timed out."
    }
    if ($process.ExitCode -ne $ExpectedExitCode) {
        throw "$File returned exit code $($process.ExitCode), expected $ExpectedExitCode."
    }
    if ($PassThru) { return $process }
    $process.Dispose()
}

function Test-InstallerUpgrade([string]$Directory, [string[]]$SetupArguments, [string]$Application, [int]$ExitedProcessId) {
    $shutdownTimeoutMs = 1000
    & "$Directory\Inno\ISCC.exe" /Qp "/O$Directory" "/DUpgradeSmokeTimeout=$shutdownTimeoutMs" "$Directory\windows.iss"
    if ($LASTEXITCODE) { throw 'Compiling the upgrade test installer failed.' }
    $setup = Join-Path $Directory 'upgrade-smoke.exe'
    $log = Join-Path $Directory 'upgrade.log'
    $expected = (Get-FileHash $Application).Hash
    [IO.File]::WriteAllText($Application, 'previous version')
    $previous = (Get-FileHash $Application).Hash

    $blocked = $SetupArguments + "/SOULARUPDATE=$PID"
    $wait = [Diagnostics.Stopwatch]::StartNew()
    Start-CheckedProcess $setup $blocked -ExpectedExitCode 1 -TimeoutSeconds 30
    if ($wait.ElapsedMilliseconds -lt $shutdownTimeoutMs) { throw 'Setup did not wait for the running application.' }
    if ((Get-FileHash $Application).Hash -ne $previous) { throw 'Setup replaced the application before shutdown.' }

    $update = $SetupArguments + @("/SOULARUPDATE=$ExitedProcessId", "/LOG=`"$log`"")
    Start-CheckedProcess $setup $update -TimeoutSeconds 120
    if ((Get-FileHash $Application).Hash -ne $expected) { throw 'The update did not restore the packaged executable.' }
    $version = [regex]::Escape("Soular $env:SOULAR_VERSION")
    if ([IO.File]::ReadAllText($log) -notmatch "(?m)Output:\r?\n[^\r\n]*$version\r?$") {
        throw 'Setup did not restart the updated executable with the expected version.'
    }
}

$work = [IO.Directory]::CreateTempSubdirectory('soular-').FullName
try {
    $compiler = Join-Path $work 'inno.exe'
    Save-VerifiedFile 'https://github.com/jrsoftware/issrc/releases/download/is-6_7_4/innosetup-6.7.4.exe' `
        $compiler 'a549929319f9120716677c685535ca4671e4b937b5fdc87e2585f32d8eb30e8c'
    $silent = @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/SP-')
    Start-CheckedProcess $compiler ($silent + @('/CURRENTUSER', '/NOICONS', "/DIR=`"$work\Inno`""))
    Copy-Item "$PSScriptRoot\windows.iss", 'target\release\soular-app.exe' -Destination $work
    $notices = @('LICENSE', 'NOTICE', 'crates\app\assets\fonts\OFL.txt', 'crates\app\assets\LICENSE-LUCIDE')
    $licenses = New-Item -ItemType Directory -Path (Join-Path $work 'licenses')
    Copy-Item $notices -Destination $licenses.FullName
    & "$work\Inno\ISCC.exe" /Qp "/O$work" "$work\windows.iss"
    if ($LASTEXITCODE) { throw 'Compiling setup failed.' }
    $installer = Join-Path $work 'soular.exe'
    $installed = Join-Path $work 'smoke'
    $installArguments = $silent + @('/NOICONS', "/DIR=`"$installed`"")
    Start-CheckedProcess $installer $installArguments
    $application = Join-Path $installed 'soular-app.exe'
    $uninstaller = Join-Path $installed 'unins000.exe'
    if ((Get-FileHash $application).Hash -ne (Get-FileHash 'target\release\soular-app.exe').Hash) {
        throw 'Installed application differs from the release build.'
    }
    foreach ($notice in $notices) {
        $copy = Join-Path $installed 'licenses' (Split-Path $notice -Leaf)
        if ((Get-FileHash $copy).Hash -ne (Get-FileHash $notice).Hash) { throw "Installed notice mismatch for $notice." }
    }
    $versionFile = Join-Path $work 'version.txt'
    $previous = Start-CheckedProcess $application @('--version') $versionFile -PassThru
    try {
        if ([IO.File]::ReadAllText($versionFile).Trim() -cne "Soular $env:SOULAR_VERSION") {
            throw 'Installed version mismatch.'
        }
        Test-InstallerUpgrade $work $installArguments $application $previous.Id
    } finally {
        $previous.Dispose()
        Start-CheckedProcess $uninstaller $silent
    }
    if (Test-Path -LiteralPath $application) { throw 'Uninstall left the application in place.' }
    New-Item -ItemType Directory -Path dist -Force | Out-Null
    Move-Item $installer (Join-Path dist $env:SOULAR_PACKAGE) -Force
} finally {
    Remove-Item $work -Recurse -Force
}
