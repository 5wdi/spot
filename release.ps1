# Publishes spot and the website. The site's Download button serves
# docs\spot.exe, so running this is all it takes to update both.
#
#   .\release.ps1              new version (1.0.0 -> 1.1.0), builds it, publishes it
#   .\release.ps1 -Fix         small fix instead (1.0.0 -> 1.0.1)
#   .\release.ps1 -Name "..."  gives the update a name on the website
#   .\release.ps1 -Run 12345   publishes a build that's already finished
#
# GitHub builds the exe with Microsoft's tools (.github\workflows\build.yml).
# Antivirus guesses often misjudge the MinGW builds made on this PC, so those
# are only for testing.
param([string]$Run, [switch]$Fix, [string]$Name)
# git and gh print progress on stderr, so check exit codes instead of stopping on it
$ErrorActionPreference = "Continue"
Set-Location $PSScriptRoot
$env:PATH = "C:\Program Files\Git\cmd;C:\Program Files\GitHub CLI;$env:PATH"

if (-not $Run) {
  if (git status --porcelain) { throw "commit your changes first, so GitHub builds them" }
  # every release gets its own number; one that was raised but never published is used as it is
  $utf8 = New-Object Text.UTF8Encoding $false
  $toml = [IO.File]::ReadAllText("$PSScriptRoot\Cargo.toml")
  $now = [regex]::Match($toml, '(?m)^version = "(\d+\.\d+\.\d+)"').Groups[1].Value
  if (-not $now) { throw "no version in Cargo.toml" }
  $live = ([IO.File]::ReadAllText("$PSScriptRoot\docs\version.json") | ConvertFrom-Json).version
  if ($now -eq $live) {
    $a, $b, $c = $now.Split(".") | ForEach-Object { [int]$_ }
    $new = if ($Fix) { "$a.$b.$($c + 1)" } else { "$a.$($b + 1).0" }
    [IO.File]::WriteAllText("$PSScriptRoot\Cargo.toml", ([regex]'(?m)^version = "[^"]+"').Replace($toml, "version = `"$new`"", 1), $utf8)
    $lock = [IO.File]::ReadAllText("$PSScriptRoot\Cargo.lock")
    [IO.File]::WriteAllText("$PSScriptRoot\Cargo.lock", ([regex]'(name = "spot"\r?\nversion = ")[^"]+').Replace($lock, "`${1}$new", 1), $utf8)
    git commit -am "spot $new"
    if ($LASTEXITCODE) { throw "couldn't save the new version number" }
  }
  git push
  if ($LASTEXITCODE) { throw "push failed" }
  $sha = git rev-parse HEAD
  $old = @(gh run list --workflow build.yml --limit 20 --json databaseId --jq ".[].databaseId")
  gh workflow run build.yml --ref main
  if ($LASTEXITCODE) { throw "couldn't start the build" }
  for ($i = 0; $i -lt 30 -and -not $Run; $i++) {
    Start-Sleep 4
    $Run = gh run list --workflow build.yml --commit $sha --limit 5 --json databaseId --jq ".[].databaseId" | Where-Object { $old -notcontains $_ } | Select-Object -First 1
  }
  if (-not $Run) { throw "the build didn't start" }
  Write-Host "Building on GitHub (about 5 to 10 minutes)..."
}
gh run watch $Run --interval 20 --exit-status | Out-Null
if ((gh run view $Run --json conclusion --jq .conclusion) -ne "success") { throw "build $Run didn't succeed" }

# only publish a file GitHub says it built from this repository
$dir = Join-Path $env:TEMP "spot-release-$Run-$(Get-Random)"
gh run download $Run -n spot -D $dir
if ($LASTEXITCODE) { throw "download failed" }
$exe = Join-Path $dir "spot.exe"
gh attestation verify $exe --repo 5wdi/spot | Out-Null
if ($LASTEXITCODE) { throw "the build's record doesn't match the file" }

# website: new exe, version info, logo
Copy-Item $exe docs\spot.exe -Force -ErrorAction Stop
Copy-Item assets\icon.png docs\icon.png -Force
Copy-Item assets\logo.png docs\mark.png -Force
$number = (Get-Item docs\spot.exe).VersionInfo.ProductVersion
if ($number -notmatch '^\d+\.\d+\.\d+$') { throw "the build has no version number" }
$v = [ordered]@{ version = $number; name = $Name; date = (Get-Date -Format "yyyy-MM-ddTHH:mm:ss"); mb = [math]::Round((Get-Item docs\spot.exe).Length / 1MB, 1) }
[IO.File]::WriteAllText((Join-Path $PSScriptRoot "docs\version.json"), ($v | ConvertTo-Json -Compress), (New-Object Text.UTF8Encoding $false))

git add docs
git commit -m "Release spot $($v.version)"
git push
if ($LASTEXITCODE) { throw "push failed" }
Write-Host "Pushed. The website updates in about a minute."
