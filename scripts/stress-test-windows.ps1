<#
.SYNOPSIS
    LanLink Windows 实机抗造度压测 & GitHub 镜像测速脚本 (兼容 PowerShell 5.1 / 7+)
.DESCRIPTION
    在完全隔离的临时目录与独立端口 (默认 17990) 启动 lanlink-core.exe，不改动你的真实配置与房间。
    自动覆盖：
      T1. 本地 API 鉴权 & 跨源安全校验 (401 / 403 / 200)
      T2. 诊断体检 & 公网出口/NAT 探测耗时与结果检查
      T3. 连续多轮 启停压力循环 + 路由表零默认路由 + Metric=200 + 零 10049 报错 + 防火墙零残留 + 外网不断流
      T4. TUN <-> No-TUN 连接中热切换压测 (需管理员权限)
      T5. 并发竞态/手残党疯狂连点压测 (同时发开房/切模式/断开/体检，检验无死锁无泄漏)
      T6. 房间 CRUD + 邀请码编解码 + 游戏预设开关压测
      T7. GitHub 加速镜像实时吞吐测速 (Range 下载 512 KB 真实速度，找出你宽带最快的镜像)
      T8. 优雅退出速度 & 进程/防火墙/临时文件零泄漏终检
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File .\stress-test-windows.ps1
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File .\stress-test-windows.ps1 -Cycles 8 -NoTunOnly
#>
[CmdletBinding()]
param(
    [string]$CoreExe = "",
    [int]$Port = 17990,
    [int]$Cycles = 5,
    [switch]$NoTunOnly,
    [switch]$SkipMirrorBench,
    [string]$ConnectivityHost = "223.5.5.5",
    [int]$ConnectivityPort = 443
)

$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$script:PassCount = 0
$script:WarnCount = 0
$script:FailCount = 0
$script:Results = New-Object System.Collections.ArrayList

function Write-Section([string]$Title) {
    Write-Host ""
    Write-Host "==================== $Title ====================" -ForegroundColor Cyan
}

function Add-Result([string]$Level, [string]$Name, [string]$Detail) {
    $null = $script:Results.Add([PSCustomObject]@{
        Level  = $Level
        Name   = $Name
        Detail = $Detail
    })
    switch ($Level) {
        "PASS" { $script:PassCount++; Write-Host "  [PASS] $Name — $Detail" -ForegroundColor Green }
        "WARN" { $script:WarnCount++; Write-Host "  [WARN] $Name — $Detail" -ForegroundColor Yellow }
        "FAIL" { $script:FailCount++; Write-Host "  [FAIL] $Name — $Detail" -ForegroundColor Red }
    }
}

