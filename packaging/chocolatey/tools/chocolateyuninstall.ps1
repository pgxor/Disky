$ErrorActionPreference = 'Stop'
[array]$key = Get-UninstallRegistryKey -SoftwareName 'Disky*'
if ($key.Count -eq 1) {
  Uninstall-ChocolateyPackage -PackageName 'disky' -FileType 'exe' `
    -SilentArgs '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' `
    -File ($key[0].UninstallString -replace '"', '')
}
