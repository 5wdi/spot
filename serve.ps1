# Serves the website in docs\ at http://localhost:8765 for testing.
$root = Join-Path $PSScriptRoot "docs"
$l = New-Object Net.HttpListener; $l.Prefixes.Add("http://localhost:8765/"); $l.Start()
$types = @{ ".html" = "text/html; charset=utf-8"; ".png" = "image/png"; ".jpg" = "image/jpeg"; ".js" = "text/javascript"; ".css" = "text/css"; ".json" = "application/json"; ".exe" = "application/octet-stream" }
Write-Host "serving $root on http://localhost:8765"
while ($l.IsListening) {
  $c = $l.GetContext(); $p = [Uri]::UnescapeDataString($c.Request.Url.AbsolutePath.TrimStart("/")); if (-not $p) { $p = "index.html" }
  $f = Join-Path $root $p
  if ((Test-Path $f -PathType Leaf) -and ([IO.Path]::GetFullPath($f).StartsWith($root))) {
    $b = [IO.File]::ReadAllBytes($f); $t = $types[[IO.Path]::GetExtension($f)]; if ($t) { $c.Response.ContentType = $t }
    $c.Response.ContentLength64 = $b.Length; if ($c.Request.HttpMethod -ne "HEAD") { try { $c.Response.OutputStream.Write($b, 0, $b.Length) } catch {} }
  } else { $c.Response.StatusCode = 404 }
  $c.Response.Close()
}
