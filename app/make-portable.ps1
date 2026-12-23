# Builds the portable version of Budget Air Drop:
#   dist\Budget Air Drop Portable\   (copy this folder anywhere, e.g. a USB stick)
#   dist\Budget Air Drop Portable.zip
$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot

# Keep this PC's user name and folder paths out of the published program.
# (This replaces the flags in .cargo/config.toml, so crt-static is repeated.)
$env:CARGO_ENCODED_RUSTFLAGS = @(
    "-C", "target-feature=+crt-static",
    "--remap-path-prefix=$env:USERPROFILE=~",
    "-C", "link-arg=/PDBALTPATH:%_PDB%"
) -join [char]0x1f
cargo build --release --locked
if ($LASTEXITCODE -ne 0) { throw "build failed" }

$out = Join-Path $PSScriptRoot "dist\Budget Air Drop Portable"
New-Item -ItemType Directory -Force $out | Out-Null
Copy-Item "target\release\budget-air-drop.exe" (Join-Path $out "Budget Air Drop.exe") -Force

$note = @"
Budget Air Drop - portable version

Double-click "Budget Air Drop.exe". Nothing gets installed.

Because this file (portable.txt) sits next to the program, Budget Air Drop keeps
everything inside this folder:
  Received\   photos, videos and files sent from your iPhone
  data\       settings and the secure-link key

Copy the whole folder to a USB stick or another PC and it keeps working.
Delete portable.txt to make it save to your Downloads folder instead.

The first time it runs on a PC, Windows may ask about the firewall:
choose Allow (private networks) so your iPhone can connect.
"@
Set-Content -Path (Join-Path $out "portable.txt") -Value $note -Encoding utf8

$zip = Join-Path $PSScriptRoot "dist\Budget Air Drop Portable.zip"
# Zip a clean copy: if the portable folder has been used, it also holds received
# files and the secure-link key, which must never be shared.
$stage = Join-Path $PSScriptRoot "target\portable-stage\Budget Air Drop Portable"
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item (Join-Path $out "Budget Air Drop.exe"), (Join-Path $out "portable.txt") $stage -Force
Compress-Archive -Path $stage -DestinationPath $zip -Force
Write-Host "Portable version ready: $out"
Write-Host "Zip: $zip"
