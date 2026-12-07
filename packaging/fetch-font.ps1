# Downloads RIDIBatang (리디바탕), the novel reader's default serif, from RIDI's own page
# (https://ridicorp.com/ridibatang/) and puts it with its licence into -Dest\fonts.
# The file is pinned by SHA-256 so every release ships the font we tested.
# Licence: SIL Open Font License 1.1, which allows bundling with software that is sold,
# as long as the font itself is not sold on its own and the licence goes with it.
param(
  [string]$Dest = "target\release",
  [string]$Url = "https://ridicorp.com/wp-content/themes/ridicorp/css/font/RIDIBatang.otf",
  [string]$Sha256 = "f13a49c0815d254ac15e392953a0b056613dec08ceb378e54eeed14c4fda9a54"
)
$ErrorActionPreference = "Stop"
$fonts = Join-Path $Dest "fonts"
New-Item -ItemType Directory $fonts -Force | Out-Null
$out = Join-Path $fonts "RIDIBatang.otf"
try {
  Invoke-WebRequest $Url -OutFile $out -UserAgent "Mozilla/5.0 (Windows NT 10.0; Win64; x64)"
} catch {
  # Never block a release on the font: the app falls back to the system serif.
  Write-Host "::warning::Could not download RIDIBatang ($($_.Exception.Message)); this build uses the system serif."
  Remove-Item $out -ErrorAction SilentlyContinue
  exit 0
}
$hash = (Get-FileHash $out -Algorithm SHA256).Hash.ToLowerInvariant()
if ($hash -ne $Sha256) {
  Remove-Item $out
  throw "RIDIBatang.otf has SHA-256 $hash, expected $Sha256. If RIDI updated the font, check it and update the pin."
}
Copy-Item (Join-Path $PSScriptRoot "fonts\RIDIBatang-LICENSE.txt") $fonts
Get-Item $out | Select-Object Name, Length
