<#
.SYNOPSIS
    Downloads official EasyTier Windows x64 binaries (easytier-core.exe, easytier-cli.exe, wintun.dll)
    into the target directory.

.EXAMPLE
    .\scripts\download-easytier.ps1
    .\scripts\download-easytier.ps1 -Version "v2.2.4" -OutDir ".\bin"
#>
param(
    [string]$Version = "latest",
    [string]$OutDir = "$PSScriptRoot\..\bin",
    [string]$GithubMirror = ""
)

$ErrorActionPreference = "Stop"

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

$release = Invoke-RestMethod -Uri $apiUrl -Headers $headers
$asset = $release.assets | Where-Object { $_.name -match "easytier-windows-x86_64.*\.zip$" } | Select-Object -First 1

if (-not $asset) {
    throw "Could not find easytier-windows-x86_64*.zip asset in release $($release.tag_name)"
}

$downloadUrl = $asset.browser_download_url
if ($GithubMirror -ne "") {
    $downloadUrl = "$($GithubMirror.TrimEnd('/'))/$downloadUrl"
}

$tmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("easytier-dl-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $tmpDir | Out-Null
$zipPath = Join-Path $tmpDir $asset.name

try {
    Write-Host "[LanLink] Downloading $($asset.name) ($($release.tag_name)) ..." -ForegroundColor Cyan
    Invoke-WebRequest -Uri $downloadUrl -OutFile $zipPath -UseBasicParsing

    Write-Host "[LanLink] Extracting binaries ..." -ForegroundColor Cyan
    Expand-Archive -Path $zipPath -DestinationPath $tmpDir -Force

    $wanted = @("easytier-core.exe", "easytier-cli.exe", "wintun.dll")
    foreach ($file in $wanted) {
        $found = Get-ChildItem -Path $tmpDir -Recurse -Filter $file | Select-Object -First 1
        if ($found) {
            Copy-Item -Path $found.FullName -Destination (Join-Path $OutDir $file) -Force
            Write-Host "  -> Copied $file" -ForegroundColor Green
        } else {
            Write-Warning "  -> $file not found in archive"
        }
    }
}
finally {
    if (Test-Path $tmpDir) {
        Remove-Item -Recurse -Force $tmpDir
    }
}

Write-Host "[LanLink] EasyTier binaries ready in: $OutDir" -ForegroundColor Green
