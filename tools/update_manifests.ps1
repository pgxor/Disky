# Fills the package manager templates in packaging\ with this release's
# version, links and checksums (from dist\SHA256SUMS.txt) into dist\packaging\.
#
#   powershell -NoProfile -File tools\update_manifests.ps1

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$version = (Select-String -Path "Cargo.toml" -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
$repo = (Select-String -Path "Cargo.toml" -Pattern '^repository\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value.TrimEnd('/')
if ($repo -match "your-name") { Write-Warning "repository in Cargo.toml still says your-name" }

$sums = @{}
Get-Content "dist\SHA256SUMS.txt" | ForEach-Object {
    $hash, $file = $_ -split '\s+', 2
    $sums[$file] = $hash
}
$zip = $sums["Disky-$version-windows-x64-portable.zip"]
$setup = $sums["Disky-$version-setup-x64.exe"]
if (-not $zip) { throw "No checksum for the portable zip in dist\SHA256SUMS.txt" }
if (-not $setup) { Write-Warning "No installer checksum: winget and Chocolatey need the installer" }

$out = Join-Path $root "dist\packaging"
if (Test-Path $out) { Remove-Item -Recurse -Force $out }
Get-ChildItem "packaging" -Recurse -File | Where-Object { $_.Name -ne "README.md" } | ForEach-Object {
    $rel = $_.FullName.Substring((Resolve-Path "packaging").Path.Length + 1)
    $dest = Join-Path $out $rel
    New-Item -ItemType Directory -Force (Split-Path $dest) | Out-Null
    $text = [IO.File]::ReadAllText($_.FullName)
    $text = $text.Replace("{VERSION}", $version).Replace("{REPO}", $repo).Replace("{ZIP_SHA256}", $zip).Replace("{SETUP_SHA256}", "$setup")
    [IO.File]::WriteAllText($dest, $text, (New-Object System.Text.UTF8Encoding($false)))
}
Write-Host "Manifests for Disky $version written to $out"
