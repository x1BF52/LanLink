<#
.SYNOPSIS
    One-click local Windows portable release builder for LanLink (Flutter MD3 + Rust Core + EasyTier).
#>
$ErrorActionPreference = "Stop"

$Root = Resolve-Path "$PSScriptRoot\.."
$CoreDir = Join-Path $Root "core"
$AppDir = Join-Path $Root "app"
$BinDir = Join-Path $Root "bin"
$DistDir = Join-Path $Root "dist\LanLink-windows-x64"

Write-Host "=== [1/5] Checking EasyTier binaries ===" -ForegroundColor Cyan
if (-not (Test-Path (Join-Path $BinDir "easytier-core.exe"))) {
    & (Join-Path $PSScriptRoot "download-easytier.ps1") -OutDir $BinDir
}

Write-Host "=== [2/5] Building Rust Core (lanlink-core.exe) ===" -ForegroundColor Cyan
Push-Location $CoreDir
try {
    cargo test
    cargo build --release
} finally {
    Pop-Location
}

Write-Host "=== [3/5] Preparing Flutter Windows Runner ===" -ForegroundColor Cyan
Push-Location $AppDir
try {
    if (-not (Test-Path (Join-Path $AppDir "windows"))) {
        flutter create --platforms=windows --project-name lanlink_app .
    }
    $mainCpp = Join-Path $AppDir "windows\runner\main.cpp"
    if (Test-Path $mainCpp) {
        (Get-Content $mainCpp -Raw) -replace 'L"lanlink_app"', 'L"LanLink"' | Set-Content $mainCpp
    }

    flutter pub get
    flutter analyze --no-fatal-infos
    flutter test

    Write-Host "=== [4/5] Building Flutter Windows Release ===" -ForegroundColor Cyan
    flutter build windows --release
} finally {
    Pop-Location
}

Write-Host "=== [5/5] Packaging Portable Bundle ===" -ForegroundColor Cyan
if (Test-Path $DistDir) {
    Remove-Item -Recurse -Force $DistDir
}
New-Item -ItemType Directory -Force -Path $DistDir | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $DistDir "bin") | Out-Null

$FlutterRelease = Join-Path $AppDir "build\windows\x64\runner\Release"
Copy-Item -Path "$FlutterRelease\*" -Destination $DistDir -Recurse -Force
Copy-Item -Path (Join-Path $CoreDir "target\release\lanlink-core.exe") -Destination $DistDir -Force
Copy-Item -Path (Join-Path $BinDir "*") -Destination (Join-Path $DistDir "bin") -Force

$ZipPath = Join-Path $Root "dist\LanLink-windows-x64.zip"
if (Test-Path $ZipPath) { Remove-Item -Force $ZipPath }
Compress-Archive -Path "$DistDir\*" -DestinationPath $ZipPath -Force

Write-Host "Done! Portable package created at: $ZipPath" -ForegroundColor Green
