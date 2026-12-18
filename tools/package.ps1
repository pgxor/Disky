# Builds a release of Disky into dist\:
#   Disky-<version>-windows-x64-portable.zip   Disky.exe and licences, no install needed
#   Disky-<version>-setup-x64.exe              the installer, if Inno Setup is installed
#   SHA256SUMS.txt                             checksums of both
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\package.ps1 [-SkipBuild]
#
# Close Disky first: a running Disky.exe can't be replaced by the build.
#
# Code signing (optional): set DISKY_SIGN_CERT to a .pfx file and
# DISKY_SIGN_PASSWORD to its password, and Disky.exe and the installer are
# signed with signtool and timestamped. Without them nothing is signed.

param([switch]$SkipBuild)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$version = (Select-String -Path "Cargo.toml" -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
Write-Host "Packaging Disky $version"

if (-not $SkipBuild) {
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        $env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
    }
    cargo build --release -p disky-app
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
}
$exe = Join-Path $root "target\release\disky-app.exe"
if (-not (Test-Path $exe)) { throw "$exe not found" }

# The C runtime must be linked in (.cargo\config.toml), or Disky won't start
# on PCs without the Visual C++ Redistributable.
$bytes = [System.IO.File]::ReadAllBytes($exe)
$text = [System.Text.Encoding]::ASCII.GetString($bytes)
if ($text -match "(?i)vcruntime140") { throw "disky-app.exe needs VCRUNTIME140.dll: build with the static C runtime" }

function Sign-File([string]$file) {
    if (-not $env:DISKY_SIGN_CERT) { return }
    $signtool = Get-Command signtool.exe -ErrorAction SilentlyContinue | ForEach-Object { $_.Source }
    if (-not $signtool) {
        $signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" -ErrorAction SilentlyContinue |
            Sort-Object FullName -Descending | Select-Object -First 1 -ExpandProperty FullName
    }
    if (-not $signtool) { throw "DISKY_SIGN_CERT is set but signtool.exe wasn't found (Windows SDK)" }
    & $signtool sign /fd SHA256 /td SHA256 /tr "http://timestamp.digicert.com" /f $env:DISKY_SIGN_CERT /p $env:DISKY_SIGN_PASSWORD /d "Disky" $file
    if ($LASTEXITCODE -ne 0) { throw "Signing $file failed" }
    Write-Host "Signed: $file"
}

$dist = Join-Path $root "dist"
New-Item -ItemType Directory -Force $dist | Out-Null
$name = "Disky-$version-windows-x64-portable"
$stage = Join-Path $dist $name
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory $stage | Out-Null
Copy-Item $exe (Join-Path $stage "Disky.exe")
Sign-File (Join-Path $stage "Disky.exe")
Copy-Item "LICENSE" (Join-Path $stage "LICENSE.txt")
Copy-Item "crates\disky-core\rules\WINAPP2-LICENSE.md" (Join-Path $stage "WINAPP2-LICENSE.txt")
@"
Disky $version, portable

Run Disky.exe. It asks for administrator rights, because it reads the disk
directly. Nothing is installed; to remove Disky, delete this folder. Scan
history is kept in %LOCALAPPDATA%\Disky.

Disky is free software under the GNU GPL v3 or later (LICENSE.txt).
Junk Sweeper rules include Winapp2.ini (CC BY-SA 4.0, WINAPP2-LICENSE.txt)
and rules converted from BleachBit (GNU GPL v3 or later).
"@ | Set-Content -Encoding UTF8 (Join-Path $stage "README.txt")
$zip = Join-Path $dist "$name.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $zip
Remove-Item -Recurse -Force $stage
Write-Host "Portable: $zip"

$iscc = @(
    (Get-Command ISCC.exe -ErrorAction SilentlyContinue | ForEach-Object { $_.Source }),
    "$env:ProgramFiles\Inno Setup 7\ISCC.exe",
    "${env:ProgramFiles(x86)}\Inno Setup 7\ISCC.exe",
    "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
    "$env:LOCALAPPDATA\Programs\Inno Setup 7\ISCC.exe",
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
) | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
$outputs = @($zip)
if ($iscc) {
    $sourceExe = $exe
    if ($env:DISKY_SIGN_CERT) {
        # The installer carries the signed copy.
        $sourceExe = Join-Path $dist "Disky-signed.exe"
        Copy-Item $exe $sourceExe -Force
        Sign-File $sourceExe
    }
    & $iscc "/DAppVersion=$version" "/DSourceExe=$sourceExe" (Join-Path $root "installer\disky.iss")
    if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed" }
    $setup = Join-Path $dist "Disky-$version-setup-x64.exe"
    Sign-File $setup
    if ($env:DISKY_SIGN_CERT) { Remove-Item -Force $sourceExe }
    $outputs += $setup
    Write-Host "Installer: $setup"
} else {
    Write-Host "Inno Setup not found: skipped the installer (https://jrsoftware.org/isdl.php)"
}

$sums = $outputs | ForEach-Object {
    "{0}  {1}" -f (Get-FileHash -Algorithm SHA256 $_).Hash.ToLower(), (Split-Path -Leaf $_)
}
$sums | Set-Content -Encoding ASCII (Join-Path $dist "SHA256SUMS.txt")
$sums
