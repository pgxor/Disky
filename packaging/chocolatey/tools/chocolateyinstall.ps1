$ErrorActionPreference = 'Stop'
$packageArgs = @{
  packageName    = 'disky'
  fileType       = 'exe'
  url64bit       = '{REPO}/releases/download/v{VERSION}/Disky-{VERSION}-setup-x64.exe'
  checksum64     = '{SETUP_SHA256}'
  checksumType64 = 'sha256'
  silentArgs     = '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-'
  validExitCodes = @(0)
}
Install-ChocolateyPackage @packageArgs
