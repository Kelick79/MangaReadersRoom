# Builds dist\MangaReadersRoom.msix from target\release\mrr.exe.
# Usage: pwsh packaging/msix/build-msix.ps1 -IdentityName X -Publisher "CN=..." -PublisherDisplayName Y
param(
  [string]$IdentityName = "MangaReadersRoom.Dev",
  [string]$Publisher = "CN=MangaReadersRoom-Dev",
  [string]$PublisherDisplayName = "Kelick - Directed by Human"
)
$ErrorActionPreference = "Stop"
$root = Resolve-Path "$PSScriptRoot\..\.."
$ver = (Select-String -Path "$root\Cargo.toml" -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$version = "$ver.0"   # the Store requires the 4th part to be 0

$stage = "$root\target\msix"
Remove-Item $stage -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory "$stage\Assets" | Out-Null
Copy-Item "$root\target\release\mrr.exe" "$stage\MangaReadersRoom.exe"
Copy-Item "$root\target\release\pdfium.dll", "$root\target\release\pdfium-licenses.txt" "$stage\"
Copy-Item "$root\packaging\icons\Lucide-LICENSE.txt", "$root\THIRD_PARTY_NOTICES.md" "$stage\"
Copy-Item "$root\LICENSE" "$stage\LICENSE.txt"
if (Test-Path "$root\target\release\fonts") { Copy-Item "$root\target\release\fonts" "$stage\fonts" -Recurse }
Copy-Item "$PSScriptRoot\Assets\*" "$stage\Assets\"
(Get-Content "$PSScriptRoot\AppxManifest.xml" -Raw) `
  -replace '\$IDENTITY_NAME\$', $IdentityName `
  -replace '\$PUBLISHER\$', $Publisher `
  -replace '\$PUBLISHER_DISPLAY_NAME\$', $PublisherDisplayName `
  -replace '\$VERSION\$', $version |
  Set-Content "$stage\AppxManifest.xml" -Encoding utf8

$makeappx = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin" -Recurse -Filter makeappx.exe |
  Where-Object FullName -match '\\x64\\' | Sort-Object FullName -Descending | Select-Object -First 1
if (-not $makeappx) { throw "makeappx.exe not found (install the Windows SDK)" }
New-Item -ItemType Directory "$root\dist" -Force | Out-Null
& $makeappx.FullName pack /o /d $stage /p "$root\dist\MangaReadersRoom-$version-x64.msix"
if ($LASTEXITCODE -ne 0) { throw "makeappx failed" }
Write-Host "Built dist\MangaReadersRoom-$version-x64.msix (identity $IdentityName)"