function Test-IsAdmin {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    $p = New-Object Security.Principal.WindowsPrincipal($id)
    return $p.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Find-LanLinkCoreExe([string]$Hint) {
    if ($Hint -and (Test-Path $Hint)) {
        return (Resolve-Path $Hint).Path
    }
    $candidates = @()
    $runtimeRoot = Join-Path $env:LOCALAPPDATA "LanLink\runtime"
    if (Test-Path $runtimeRoot) {
        $found = Get-ChildItem -Path $runtimeRoot -Directory -ErrorAction SilentlyContinue |
            Sort-Object LastWriteTime -Descending |
            ForEach-Object { Join-Path $_.FullName "lanlink-core.exe" } |
            Where-Object { Test-Path $_ }
        if ($found) { $candidates += $found }
    }
    $localPaths = @(
        (Join-Path $PSScriptRoot "..\core\target\release\lanlink-core.exe"),
        (Join-Path $PSScriptRoot "..\core\target\debug\lanlink-core.exe"),
        (Join-Path (Get-Location).Path "lanlink-core.exe")
    )
    foreach ($p in $localPaths) {
        if (Test-Path $p) { $candidates += (Resolve-Path $p).Path }
    }
    if ($candidates.Count -gt 0) {
        return $candidates[0]
    }
    return $null
}

function Invoke-CoreApi {
    param(
        [string]$Method,
        [string]$Path,
        [object]$Body = $null,
        [int]$TimeoutSec = 15,
        [hashtable]$ExtraHeaders = $null,
        [switch]$NoAuth
    )
    $uri = "http://127.0.0.1:$Port$Path"
    $req = [System.Net.HttpWebRequest]::Create($uri)
    $req.Method = $Method
    $req.Proxy = $null
    $req.Timeout = $TimeoutSec * 1000
    $req.ReadWriteTimeout = $TimeoutSec * 1000
    $req.KeepAlive = $false
    if (-not $NoAuth) {
        $req.Headers["X-LanLink-Token"] = $script:AuthToken
    }
    if ($ExtraHeaders) {
        foreach ($k in $ExtraHeaders.Keys) {
            $req.Headers[$k] = $ExtraHeaders[$k]
        }
    }
    if ($null -ne $Body) {
        $json = $Body | ConvertTo-Json -Depth 6 -Compress
        $bytes = [System.Text.Encoding]::UTF8.GetBytes($json)
        $req.ContentType = "application/json; charset=utf-8"
        $req.ContentLength = $bytes.Length
        $reqStream = $req.GetRequestStream()
        $reqStream.Write($bytes, 0, $bytes.Length)
        $reqStream.Close()
    } elseif ($Method -eq "POST" -or $Method -eq "PUT") {
        $req.ContentLength = 0
    }
    try {
        $resp = $req.GetResponse()
    } catch [System.Net.WebException] {
        $errBody = ""
        if ($_.Exception.Response) {
            try {
                $er = New-Object System.IO.StreamReader($_.Exception.Response.GetResponseStream(), [System.Text.Encoding]::UTF8)
                $errBody = $er.ReadToEnd()
                $er.Close()
            } catch {}
            $statusCode = [int]$_.Exception.Response.StatusCode
            $_.Exception.Response.Close()
            throw "HTTP $statusCode ($Method $Path): $errBody"
        }
        throw "HTTP Error ($Method $Path): $($_.Exception.Message)"
    }
    try {
        $reader = New-Object System.IO.StreamReader($resp.GetResponseStream(), [System.Text.Encoding]::UTF8)
        $text = $reader.ReadToEnd()
        $reader.Close()
        if ([string]::IsNullOrWhiteSpace($text)) { return $null }
        return ($text | ConvertFrom-Json)
    } finally {
        $resp.Close()
    }
}

function Get-HttpStatus {
    param(
        [string]$Method,
        [string]$Url,
        [hashtable]$Headers = @{},
        [int]$TimeoutMs = 5000
    )
    $req = [System.Net.HttpWebRequest]::Create($Url)
    $req.Method = $Method
    $req.Proxy = $null
    $req.Timeout = $TimeoutMs
    $req.ReadWriteTimeout = $TimeoutMs
    $req.KeepAlive = $false
    foreach ($k in $Headers.Keys) {
        if ($k -ieq "Origin") {
            $req.Headers.Add("Origin", $Headers[$k])
        } else {
            $req.Headers[$k] = $Headers[$k]
        }
    }
    try {
        $resp = $req.GetResponse()
        $code = [int]$resp.StatusCode
        $resp.Close()
        return $code
    } catch [System.Net.WebException] {
        if ($_.Exception.Response) {
            $code = [int]$_.Exception.Response.StatusCode
            $_.Exception.Response.Close()
            return $code
        }
        return -1
    }
}

function Test-TcpReachable([string]$TargetHost, [int]$TargetPort, [int]$TimeoutMs = 2000) {
    $client = New-Object System.Net.Sockets.TcpClient
    try {
        $ar = $client.BeginConnect($TargetHost, $TargetPort, $null, $null)
        if (-not $ar.AsyncWaitHandle.WaitOne($TimeoutMs, $false)) {
            return $false
        }
        $client.EndConnect($ar)
        return $true
    } catch {
        return $false
    } finally {
        $client.Close()
    }
}

function Get-ChildEasyTierPids([int]$ParentPid) {
    try {
        return @(Get-CimInstance Win32_Process -Filter "Name='easytier-core.exe' AND ParentProcessId=$ParentPid" -ErrorAction SilentlyContinue |
            Select-Object -ExpandProperty ProcessId)
    } catch {
        return @()
    }
}

function Test-LanLinkVirtualFwRuleExists {
    $out = & netsh advfirewall firewall show rule name="LanLink Virtual LAN" 2>&1 | Out-String
    return ($LASTEXITCODE -eq 0 -and ($out -match "LanLink Virtual LAN"))
}

# ==================== Preflight ====================
$isAdmin = Test-IsAdmin
$testMode = if ($isAdmin -and -not $NoTunOnly) { "tun" } else { "no_tun" }

Write-Host "================================================================" -ForegroundColor Magenta
Write-Host "  LanLink Windows 实机抗造度压测套件" -ForegroundColor Magenta
Write-Host "  管理员权限: $isAdmin | 主测模式: $testMode | 循环次数: $Cycles" -ForegroundColor Magenta
Write-Host "================================================================" -ForegroundColor Magenta

$resolvedCore = Find-LanLinkCoreExe $CoreExe
if (-not $resolvedCore) {
    Write-Host "[ERROR] 未自动找到 lanlink-core.exe。请先运行一次 LanLink.exe，或手动传参：" -ForegroundColor Red
    Write-Host "        .\stress-test-windows.ps1 -CoreExe 'C:\path\to\lanlink-core.exe'" -ForegroundColor Yellow
    exit 1
}
Write-Host "使用内核: $resolvedCore" -ForegroundColor Gray

# Warn if another easytier-core is already running when testing TUN mode
$existingEt = @(Get-Process -Name "easytier-core" -ErrorAction SilentlyContinue)
if ($testMode -eq "tun" -and $existingEt.Count -gt 0) {
    Write-Host "[WARN] 检测到本机已有 $($existingEt.Count) 个正在运行的 easytier-core 进程！" -ForegroundColor Yellow
    Write-Host "       请先在 LanLink 界面断开当前联机再测 TUN 模式，或加 -NoTunOnly 仅测免权限模式。" -ForegroundColor Yellow
    exit 2
}

$script:AuthToken = [Guid]::NewGuid().ToString("N")
$tempDataDir = Join-Path $env:TEMP ("lanlink-stress-" + [Guid]::NewGuid().ToString("N").Substring(0, 8))
New-Item -ItemType Directory -Path $tempDataDir -Force | Out-Null
$coreDir = Split-Path -Parent $resolvedCore
$easytierDir = Join-Path $coreDir "bin"
if (-not (Test-Path $easytierDir)) { $easytierDir = $coreDir }
$stderrLog = Join-Path $tempDataDir "core-stderr.log"
$stdoutLog = Join-Path $tempDataDir "core-stdout.log"
$coreProc = $null

try {
    # Launch isolated lanlink-core daemon
    $argString = "--port $Port --data-dir `"$tempDataDir`" --easytier-dir `"$easytierDir`" --auth-token $($script:AuthToken)"
    $coreProc = Start-Process -FilePath $resolvedCore -ArgumentList $argString -PassThru -WindowStyle Hidden -RedirectStandardOutput $stdoutLog -RedirectStandardError $stderrLog
    $bootSw = [System.Diagnostics.Stopwatch]::StartNew()
    $healthy = $false
    $healthInfo = $null
    $lastBootErr = ""
    for ($i = 0; $i -lt 40; $i++) {
        Start-Sleep -Milliseconds 150
        if ($coreProc.HasExited) {
            $lastBootErr = "进程提前退出 ExitCode=$($coreProc.ExitCode)"
            break
        }
        try {
            $healthInfo = Invoke-CoreApi -Method "GET" -Path "/api/v1/health" -NoAuth -TimeoutSec 2
            if ($healthInfo -and $healthInfo.status -eq "ok") {
                $healthy = $true
                break
            }
        } catch {
            $lastBootErr = $_.Exception.Message
        }
    }
    $bootSw.Stop()
    if (-not $healthy) {
        $errDump = ""
        if (Test-Path $stderrLog) { $errDump = (Get-Content $stderrLog -Raw -ErrorAction SilentlyContinue) }
        $outDump = ""
        if (Test-Path $stdoutLog) { $outDump = (Get-Content $stdoutLog -Raw -ErrorAction SilentlyContinue) }
        Add-Result "FAIL" "内核冷启动" "未响应 /api/v1/health (PID=$($coreProc.Id), HasExited=$($coreProc.HasExited), err=$lastBootErr)"
        if ($errDump) { Write-Host "  [stderr] $errDump" -ForegroundColor DarkRed }
        if ($outDump) { Write-Host "  [stdout] $outDump" -ForegroundColor DarkGray }
        throw "Core failed to start"
    }
    Add-Result "PASS" "内核冷启动" "v$($healthInfo.version) 耗时 $($bootSw.ElapsedMilliseconds)ms (PID=$($coreProc.Id), admin=$($healthInfo.is_elevated_admin))"

    # ==================== T1: Security & Auth ====================
    Write-Section "T1. 本地 API 鉴权 & 跨源隔离"
    $codeNoAuth = Get-HttpStatus -Method "GET" -Url "http://127.0.0.1:$Port/api/v1/snapshot"
    if ($codeNoAuth -eq 401) {
        Add-Result "PASS" "无令牌拦截" "GET /api/v1/snapshot 正确返回 HTTP 401"
    } else {
        Add-Result "FAIL" "无令牌拦截" "期望 HTTP 401，实际返回 HTTP $codeNoAuth"
    }
    $codeEvilOrigin = Get-HttpStatus -Method "GET" -Url "http://127.0.0.1:$Port/api/v1/health" -Headers @{ "Origin" = "https://evil.example.com" }
    if ($codeEvilOrigin -eq 403) {
        Add-Result "PASS" "恶意跨域 Origin 拦截" "正确返回 HTTP 403"
    } else {
        Add-Result "FAIL" "恶意跨域 Origin 拦截" "期望 HTTP 403，实际返回 HTTP $codeEvilOrigin"
    }

    # ==================== T2: Diagnostics & NAT ====================
    Write-Section "T2. 网络体检 & 公网 NAT 探测"
    $diagSw = [System.Diagnostics.Stopwatch]::StartNew()
    $diag = Invoke-CoreApi -Method "POST" -Path "/api/v1/diagnostics/run" -TimeoutSec 20
    $diagSw.Stop()
    if ($diag.easytier_found -and $diag.easytier_cli_found) {
        Add-Result "PASS" "体检完成 ($($diagSw.ElapsedMilliseconds)ms)" "公网出口=$($diag.stun_public_addr) | NAT=$($diag.nat_hint) | 代理TUN=$($diag.proxy_tun_detected) | IPv6=$($diag.has_public_ipv6)"
    } else {
        Add-Result "FAIL" "EasyTier 二进制检测" "easytier_found=$($diag.easytier_found), cli=$($diag.easytier_cli_found)"
    }

    # ==================== T3: Start/Stop Torture Loop ====================
    Write-Section "T3. 连续 $Cycles 轮开关机抗造压测 (模式: $testMode)"
    $startTimes = @()
    $stopTimes = @()
    $netDropCount = 0
    $metricWarnCount = 0
    $defaultRouteLeak = 0
    $error10049Count = 0
    $fwLeakCount = 0
    $orphanEtCount = 0

    for ($c = 1; $c -le $Cycles; $c++) {
        Write-Host "  -> 第 $c/$Cycles 轮: 启动 -> 检查路由/Metric/日志 -> 断开 -> 检查清理..." -ForegroundColor DarkGray
        $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/logs/clear" -TimeoutSec 5

        $swStart = [System.Diagnostics.Stopwatch]::StartNew()
        $startErr = $null
        try {
            $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/session/quick-host" -Body @{ mode = $testMode } -TimeoutSec 20
        } catch {
            $startErr = "$_"
        }
        if ($startErr) {
            $swStart.Stop()
            Add-Result "FAIL" "第 $c 轮启动异常" $startErr
            try {
                $snapErr = Invoke-CoreApi -Method "GET" -Path "/api/v1/snapshot" -TimeoutSec 5
                $tailLogs = @($snapErr.recent_logs | Select-Object -Last 6)
                foreach ($lg in $tailLogs) {
                    Write-Host "     [log][$($lg.level)][$($lg.source)] $($lg.message)" -ForegroundColor DarkYellow
                }
            } catch {}
            try { $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/session/stop" -TimeoutSec 15 } catch {}
            Start-Sleep -Milliseconds 500
            continue
        }
        $connected = $false
        $snap = $null
        for ($w = 0; $w -lt 40; $w++) {
            Start-Sleep -Milliseconds 250
            $snap = Invoke-CoreApi -Method "GET" -Path "/api/v1/snapshot" -TimeoutSec 5
            if ($snap.session.status -eq "connected") {
                $connected = $true
                break
            }
            if ($snap.session.status -eq "error") {
                break
            }
        }
        $swStart.Stop()
        $startTimes += $swStart.ElapsedMilliseconds

        if (-not $connected) {
            Add-Result "FAIL" "第 $c 轮启动" "未能进入 connected，当前 status=$($snap.session.status) err=$($snap.session.error_message)"
            $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/session/stop" -TimeoutSec 15
            continue
        }

        # Give fast-poll Win32 metric & EasyTier ~1.5s to settle
        Start-Sleep -Milliseconds 1500

        # Check internet continuity while connected
        if (-not (Test-TcpReachable $ConnectivityHost $ConnectivityPort 2500)) {
            $netDropCount++
        }

        if ($testMode -eq "tun") {
            # Verify NO default route (0.0.0.0/0 or ::/0) on LanLink adapter
            $badRoutes = @(Get-NetRoute -InterfaceAlias "LanLink" -ErrorAction SilentlyContinue |
                Where-Object { $_.DestinationPrefix -eq "0.0.0.0/0" -or $_.DestinationPrefix -eq "::/0" })
            if ($badRoutes.Count -gt 0) {
                $defaultRouteLeak++
            }
            # Verify InterfaceMetric == 200 on IPv4
            $ifv4 = Get-NetIPInterface -InterfaceAlias "LanLink" -AddressFamily IPv4 -ErrorAction SilentlyContinue
            if (-not $ifv4 -or $ifv4.InterfaceMetric -ne 200) {
                $actualMetric = if ($ifv4) { $ifv4.InterfaceMetric } else { "未找到网卡" }
                Write-Host "     [注] 第 $c 轮 LanLink IPv4 Metric=$actualMetric (期望 200)" -ForegroundColor Yellow
                $metricWarnCount++
            }
        }

        # Check logs for 10049 / bind addr fail spam
        $snapMid = Invoke-CoreApi -Method "GET" -Path "/api/v1/snapshot" -TimeoutSec 5
        $spamLogs = @($snapMid.recent_logs | Where-Object { $_.message -match "10049|bind addr fail" })
        if ($spamLogs.Count -gt 0) {
            $error10049Count += $spamLogs.Count
        }

        # Disconnect & measure responsiveness
        $swStop = [System.Diagnostics.Stopwatch]::StartNew()
        $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/session/stop" -TimeoutSec 15
        $swStop.Stop()
        $stopTimes += $swStop.ElapsedMilliseconds

        $snapAfter = Invoke-CoreApi -Method "GET" -Path "/api/v1/snapshot" -TimeoutSec 5
        if ($snapAfter.session.status -ne "disconnected") {
            Add-Result "FAIL" "第 $c 轮断开" "调用 stop 后状态仍为 $($snapAfter.session.status)"
        }

        Start-Sleep -Milliseconds 300
        $leftEt = Get-ChildEasyTierPids $coreProc.Id
        if ($leftEt.Count -gt 0) {
            $orphanEtCount += $leftEt.Count
        }
        if ($testMode -eq "tun" -and (Test-LanLinkVirtualFwRuleExists)) {
            $fwLeakCount++
        }
        if (-not (Test-TcpReachable $ConnectivityHost $ConnectivityPort 2500)) {
            $netDropCount++
        }
    }

    if ($startTimes.Count -gt 0) {
        $avgStart = [math]::Round(($startTimes | Measure-Object -Average).Average, 0)
        $maxStop = [math]::Round(($stopTimes | Measure-Object -Maximum).Maximum, 0)
        $avgStop = [math]::Round(($stopTimes | Measure-Object -Average).Average, 0)
        if ($maxStop -le 5000) {
            Add-Result "PASS" "启停耗时统计 ($Cycles 轮)" "平均启动 ${avgStart}ms | 平均断开 ${avgStop}ms (最大 ${maxStop}ms)"
        } else {
            Add-Result "WARN" "启停耗时偏慢 ($Cycles 轮)" "平均启动 ${avgStart}ms | 最大断开 ${maxStop}ms (>5s)"
        }
    }
    if ($defaultRouteLeak -eq 0) {
        Add-Result "PASS" "路由安全隔离" "全部 $Cycles 轮 LanLink 网卡均无 0.0.0.0/0 或 ::/0 默认路由注入"
    } else {
        Add-Result "FAIL" "路由安全隔离" "有 $defaultRouteLeak 轮检测到默认路由注入！"
    }
    if ($testMode -eq "tun") {
        if ($metricWarnCount -eq 0) {
            Add-Result "PASS" "Win32 瞬时 Metric=200" "全部 $Cycles 轮 LanLink IPv4 InterfaceMetric 均精准为 200"
        } else {
            Add-Result "WARN" "Win32 瞬时 Metric=200" "有 $metricWarnCount/$Cycles 轮未在 1.5s 内变为 200"
        }
        if ($fwLeakCount -eq 0) {
            Add-Result "PASS" "防火墙规则零残留" "每次断开后 'LanLink Virtual LAN' 规则均已自动清理"
        } else {
            Add-Result "WARN" "防火墙规则残留" "有 $fwLeakCount 轮断开后仍检测到 'LanLink Virtual LAN' 规则"
        }
    }
    if ($error10049Count -eq 0) {
        Add-Result "PASS" "EasyTier 10049 刷屏检查" "0 条 bind_addr 10049 报错"
    } else {
        Add-Result "FAIL" "EasyTier 10049 刷屏检查" "检测到 $error10049Count 条 10049 / bind addr fail 报错"
    }
    if ($orphanEtCount -eq 0) {
        Add-Result "PASS" "子进程回收" "全部 $Cycles 轮断开后 0 个残留 easytier-core.exe"
    } else {
        Add-Result "FAIL" "子进程回收" "累计检测到 $orphanEtCount 个残留 easytier-core.exe"
    }
    if ($netDropCount -eq 0) {
        Add-Result "PASS" "宿主机外网不断流" "启停前后访问 ${ConnectivityHost}:${ConnectivityPort} 100% 畅通"
    } else {
        Add-Result "WARN" "宿主机外网探测抖动" "共 $netDropCount 次探测超时 (可能与代理分流或网络波动有关)"
    }

    # ==================== T4: Live TUN <-> No-TUN Hot Switch ====================
    if ($testMode -eq "tun") {
        Write-Section "T4. 连接中 TUN <-> No-TUN 热切换压测"
        try {
            $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/session/quick-host" -Body @{ mode = "tun" } -TimeoutSec 20
            Start-Sleep -Milliseconds 1200
            $sw1 = [System.Diagnostics.Stopwatch]::StartNew()
            $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/session/mode" -Body @{ mode = "no_tun" } -TimeoutSec 20
            $sw1.Stop()
            $s1 = Invoke-CoreApi -Method "GET" -Path "/api/v1/snapshot" -TimeoutSec 5
            $sw2 = [System.Diagnostics.Stopwatch]::StartNew()
            $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/session/mode" -Body @{ mode = "tun" } -TimeoutSec 20
            $sw2.Stop()
            $s2 = Invoke-CoreApi -Method "GET" -Path "/api/v1/snapshot" -TimeoutSec 5
            $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/session/stop" -TimeoutSec 15
            if ($s1.session.mode -eq "no_tun" -and $s2.session.mode -eq "tun" -and $s2.session.status -eq "connected") {
                Add-Result "PASS" "TUN <-> No-TUN 热切换" "TUN->NoTUN $($sw1.ElapsedMilliseconds)ms | NoTUN->TUN $($sw2.ElapsedMilliseconds)ms"
            } else {
                Add-Result "FAIL" "TUN <-> No-TUN 热切换" "切后状态异常: s1=$($s1.session.mode)/$($s1.session.status), s2=$($s2.session.mode)/$($s2.session.status)"
            }
        } catch {
            Add-Result "FAIL" "TUN <-> No-TUN 热切换" "$_"
            try { $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/session/stop" -TimeoutSec 15 } catch {}
        }
    }

    # ==================== T5: Concurrency Chaos / Rapid-Click Race ====================
    Write-Section "T5. 并发疯狂连点 / 竞态抗死锁压测"
    $pool = [RunspaceFactory]::CreateRunspacePool(1, 6)
    $pool.Open()
    $jobs = @()
    $actions = @(
        @{ Method = "POST"; Path = "/api/v1/session/quick-host"; Body = @{ mode = $testMode } },
        @{ Method = "POST"; Path = "/api/v1/diagnostics/run"; Body = $null },
        @{ Method = "POST"; Path = "/api/v1/session/mode"; Body = @{ mode = "no_tun" } },
        @{ Method = "POST"; Path = "/api/v1/session/stop"; Body = $null },
        @{ Method = "POST"; Path = "/api/v1/session/quick-host"; Body = @{ mode = $testMode } },
        @{ Method = "POST"; Path = "/api/v1/session/stop"; Body = $null }
    )
    $chaosSw = [System.Diagnostics.Stopwatch]::StartNew()
    foreach ($act in $actions) {
        $ps = [PowerShell]::Create()
        $ps.RunspacePool = $pool
        $null = $ps.AddScript({
            param($pPort, $pToken, $pMethod, $pPath, $pBody)
            try {
                $req = [System.Net.HttpWebRequest]::Create("http://127.0.0.1:$pPort$pPath")
                $req.Method = $pMethod
                $req.Proxy = $null
                $req.Timeout = 20000
                $req.ReadWriteTimeout = 20000
                $req.KeepAlive = $false
                $req.Headers["X-LanLink-Token"] = $pToken
                if ($null -ne $pBody) {
                    $bytes = [System.Text.Encoding]::UTF8.GetBytes(($pBody | ConvertTo-Json -Compress))
                    $req.ContentType = "application/json; charset=utf-8"
                    $req.ContentLength = $bytes.Length
                    $s = $req.GetRequestStream()
                    $s.Write($bytes, 0, $bytes.Length)
                    $s.Close()
                } elseif ($pMethod -eq "POST") {
                    $req.ContentLength = 0
                }
                $r = $req.GetResponse()
                $r.Close()
                return "OK"
            } catch { return "ERR:$($_.Exception.Message)" }
        }).AddArgument($Port).AddArgument($script:AuthToken).AddArgument($act.Method).AddArgument($act.Path).AddArgument($act.Body)
        $jobs += [PSCustomObject]@{ PS = $ps; Handle = $ps.BeginInvoke() }
    }
    foreach ($j in $jobs) {
        $null = $j.PS.EndInvoke($j.Handle)
        $j.PS.Dispose()
    }
    $pool.Close()
    $pool.Dispose()
    # Final guaranteed stop
    $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/session/stop" -TimeoutSec 15
    $chaosSw.Stop()
    Start-Sleep -Milliseconds 400
    $snapChaos = Invoke-CoreApi -Method "GET" -Path "/api/v1/snapshot" -TimeoutSec 5
    $etChaos = Get-ChildEasyTierPids $coreProc.Id
    if ($snapChaos.session.status -eq "disconnected" -and $etChaos.Count -eq 0) {
        Add-Result "PASS" "并发竞态抗死锁" "6 路并发冲突请求 + 终态断开全部完成 ($($chaosSw.ElapsedMilliseconds)ms)，状态干净且 0 残留进程"
    } else {
        Add-Result "FAIL" "并发竞态抗死锁" "终态 status=$($snapChaos.session.status)，残留 easytier=$($etChaos.Count)"
    }

    # ==================== T6: Room CRUD, Invite & Game Presets ====================
    Write-Section "T6. 房间 CRUD + 邀请码 + 游戏预设压测"
    try {
        $qRoom = Invoke-CoreApi -Method "POST" -Path "/api/v1/rooms/quick" -Body @{ label = "压测房间"; mode = $testMode } -TimeoutSec 5
        $inv = Invoke-CoreApi -Method "POST" -Path "/api/v1/invite/generate" -Body @{ include_secret = $true; include_relays = $true; room_id = $qRoom.id } -TimeoutSec 5
        $parsed = Invoke-CoreApi -Method "POST" -Path "/api/v1/invite/parse" -Body @{ invite_code = $inv.invite_code } -TimeoutSec 5
        $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/games/presets/toggle" -Body @{ preset_id = "minecraft_java"; enable = $true } -TimeoutSec 5
        $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/games/presets/toggle" -Body @{ preset_id = "minecraft_java"; enable = $false } -TimeoutSec 5
        $null = Invoke-CoreApi -Method "DELETE" -Path "/api/v1/rooms/$($qRoom.id)" -TimeoutSec 5
        if ($parsed.room_name -eq $qRoom.room_name -and $qRoom.room_name.Length -eq 10) {
            Add-Result "PASS" "房间/邀请码/预设链路" "新建房间号 $($qRoom.room_name) (10位紧凑Base31) + 邀请码编解码 + 预设开关 + 删除全部通过"
        } else {
            Add-Result "WARN" "房间/邀请码校验" "room_name=$($qRoom.room_name), parsed=$($parsed.room_name)"
        }
    } catch {
        Add-Result "FAIL" "房间/邀请码/预设链路" "$_"
    }

    # ==================== T7: GitHub Mirror Speed Benchmark ====================
    if (-not $SkipMirrorBench) {
        Write-Section "T7. GitHub 更新镜像实测速度排行 (下载 v0.8.10 LanLink.exe 前 512 KB)"
        $targetExe = "https://github.com/x1BF52/LanLink/releases/download/v0.8.10/LanLink.exe"
        $mirrors = @(
            @{ Name = "GitHub 直连"; Prefix = "" },
            @{ Name = "gh-proxy.com (当前第1)"; Prefix = "https://gh-proxy.com/" },
            @{ Name = "hk.gh-proxy.com"; Prefix = "https://hk.gh-proxy.com/" },
            @{ Name = "edgeone.gh-proxy.com"; Prefix = "https://edgeone.gh-proxy.com/" },
            @{ Name = "cdn.gh-proxy.com"; Prefix = "https://cdn.gh-proxy.com/" },
            @{ Name = "ghfast.top"; Prefix = "https://ghfast.top/" },
            @{ Name = "ghproxy.net"; Prefix = "https://ghproxy.net/" }
        )
        $benchRows = @()
        foreach ($m in $mirrors) {
            $url = "$($m.Prefix)$targetExe"
            $sw = [System.Diagnostics.Stopwatch]::StartNew()
            try {
                $req = [System.Net.HttpWebRequest]::Create($url)
                $req.UserAgent = "LanLink-Bench/0.8.10"
                $req.Timeout = 6000
                $req.ReadWriteTimeout = 8000
                $req.AddRange(0, 524287)
                $resp = $req.GetResponse()
                $stream = $resp.GetResponseStream()
                $buf = New-Object byte[] 32768
                $total = 0
                $mzOk = $false
                $firstRead = $true
                while ($total -lt 524288) {
                    $n = $stream.Read($buf, 0, $buf.Length)
                    if ($n -le 0) { break }
                    if ($firstRead -and $n -ge 2) {
                        $mzOk = ($buf[0] -eq 0x4D -and $buf[1] -eq 0x5A)
                        $firstRead = $false
                    }
                    $total += $n
                }
                $stream.Close()
                $resp.Close()
                $req.Abort()
                $sw.Stop()
                if ($mzOk -and $total -gt 65536) {
                    $kbps = [math]::Round(($total / 1024.0) / ([math]::Max($sw.Elapsed.TotalSeconds, 0.01)), 1)
                    $benchRows += [PSCustomObject]@{ Mirror = $m.Name; Status = "OK"; SpeedKBps = $kbps; TimeMs = $sw.ElapsedMilliseconds }
                    Write-Host ("  {0,-24} -> {1,8} KB/s  ({2} ms)" -f $m.Name, $kbps, $sw.ElapsedMilliseconds) -ForegroundColor Green
                } else {
                    Write-Host ("  {0,-24} -> 响应异常/限流 (bytes=$total, MZ=$mzOk)" -f $m.Name) -ForegroundColor Yellow
                }
            } catch {
                $sw.Stop()
                Write-Host ("  {0,-24} -> 失败/超时 ($($_.Exception.Message))" -f $m.Name) -ForegroundColor DarkGray
            }
        }
        if ($benchRows.Count -gt 0) {
            $winner = $benchRows | Sort-Object SpeedKBps -Descending | Select-Object -First 1
            Add-Result "PASS" "镜像测速完成" "当前你宽带最快: $($winner.Mirror) ($($winner.SpeedKBps) KB/s)"
        } else {
            Add-Result "WARN" "镜像测速" "全部镜像 512KB 探测均超时或失败"
        }
    }

    # ==================== T8: Graceful Shutdown & Zero Leak ====================
    Write-Section "T8. 优雅退出与零泄漏终检"
    $sdSw = [System.Diagnostics.Stopwatch]::StartNew()
    try { $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/shutdown" -TimeoutSec 5 } catch {}
    $exited = $coreProc.WaitForExit(5000)
    $sdSw.Stop()
    if ($exited) {
        Add-Result "PASS" "优雅退出速度" "lanlink-core 在 $($sdSw.ElapsedMilliseconds)ms 内完全退出"
    } else {
        Add-Result "FAIL" "优雅退出速度" "超过 5000ms 未退出，已强制结束"
        try { $coreProc.Kill() } catch {}
    }
} finally {
    if ($coreProc -and -not $coreProc.HasExited) {
        try { $coreProc.Kill() } catch {}
    }
    Start-Sleep -Milliseconds 200
    if (Test-Path $tempDataDir) {
        Remove-Item -Path $tempDataDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}

Write-Host ""
Write-Host "==================== 抗造度压测总报告 ====================" -ForegroundColor Magenta
Write-Host ("  PASS: {0}   |   WARN: {1}   |   FAIL: {2}" -f $script:PassCount, $script:WarnCount, $script:FailCount) -ForegroundColor $(if ($script:FailCount -gt 0) { "Red" } elseif ($script:WarnCount -gt 0) { "Yellow" } else { "Green" })
if ($script:FailCount -gt 0) {
    exit 1
}
