# Downloads a pinned pdfium build (github.com/bblanchon/pdfium-binaries) and puts
# pdfium.dll plus its licence texts into -Dest. The version is pinned so every release
# ships the pdfium we tested; pdfium-render's bindings work with this or newer builds.
# The DLL links only system libraries (no VC++ runtime), which CI checks.
param(
  [string]$Dest = "target\release",
  [string]$Tag = "chromium/8193",
  [string]$Asset = "pdfium-win-x64.tgz"
)
$ErrorActionPreference = "Stop"
$work = Join-Path ([IO.Path]::GetTempPath()) "pdfium-fetch"
Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory $work | Out-Null
$url = "https://github.com/bblanchon/pdfium-binaries/releases/download/$([uri]::EscapeDataString($Tag))/$Asset"
Invoke-WebRequest $url -OutFile "$work\pdfium.tgz"
tar -xzf "$work\pdfium.tgz" -C $work
if ($LASTEXITCODE -ne 0) { throw "could not unpack $Asset" }
New-Item -ItemType Directory $Dest -Force | Out-Null
Copy-Item "$work\bin\pdfium.dll" $Dest
$lic = @("pdfium ($Tag) from https://github.com/bblanchon/pdfium-binaries", "")
$lic += "=== pdfium-binaries ==="
$lic += Get-Content "$work\LICENSE"
foreach ($f in Get-ChildItem "$work\licenses" -File | Sort-Object Name) {
  $lic += ""
  $lic += "=== $($f.Name) ==="
  $lic += Get-Content $f.FullName
}
$lic | Set-Content (Join-Path $Dest "pdfium-licenses.txt") -Encoding utf8
Get-Item (Join-Path $Dest "pdfium.dll") | Select-Object Name, Length
