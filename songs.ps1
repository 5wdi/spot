# Makes docs\songs.json (the songs built into everyone's spot) match the songs
# in YOUR spot library. For each song it finds the official 30-second preview
# and cover on Apple's public iTunes search. Only previews are shared: your
# full song files never leave this PC. release.ps1 runs this for you.
#
#   .\songs.ps1
$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot

$libFile = Join-Path $env:APPDATA "spot\library.json"
$out = Join-Path $PSScriptRoot "docs\songs.json"
if (-not (Test-Path $libFile)) { Write-Host "No spot library on this PC; shared songs left as they are."; return }
$tracks = @((Get-Content $libFile -Raw -Encoding UTF8 | ConvertFrom-Json).tracks)
# never share previews of previews: only songs from your own music folders
$tracks = @($tracks | Where-Object { $_.path -notlike "*\spot\shared\*" })
if ($tracks.Count -eq 0) { Write-Host "Your library is empty; shared songs left as they are."; return }

function Norm([string]$s) {
  $s = $s.ToLower()
  foreach ($m in " (", " [", " feat", " ft.", " - ", " & ", ", ") { $i = $s.IndexOf($m); if ($i -ge 0) { $s = $s.Substring(0, $i) } }
  -join ($s.ToCharArray() | Where-Object { [char]::IsLetterOrDigit($_) })
}
function Same($t1, $a1, $t2, $a2) {
  $x = Norm $t1; $y = Norm $t2; $p = Norm $a1; $q = Norm $a2
  $x -and $x -eq $y -and (-not $p -or -not $q -or $p.Contains($q) -or $q.Contains($p))
}

# Finds a song on Apple's public search: directly first, then through the
# artist's own songs (the direct search misses smaller artists).
function Find-Song($title, $artist) {
  $api = "https://itunes.apple.com"
  $short = $title; $cut = $short.IndexOf(" ("); if ($cut -gt 0) { $short = $short.Substring(0, $cut) }
  $pick = { $_.previewUrl -and (Same $_.trackName $_.artistName $title $artist) }
  $url = $api + "/search?entity=song&limit=10&term=" + [uri]::EscapeDataString($artist + " " + $short)
  $hit = (Invoke-RestMethod $url).results | Where-Object $pick | Select-Object -First 1
  if ($hit) { return $hit }
  $url = $api + "/search?entity=musicArtist&limit=5&term=" + [uri]::EscapeDataString($artist)
  $who = (Invoke-RestMethod $url).results | Where-Object { (Norm $_.artistName) -eq (Norm $artist) } | Select-Object -First 1
  if (-not $who) { return $null }
  $url = $api + "/lookup?entity=song&limit=200&id=" + $who.artistId
  (Invoke-RestMethod $url).results | Where-Object $pick | Select-Object -First 1
}

$old = @()
if (Test-Path $out) { $j = Get-Content $out -Raw -Encoding UTF8 | ConvertFrom-Json; $old = @($j) }
$list = New-Object System.Collections.ArrayList
foreach ($t in $tracks) {
  if (@($list | Where-Object { Same $_.title $_.artist $t.title $t.artist }).Count) { continue }
  $have = $old | Where-Object { Same $_.title $_.artist $t.title $t.artist } | Select-Object -First 1
  if ($have) { [void]$list.Add($have); continue }
  try {
    $hit = Find-Song $t.title $t.artist
  } catch { Write-Host "  couldn't look up $($t.title): $_"; continue }
  if (-not $hit) { Write-Host "  no preview found for $($t.title) - $($t.artist) (not shared)"; continue }
  $entry = [ordered]@{
    title = $t.title; artist = $t.artist; album = $hit.collectionName
    preview = ($hit.previewUrl -replace '^http:', 'https:')
    cover = ($hit.artworkUrl100 -replace '100x100bb', '600x600bb')
    link = ($hit.trackViewUrl -replace '&uo=\d+$', '')
  }
  [void]$list.Add($entry)
  Write-Host "  added $($t.title) - $($t.artist)"
}
[IO.File]::WriteAllText($out, (ConvertTo-Json @($list) -Depth 3), (New-Object Text.UTF8Encoding $false))
Write-Host "Shared songs: $($list.Count)"
