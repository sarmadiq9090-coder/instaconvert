# Build the portable zip: instaconvert.exe + pdfium.dll + licences (+ models when present).
param([string]$Pdfium, [string]$Out = "dist", [string]$Version = "")
$ErrorActionPreference = "Stop"
if (-not $Version) {
  $Version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
}
$name = "InstaConvert-$Version-portable-x64"
$dir = Join-Path $Out $name
New-Item -ItemType Directory -Force -Path $dir | Out-Null
Copy-Item target/release/instaconvert.exe $dir
# The GUI-free sandboxed worker (the app refuses to convert without it).
Copy-Item target/release/instaconvert-worker.exe $dir
Copy-Item (Join-Path $Pdfium "pdfium.dll") $dir
New-Item -ItemType Directory -Force -Path "$dir/licenses" | Out-Null
Copy-Item -Recurse (Join-Path $Pdfium "licenses/pdfium") "$dir/licenses/"
Copy-Item LICENSE, NOTICE, NOTICES.md, TRADEMARKS.md "$dir/licenses/"
Copy-Item ui/core/fonts/OFL.txt "$dir/licenses/OFL-fonts.txt"
Copy-Item exporters/pdf-ocr/fonts/OFL.txt "$dir/licenses/OFL-pdf-fonts.txt"
Copy-Item packaging/msix/licenses/onnxruntime-LICENSE.txt, packaging/msix/licenses/ThirdPartyNotices-crates.txt "$dir/licenses/"
if (Test-Path dist-models) { Copy-Item -Recurse dist-models "$dir/models" }
$zip = Join-Path $Out "$name.zip"
if (Test-Path $zip) { Remove-Item $zip }
Compress-Archive -Path $dir -DestinationPath $zip
$h = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
"$h  $name.zip" | Out-File -Encoding ascii (Join-Path $Out "SHA256SUMS.txt")
Write-Host "$zip $h"
