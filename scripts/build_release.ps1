$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

$Version = "0.1.0"
$VenvDir = Join-Path $Root ".build-venv"
$VenvPython = Join-Path $VenvDir "Scripts\python.exe"
$IconPath = Join-Path $Root "assets\agy_meter.ico"
$DistDir = Join-Path $Root "dist\agy_meter"
$ZipPath = Join-Path $Root "dist\agy_meter-v$Version-win64.zip"

if (-not (Test-Path $IconPath)) {
    Write-Host "[1/5] Generating app icon..."
    python (Join-Path $Root "scripts\generate_icon.py")
    if ($LASTEXITCODE -ne 0) { throw "Icon generation failed" }
} else {
    Write-Host "[1/5] Icon already exists: $IconPath"
}

if (-not (Test-Path $VenvPython)) {
    Write-Host "[2/5] Creating isolated build venv (.build-venv)..."
    python -m venv $VenvDir
    if ($LASTEXITCODE -ne 0) { throw "venv creation failed" }
} else {
    Write-Host "[2/5] Reusing existing .build-venv"
}

Write-Host "[3/5] Installing PySide6 and PyInstaller in .build-venv..."
& $VenvPython -m pip install --upgrade pip --quiet
& $VenvPython -m pip install "PySide6>=6.6" "pyinstaller>=6.0" --quiet
if ($LASTEXITCODE -ne 0) { throw "Dependency install failed" }

Write-Host "[4/5] Building Windows bundle with PyInstaller..."
if (Test-Path (Join-Path $Root "build")) { Remove-Item -Recurse -Force (Join-Path $Root "build") }
if (Test-Path $DistDir) { Remove-Item -Recurse -Force $DistDir }
if (Test-Path $ZipPath) { Remove-Item -Force $ZipPath }

& $VenvPython -m PyInstaller --noconfirm --clean (Join-Path $Root "agy_meter.spec")
if ($LASTEXITCODE -ne 0) { throw "PyInstaller build failed" }

Copy-Item (Join-Path $Root "README.md") (Join-Path $DistDir "README.md") -Force

Write-Host "[5/5] Creating release zip: $ZipPath"
Compress-Archive -Path $DistDir -DestinationPath $ZipPath -Force

$ExeSize = [math]::Round((Get-Item (Join-Path $DistDir "agy_meter.exe")).Length / 1MB, 2)
$DirSize = [math]::Round(((Get-ChildItem $DistDir -Recurse -File | Measure-Object Length -Sum).Sum) / 1MB, 2)
$ZipSize = [math]::Round((Get-Item $ZipPath).Length / 1MB, 2)

Write-Host ""
Write-Host "Build complete!"
Write-Host "  EXE : $DistDir\agy_meter.exe ($ExeSize MB)"
Write-Host "  DIR : $DistDir ($DirSize MB)"
Write-Host "  ZIP : $ZipPath ($ZipSize MB)"
