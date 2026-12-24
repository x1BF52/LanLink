<#
.SYNOPSIS
    Downloads official EasyTier Windows x64 binaries (ALL .exe and .dll files including
    easytier-core.exe, easytier-cli.exe, wintun.dll, Packet.dll) into the target directory.

.EXAMPLE
    .\scripts\download-easytier.ps1
    .\scripts\download-easytier.ps1 -Version "v2.6.4" -OutDir ".\bin"
#>
param(
    [string]$Version = "v2.6.4",
    [string]$OutDir = "$PSScriptRoot\..\bin",
    [string]$GithubMirror = ""
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

$apiUrl = if ($Version -eq "latest") {
    "https://api.github.com/repos/EasyTier/EasyTier/releases/latest"
} else {
    "https://api.github.com/repos/EasyTier/EasyTier/releases/tags/$Version"
}

Write-Host "[LanLink] Querying EasyTier release metadata from $apiUrl ..." -ForegroundColor Cyan
$headers = @{ "User-Agent" = "LanLink-Builder" }
if ($env:GITHUB_TOKEN) {
    $headers["Authorization"] = "Bearer $($env:GITHUB_TOKEN)"
}

$release = Invoke-RestMethod -Uri $apiUrl -Headers $headers -TimeoutSec 120
$asset = $release.assets | Where-Object { $_.name -match "easytier-windows-x86_64.*\.zip$" } | Select-Object -First 1

if (-not $asset) {
    throw "Could not find easytier-windows-x86_64*.zip asset in release $($release.tag_name)"
}

$downloadUrl = $asset.browser_download_url
if ($GithubMirror -ne "") {
    if (-not $GithubMirror.StartsWith("https://", [System.StringComparison]::OrdinalIgnoreCase)) {
        throw "GithubMirror must use https:// (got: $GithubMirror)"
    }
    $downloadUrl = "$($GithubMirror.TrimEnd('/'))/$downloadUrl"
}

$tmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("easytier-dl-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $tmpDir | Out-Null
$zipPath = Join-Path $tmpDir $asset.name

try {
    Write-Host "[LanLink] Downloading $($asset.name) ($($release.tag_name)) ..." -ForegroundColor Cyan
    Invoke-WebRequest -Uri $downloadUrl -OutFile $zipPath -UseBasicParsing -TimeoutSec 120

    if (-not ($asset.digest -and $asset.digest -match '^sha256:([0-9a-fA-F]{64})$')) {
        throw "EasyTier release asset $($asset.name) is missing a valid sha256 digest from GitHub API; refusing unverified binary."
    }
    $apiSha = $Matches[1].ToLower()
    $pinnedShas = @{
        "v2.6.4" = "27af91e270e554709b048bd32327fefd2dfce5062ae1e8701af7550c6f525f84"
    }
    if ($pinnedShas.ContainsKey($release.tag_name)) {
        $expectedSha = $pinnedShas[$release.tag_name]
        if ($apiSha -ne $expectedSha) {
            throw "EasyTier $($release.tag_name) upstream digest drifted from pinned SHA-256! pinned=$expectedSha api=$apiSha"
        }
    } else {
        $expectedSha = $apiSha
    }
    $actualSha = (Get-FileHash -Path $zipPath -Algorithm SHA256).Hash.ToLower()
    if ($actualSha -ne $expectedSha) {
        throw "EasyTier SHA-256 mismatch! expected=$expectedSha actual=$actualSha"
    }
    Write-Host "[LanLink] Verified EasyTier archive SHA-256 ($expectedSha)" -ForegroundColor Green

    Write-Host "[LanLink] Extracting ALL EasyTier executables and runtime DLLs ..." -ForegroundColor Cyan
    Expand-Archive -Path $zipPath -DestinationPath $tmpDir -Force

    # Copy easytier-core.exe, easytier-cli.exe, and EVERY .dll (Packet.dll, wintun.dll, etc.)
    # Skips unused easytier-web*.exe (~45 MB) while guaranteeing zero 0xc0000135 missing-DLL errors.
    $keepExes = @("easytier-core.exe", "easytier-cli.exe")
    $binaries = Get-ChildItem -Path $tmpDir -Recurse -File | Where-Object {
        $_.Extension -eq ".dll" -or ($keepExes -contains $_.Name)
    }
    if (-not $binaries) {
        throw "No .exe or .dll files found in $($asset.name)"
    }
    foreach ($file in $binaries) {
        Copy-Item -Path $file.FullName -Destination (Join-Path $OutDir $file.Name) -Force
        Write-Host "  -> Copied $($file.Name) ($([Math]::Round($file.Length / 1KB, 1)) KB)" -ForegroundColor Green
    }

    $requiredFiles = @("easytier-core.exe", "easytier-cli.exe", "Packet.dll", "wintun.dll")
    foreach ($req in $requiredFiles) {
        $reqPath = Join-Path $OutDir $req
        if (-not (Test-Path $reqPath) -or (Get-Item $reqPath).Length -le 0) {
            throw "Missing required EasyTier runtime file after extraction: $req"
        }
    }
}
finally {
    if (Test-Path $tmpDir) {
        Remove-Item -Recurse -Force $tmpDir
    }
}

Write-Host "[LanLink] EasyTier binaries ready in: $OutDir" -ForegroundColor Green
