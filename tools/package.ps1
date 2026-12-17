# Builds a release of Disky into dist\:
#   Disky-<version>-windows-x64-portable.zip   Disky.exe and licences, no install needed
#   Disky-<version>-setup-x64.exe              the installer, if Inno Setup is installed
#   SHA256SUMS.txt                             checksums of both
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\package.ps1 [-SkipBuild]
#
# Close Disky first: a running Disky.exe can't be replaced by the build.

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

$dist = Join-Path $root "dist"
New-Item -ItemType Directory -Force $dist | Out-Null
$name = "Disky-$version-windows-x64-portable"
$stage = Join-Path $dist $name
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory $stage | Out-Null
Copy-Item $exe (Join-Path $stage "Disky.exe")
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
    & $iscc "/DAppVersion=$version" "/DSourceExe=$exe" (Join-Path $root "installer\disky.iss")
    if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed" }
    $setup = Join-Path $dist "Disky-$version-setup-x64.exe"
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
