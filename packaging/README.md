# Package manager manifests

Templates for publishing Disky to winget, Scoop and Chocolatey. After a
release (`tools/package.ps1`, or the Release workflow on a `v*` tag), run

    powershell -NoProfile -File tools\update_manifests.ps1

to fill in the version, download links and SHA-256 checksums from
`dist\SHA256SUMS.txt`. Results go to `dist\packaging\`. Then submit them:

- **winget**: copy `dist\packaging\winget\*` to
  `manifests/d/Disky/Disky/<version>/` in a fork of
  [microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs) and open a
  pull request (or use `wingetcreate submit`).
- **Scoop**: add `dist\packaging\scoop\disky.json` to a bucket repository of
  your own (for example `scoop-disky`), or propose it to the `extras` bucket.
- **Chocolatey**: run `choco pack` in `dist\packaging\chocolatey`, then
  `choco push disky.<version>.nupkg --source https://push.chocolatey.org/`.

The GitHub owner in the links comes from `repository` in the root
`Cargo.toml`; set it before publishing.
