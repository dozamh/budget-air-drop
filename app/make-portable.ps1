# Builds the portable version of Phone Drop:
#   dist\Phone Drop Portable\   (copy this folder anywhere, e.g. a USB stick)
#   dist\Phone Drop Portable.zip
$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot

cargo build --release
if ($LASTEXITCODE -ne 0) { throw "build failed" }

$out = Join-Path $PSScriptRoot "dist\Phone Drop Portable"
New-Item -ItemType Directory -Force $out | Out-Null
Copy-Item "target\release\phone-drop.exe" (Join-Path $out "Phone Drop.exe") -Force

$note = @"
Phone Drop - portable version

Double-click "Phone Drop.exe". Nothing gets installed.

Because this file (portable.txt) sits next to the program, Phone Drop keeps
everything inside this folder:
  Received\   photos, videos and files sent from your iPhone
  data\       settings and the secure-link key

Copy the whole folder to a USB stick or another PC and it keeps working.
Delete portable.txt to make it save to your Downloads folder instead.

The first time it runs on a PC, Windows may ask about the firewall:
choose Allow (private networks) so your iPhone can connect.
"@
Set-Content -Path (Join-Path $out "portable.txt") -Value $note -Encoding utf8

$zip = Join-Path $PSScriptRoot "dist\Phone Drop Portable.zip"
Compress-Archive -Path $out -DestinationPath $zip -Force
Write-Host "Portable version ready: $out"
Write-Host "Zip: $zip"
