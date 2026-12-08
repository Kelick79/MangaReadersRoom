# Release notes from CHANGELOG.md: the section of -Tag and every older one
# down to (not including) -Since, the last published release.
# usage: pwsh packaging/release-notes.ps1 -Tag v0.4.0 -Since v0.3.1 -Out notes.md
param([string]$Tag, [string]$Since = "", [string]$Out = "release-notes.md")
$ver = $Tag.TrimStart('v')
$stop = $Since.TrimStart('v')
$lines = Get-Content (Join-Path $PSScriptRoot "..\CHANGELOG.md") -Encoding utf8
# Not $out: PowerShell names are case-insensitive, so $out would be the -Out path.
$notes = New-Object System.Collections.Generic.List[string]
$on = $false
$count = 0
foreach ($l in $lines) {
    if ($l -match '^## \[(.+?)\]') {
        $v = $Matches[1]
        if ($v -eq $ver) { $on = $true }
        elseif ($on -and ($v -eq $stop -or $v -eq 'Unreleased')) { break }
        if ($on) { $count++ }
    }
    if ($on) {
        # One level down, so each version reads as a heading inside the release.
        if ($l -match '^#{2,3} ') { $l = '#' + $l }
        $notes.Add($l)
    }
}
if ($count -eq 0) { throw "CHANGELOG.md has no section for $ver" }
$head = "Manga Readers Room $ver by **Kelick - Directed by Human**."
$head += " Feature tour: https://kelick79.github.io/MangaReadersRoom/"
if ($count -gt 1) { $head += " Includes every version since $Since." }
@($head, "") + $notes | Set-Content $Out -Encoding utf8
