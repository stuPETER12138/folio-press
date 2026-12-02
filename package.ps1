$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$exe = Join-Path $root 'target\release\folio.exe'
if (-not (Test-Path $exe)) {
    throw 'Build first: cargo build --release --bin folio'
}

$dist = Join-Path $root 'dist\Folio-Press'
if (Test-Path $dist) {
    Remove-Item $dist -Recurse -Force
}
New-Item -ItemType Directory -Path $dist | Out-Null
Copy-Item $exe (Join-Path $dist 'Folio.exe')
Copy-Item (Join-Path $root 'README.md') $dist
Copy-Item (Join-Path $root 'LICENSE') $dist
Copy-Item (Join-Path $root 'THIRD_PARTY.md') $dist

$assets = Join-Path $dist 'assets'
New-Item -ItemType Directory -Path $assets | Out-Null
foreach ($name in @(
    'sample.md',
    'sample.pdf',
    'sample-hero.png',
    'sample-figure.png',
    'screenshot.png',
    'mitex_math.typ',
    'folio-icon.png'
)) {
    $src = Join-Path $root "assets\$name"
    if (Test-Path $src) {
        Copy-Item $src (Join-Path $assets $name)
    }
}

$zip = Join-Path $root 'dist\Folio-Press-Windows-x64.zip'
if (Test-Path $zip) {
    Remove-Item $zip -Force
}
Compress-Archive -Path $dist -DestinationPath $zip

Write-Host "Packaged: $dist"
Write-Host "Zip:      $zip"
