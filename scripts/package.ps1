# Builds the release exe and the installer: dist\snowdrift-setup-<version>.exe
# Needs Inno Setup 6 (winget install JRSoftware.InnoSetup).
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"' |
    Select-Object -First 1).Matches[0].Groups[1].Value

cargo build --release --locked
if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
# snowdrift.exe is a GUI-subsystem app, so `&` would not wait for it to exit.
Remove-Item target\release\snowdrift.ico -ErrorAction SilentlyContinue
Start-Process -FilePath .\target\release\snowdrift.exe `
    -ArgumentList '--write-icon', 'target\release\snowdrift.ico' -Wait -NoNewWindow
if (-not (Test-Path target\release\snowdrift.ico)) { throw 'icon was not written' }

$iscc = @(
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
    "$env:ProgramFiles\Inno Setup 6\ISCC.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup 6 not found (winget install JRSoftware.InnoSetup)' }

& $iscc /Qp "/DAppVersion=$version" installer\snowdrift.iss
if ($LASTEXITCODE -ne 0) { throw 'ISCC failed' }
Write-Host "Built dist\snowdrift-setup-$version.exe"
