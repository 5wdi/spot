# Makes spot.msix for the Microsoft Store from a built spot.exe.
# The Store signs the package itself, so nothing here needs a certificate.
# The name and publisher come from Partner Center (Product identity page).
param(
    [Parameter(Mandatory)] [string]$Exe,
    [string]$Name = "spot.test",
    [string]$Publisher = "CN=spot-test",
    [string]$PublisherName = "5wdi",
    [string]$Display = "spot",
    [string]$Out = "spot.msix"
)
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing
$root = Split-Path $PSScriptRoot
$dir = Join-Path ([IO.Path]::GetTempPath()) "spot-msix"
Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory "$dir\Assets" | Out-Null
Copy-Item $Exe "$dir\spot.exe"

# logos: spot's icon on a clear background, centered
$icon = [Drawing.Image]::FromFile((Join-Path $root "assets\icon.png"))
function Save-Logo($file, $w, $h, $part) {
    $b = New-Object Drawing.Bitmap $w, $h
    $g = [Drawing.Graphics]::FromImage($b)
    $g.InterpolationMode = "HighQualityBicubic"; $g.SmoothingMode = "HighQuality"; $g.PixelOffsetMode = "HighQuality"
    $s = [math]::Round([math]::Min($w, $h) * $part)
    $g.DrawImage($icon, [int](($w - $s) / 2), [int](($h - $s) / 2), $s, $s)
    $b.Save("$dir\Assets\$file", [Drawing.Imaging.ImageFormat]::Png)
    $g.Dispose(); $b.Dispose()
}
Save-Logo "StoreLogo.png" 50 50 1
Save-Logo "Square44x44Logo.png" 44 44 1
Save-Logo "Square44x44Logo.targetsize-44_altform-unplated.png" 44 44 1
Save-Logo "Square150x150Logo.png" 150 150 .66
Save-Logo "Wide310x150Logo.png" 310 150 .66
Save-Logo "SmallTile.png" 71 71 .66
Save-Logo "LargeTile.png" 310 310 .66
$icon.Dispose()

# the Store wants four numbers, the last one 0
$v = (Get-Item $Exe).VersionInfo.ProductVersion.Split(".")
$version = "{0}.{1}.{2}.0" -f $v[0], $v[1], $v[2]
$x = [Security.SecurityElement]
(Get-Content (Join-Path $PSScriptRoot "AppxManifest.xml") -Raw).
    Replace("{NAME}", $x::Escape($Name)).Replace("{PUBLISHER}", $x::Escape($Publisher)).
    Replace("{PUBLISHER_NAME}", $x::Escape($PublisherName)).Replace("{DISPLAY}", $x::Escape($Display)).
    Replace("{VERSION}", $version) | Set-Content "$dir\AppxManifest.xml" -Encoding utf8

$kits = "${env:ProgramFiles(x86)}\Windows Kits\10\bin"
$tool = Get-ChildItem $kits -Recurse -Filter makeappx.exe | Where-Object { $_.FullName -like "*\x64\*" } | Sort-Object FullName | Select-Object -Last 1
if (-not $tool) { throw "makeappx.exe not found (Windows SDK)" }
$pri = Join-Path $tool.DirectoryName "makepri.exe"
Push-Location $dir
& $pri createconfig /cf priconfig.xml /dq en-US /o | Out-Null
& $pri new /pr . /cf priconfig.xml /of resources.pri /o | Out-Null
Remove-Item priconfig.xml
Pop-Location
& $tool.FullName pack /d $dir /p $Out /o
if ($LASTEXITCODE) { throw "makeappx failed" }
Write-Host "Made $Out (version $version)"
