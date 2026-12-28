$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

$Version = "0.3.1"
$DistDir = Join-Path $Root "dist\agy_meter"
$ZipPath = Join-Path $Root "dist\agy_meter-v$Version-win64.zip"
$TargetExe = Join-Path $Root "target\release\agy_meter.exe"

Write-Host "[1/3] Building release binary with Cargo..."
cargo build --release
if ($LASTEXITCODE -ne 0) { throw "Cargo release build failed" }

Write-Host "[2/3] Staging release folder: $DistDir"
if (Test-Path $DistDir) { Remove-Item -Recurse -Force $DistDir }
if (Test-Path $ZipPath) { Remove-Item -Force $ZipPath }
New-Item -ItemType Directory -Force -Path $DistDir | Out-Null

Copy-Item $TargetExe (Join-Path $DistDir "agy_meter.exe") -Force
Copy-Item (Join-Path $Root "README.md") (Join-Path $DistDir "README.md") -Force
Copy-Item (Join-Path $Root "LICENSE.md") (Join-Path $DistDir "LICENSE.md") -Force

Write-Host "[3/3] Creating release zip: $ZipPath"
Compress-Archive -Path $DistDir -DestinationPath $ZipPath -Force

$ExeSize = [math]::Round((Get-Item (Join-Path $DistDir "agy_meter.exe")).Length / 1MB, 2)
$ZipSize = [math]::Round((Get-Item $ZipPath).Length / 1MB, 2)

Write-Host ""
Write-Host "Build complete!"
Write-Host "  EXE : $DistDir\agy_meter.exe ($ExeSize MB)"
Write-Host "  ZIP : $ZipPath ($ZipSize MB)"
