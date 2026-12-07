# Downloads RIDIBatang (리디바탕), the novel reader's default serif, and puts it with its
# licence into -Dest\fonts. The file is pinned by SHA-256 so every release ships the font we
# tested, whichever source it came from.
#
# Sources, tried in order:
#   1. RIDI's own page (https://ridicorp.com/ridibatang/). It answers GitHub's runners with
#      403, so on CI this usually fails.
#   2. The npm package @kfonts/ridi-batang, whose src/RIDIBatang.otf is byte-identical to
#      RIDI's file (same SHA-256 as the pin).
# Licence: SIL Open Font License 1.1, which allows bundling with software that is sold,
# as long as the font itself is not sold on its own and the licence goes with it.
param(
  [string]$Dest = "target\release",
  [string]$Url = "https://ridicorp.com/wp-content/themes/ridicorp/css/font/RIDIBatang.otf",
  [string]$NpmTarball = "https://registry.npmjs.org/@kfonts/ridi-batang/-/ridi-batang-0.2.0.tgz",
  [string]$Sha256 = "f13a49c0815d254ac15e392953a0b056613dec08ceb378e54eeed14c4fda9a54"
)
$ErrorActionPreference = "Stop"
$fonts = Join-Path $Dest "fonts"
New-Item -ItemType Directory $fonts -Force | Out-Null
$out = Join-Path $fonts "RIDIBatang.otf"

function Test-Pin([string]$path) {
  (Test-Path $path) -and ((Get-FileHash $path -Algorithm SHA256).Hash.ToLowerInvariant() -eq $Sha256)
}

# 1. RIDI
try {
  Invoke-WebRequest $Url -OutFile $out -UserAgent "Mozilla/5.0 (Windows NT 10.0; Win64; x64)"
  if (-not (Test-Pin $out)) { Write-Host "RIDI's file does not match the pinned SHA-256; trying npm."; Remove-Item $out }
} catch {
  Write-Host "RIDI download failed ($($_.Exception.Message)); trying npm."
  Remove-Item $out -ErrorAction SilentlyContinue
}

# 2. npm
if (-not (Test-Path $out)) {
  $tmp = Join-Path ([System.IO.Path]::GetTempPath()) "ridibatang-npm"
  Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
  New-Item -ItemType Directory $tmp | Out-Null
  try {
    $tgz = Join-Path $tmp "font.tgz"
    Invoke-WebRequest $NpmTarball -OutFile $tgz
    tar -xzf $tgz -C $tmp package/src/RIDIBatang.otf
    if ($LASTEXITCODE -ne 0) { throw "tar failed" }
    $src = Join-Path $tmp "package\src\RIDIBatang.otf"
    if (Test-Pin $src) { Copy-Item $src $out }
    else { Write-Host "::warning::The npm copy of RIDIBatang does not match the pinned SHA-256; not used." }
  } catch {
    Write-Host "npm download failed ($($_.Exception.Message))."
  }
  Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
}

if (-not (Test-Path $out)) {
  # Never block a release on the font: the app falls back to the system serif.
  Write-Host "::warning::Could not get RIDIBatang from any source; this build uses the system serif."
  exit 0
}
Copy-Item (Join-Path $PSScriptRoot "fonts\RIDIBatang-LICENSE.txt") $fonts
Get-Item $out | Select-Object Name, Length
