# Builds spot and updates the website with it. The site's Download button
# serves docs\spot.exe, so running this is all it takes to update both.
#
#   .\release.ps1
#
# The website is the docs\ folder. Once it is on GitHub, this also pushes it.
# cargo and git print progress on stderr, so check exit codes instead of stopping on it
$ErrorActionPreference = "Continue"
Set-Location $PSScriptRoot

# build
$mg = Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages" -Directory -Filter "BrechtSanders.WinLibs.POSIX.MSVCRT*" | Select-Object -First 1
$env:PATH = "$env:USERPROFILE\.cargo\bin;$(Join-Path $mg.FullName 'mingw64\bin');$env:PATH"
cargo build --release
if ($LASTEXITCODE) { throw "build failed" }
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "target" }
$exe = Join-Path $target "release\spot.exe"
# the copy in this folder is only for running it here; it can be open right now
try { Copy-Item $exe .\spot.exe -Force -ErrorAction Stop } catch { Write-Host "spot is open, so .\spot.exe was left as it is." }

# website: new exe, version info, logo
Copy-Item $exe docs\spot.exe -Force -ErrorAction Stop
Copy-Item assets\icon.png docs\icon.png -Force
Copy-Item assets\logo.png docs\mark.png -Force
$v = [ordered]@{ version = (Get-Date -Format "yyyy.M.d"); date = (Get-Date -Format "yyyy-MM-ddTHH:mm:ss"); mb = [math]::Round((Get-Item docs\spot.exe).Length / 1MB, 1) }
[IO.File]::WriteAllText((Join-Path $PSScriptRoot "docs\version.json"), ($v | ConvertTo-Json -Compress), (New-Object Text.UTF8Encoding $false))

# publish (only once the folder is a GitHub repository)
if (Test-Path .git) {
  git add -A
  git commit -m "Release $($v.version)"
  git push
  if ($LASTEXITCODE) { throw "push failed" }
  Write-Host "Pushed. The website updates in about a minute."
} else {
  Write-Host "Website updated in docs\ (not on GitHub yet)."
}
