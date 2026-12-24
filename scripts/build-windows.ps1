<#
.SYNOPSIS
    One-click local Windows release builder for LanLink:
    Produces BOTH portable ZIP (dist\LanLink-windows-x64.zip) and single-file SFX exe (dist\LanLink.exe).
#>
$ErrorActionPreference = "Stop"

$Root = Resolve-Path "$PSScriptRoot\.."
$CoreDir = Join-Path $Root "core"
$AppDir = Join-Path $Root "app"
$LauncherDir = Join-Path $Root "launcher"
$BinDir = Join-Path $Root "bin"
$DistDir = Join-Path $Root "dist\LanLink-windows-x64"

function Invoke-Checked {
    param([string]$Label, [scriptblock]$Command)
    $global:LASTEXITCODE = 0
    & $Command
    if ($LASTEXITCODE -ne 0) {
        throw "Step failed ($Label) with exit code $LASTEXITCODE"
    }
}

function Test-EasyTierReady {
    param([string]$Dir)
    foreach ($f in @("easytier-core.exe", "easytier-cli.exe", "Packet.dll", "wintun.dll")) {
        $p = Join-Path $Dir $f
        if (-not (Test-Path $p -PathType Leaf)) { return $false }
        if ((Get-Item $p).Length -le 0) { return $false }
    }
    return $true
}

Write-Host "=== [1/6] Checking EasyTier binaries (including Packet.dll & wintun.dll) ===" -ForegroundColor Cyan
if (-not (Test-EasyTierReady $BinDir)) {
    & (Join-Path $PSScriptRoot "download-easytier.ps1") -OutDir $BinDir
    if (-not (Test-EasyTierReady $BinDir)) {
        throw "EasyTier binaries incomplete in $BinDir (require non-empty easytier-core.exe, Packet.dll, wintun.dll)"
    }
}

Write-Host "=== [2/6] Building Rust Core (lanlink-core.exe) ===" -ForegroundColor Cyan
Push-Location $CoreDir
try {
    Invoke-Checked "cargo test" { cargo test --locked }
    Invoke-Checked "cargo build --release" { cargo build --release --locked }
} finally {
    Pop-Location
}

Write-Host "=== [3/6] Preparing Flutter Windows Runner ===" -ForegroundColor Cyan
Push-Location $AppDir
try {
    if (-not (Test-Path (Join-Path $AppDir "windows"))) {
        Invoke-Checked "flutter create" { flutter create --platforms=windows --project-name lanlink_app . }
    }
    $iconSrc = Join-Path $Root "assets\app_icon.ico"
    $iconDst = Join-Path $AppDir "windows\runner\resources\app_icon.ico"
    if (Test-Path $iconSrc) {
        Copy-Item -Path $iconSrc -Destination $iconDst -Force
    }
    $mainCpp = Join-Path $AppDir "windows\runner\main.cpp"
    if (Test-Path $mainCpp) {
        $cpp = [System.IO.File]::ReadAllText($mainCpp, [System.Text.Encoding]::UTF8)
        $cpp = $cpp -replace 'L"lanlink_app"', 'L"LanLink"'
        $cpp = $cpp -replace 'Win32Window::Size size\(1280, 720\)', 'Win32Window::Size size(960, 680)'
        [System.IO.File]::WriteAllText($mainCpp, $cpp, [System.Text.UTF8Encoding]::new($false))
    }

    Invoke-Checked "flutter pub get" { flutter pub get }
    Invoke-Checked "flutter analyze" { flutter analyze --no-fatal-infos }
    Invoke-Checked "flutter test" { flutter test }

    Write-Host "=== [4/6] Building Flutter Windows Release ===" -ForegroundColor Cyan
    Invoke-Checked "flutter build windows" { flutter build windows --release }
} finally {
    Pop-Location
}

Write-Host "=== [5/6] Packaging Portable Bundle ZIP ===" -ForegroundColor Cyan
if (Test-Path $DistDir) {
    Remove-Item -Recurse -Force $DistDir
}
New-Item -ItemType Directory -Force -Path $DistDir | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $DistDir "bin") | Out-Null

$FlutterRelease = Join-Path $AppDir "build\windows\x64\runner\Release"
Copy-Item -Path "$FlutterRelease\*" -Destination $DistDir -Recurse -Force
Copy-Item -Path (Join-Path $CoreDir "target\release\lanlink-core.exe") -Destination $DistDir -Force
Copy-Item -Path (Join-Path $BinDir "*") -Destination (Join-Path $DistDir "bin") -Force
$RequiredLicenseFiles = @(
    "LICENSE",
    "THIRD_PARTY_NOTICES.md",
    "licenses\LGPL-3.0.txt",
    "licenses\GPL-3.0.txt",
    "licenses\GPL-2.0.txt"
)
foreach ($noticeFile in $RequiredLicenseFiles) {
    $srcNotice = Join-Path $Root $noticeFile
    if (-not (Test-Path $srcNotice -PathType Leaf)) {
        throw "Missing required license/notice file: $srcNotice"
    }
}
Copy-Item -Path (Join-Path $Root "LICENSE"), (Join-Path $Root "THIRD_PARTY_NOTICES.md") -Destination $DistDir -Force
Copy-Item -Path (Join-Path $Root "licenses") -Destination (Join-Path $DistDir "licenses") -Recurse -Force

$ZipPath = Join-Path $Root "dist\LanLink-windows-x64.zip"
if (Test-Path $ZipPath) { Remove-Item -Force $ZipPath }
Compress-Archive -Path "$DistDir\*" -DestinationPath $ZipPath -Force

Write-Host "=== [6/6] Building Single-File Portable Launcher (dist\LanLink.exe) ===" -ForegroundColor Cyan
Push-Location $LauncherDir
try {
    $env:LANLINK_PAYLOAD_ZIP = $ZipPath
    Invoke-Checked "launcher cargo build" { cargo build --release --locked }
    Copy-Item -Path (Join-Path $LauncherDir "target\release\lanlink-launcher.exe") -Destination (Join-Path $Root "dist\LanLink.exe") -Force
} finally {
    Remove-Item Env:\LANLINK_PAYLOAD_ZIP -ErrorAction SilentlyContinue
    Pop-Location
}

Write-Host "Done! Artifacts created:" -ForegroundColor Green
Write-Host "  - Single-file EXE: $(Join-Path $Root 'dist\LanLink.exe')" -ForegroundColor Green
Write-Host "  - Portable ZIP:    $ZipPath" -ForegroundColor Green
