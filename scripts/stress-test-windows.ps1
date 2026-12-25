<#
.SYNOPSIS
    LanLink Windows 实机全链路压测 & 新增特性验证脚本 (兼容 PowerShell 5.1 / 7+)
.DESCRIPTION
    在完全隔离的临时目录与独立端口 (默认 17990) 启动 lanlink-core.exe，绝不改动你的真实配置与房间。
    自动覆盖 13 大项（含安全/稳定性加固项）：
      T1.  API 鉴权 + 跨源隔离 + REST 禁 Query Token + 畸形 JSON 拒收(400) + 256KB 包体上限(413) + 端口测试 SSRF 防护
      T2.  网络体检 & 公网出口/NAT 探测耗时与版本核验
      T3.  连续多轮开关机压测：路由零默认注入 + Metric=200 + 零 10049 + 零 os error 6 + 防火墙零残留 + 外网不断流
      T4.  连接中 TUN <-> No-TUN 热切换压测 (需管理员权限)
      T5.  并发疯狂连点 / 竞态抗死锁压测 (6 路冲突请求 + 零残留)
      T6.  房间 CRUD + 邀请码编解码 + 恶意邀请码过滤(127.0.0.1/169.254/公网VIP/隐形BiDi字符) + 端口转发防占内核端口 + 非激活房编辑不劫持
      T7.  GitHub 加速镜像全量测速 (206 Range 支持度 + 速率排行) + 在线更新检查 & Ed25519 统一签名产物核验
      T8.  [新增] WebSocket (/api/v1/ws) 实时首包快照 + 事件推送 + 无令牌拒绝
      T9.  [新增] 通用局域网广播转发 (Broadcast Relay)：No-TUN 拒绝 + TUN 实绑端口 + 16 端口上限截断 + 关闭释放
      T10. [新增] 文明 6 可选插件 (Civ VI Add-on)：默认零开销关闭 + 热开启/端口绑定 + 探针动作 + 关闭释放
      T11. [新增] 中继节点 (Relays)：非法协议/注入拦截 + 添加 + Ping 测速 + 开关 + 删除
      T12. [新增] updates/ 过期垃圾自动清理（保当前版/删旧版）+ 父进程看门狗 (Parent-PID Watchdog) 实机自动回收
      T13. 优雅退出速度 & 进程/防火墙/临时文件零泄漏终检
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File .\stress-test-windows.ps1
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File .\stress-test-windows.ps1 -Cycles 6 -NoTunOnly
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File .\stress-test-windows.ps1 -SkipMirrorBench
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

function Invoke-CoreApiRaw {
    param(
        [string]$Method,
        [string]$Path,
        [object]$RawBody = $null,
        [int]$TimeoutSec = 15,
        [hashtable]$ExtraHeaders = $null,
        [switch]$NoAuth,
        [int]$TargetPort = 0
    )
    $usePort = if ($TargetPort -gt 0) { $TargetPort } else { $Port }
    $uri = "http://127.0.0.1:$usePort$Path"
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
            if ($k -ieq "Origin") {
                $req.Headers.Add("Origin", $ExtraHeaders[$k])
            } else {
                $req.Headers[$k] = $ExtraHeaders[$k]
            }
        }
    }
    if ($null -ne $RawBody -and $Method -ne "GET" -and $Method -ne "HEAD" -and $Method -ne "DELETE") {
        $bytes = [System.Text.Encoding]::UTF8.GetBytes([string]$RawBody)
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
        $code = [int]$resp.StatusCode
        $sr = New-Object System.IO.StreamReader($resp.GetResponseStream(), [System.Text.Encoding]::UTF8)
        $text = $sr.ReadToEnd()
        $sr.Close()
        $resp.Close()
        return [PSCustomObject]@{ StatusCode = $code; Text = $text }
    } catch [System.Net.WebException] {
        $code = -1
        $errBody = ""
        if ($_.Exception.Response) {
            try {
                $code = [int]$_.Exception.Response.StatusCode
                $sr = New-Object System.IO.StreamReader($_.Exception.Response.GetResponseStream(), [System.Text.Encoding]::UTF8)
                $errBody = $sr.ReadToEnd()
                $sr.Close()
                $_.Exception.Response.Close()
            } catch {}
        } else {
            $errBody = "$($_.Exception.Status): $($_.Exception.Message)"
        }
        return [PSCustomObject]@{ StatusCode = $code; Text = $errBody }
    }
}

function Invoke-CoreApi {
    param(
        [string]$Method,
        [string]$Path,
        [object]$Body = $null,
        [int]$TimeoutSec = 15,
        [hashtable]$ExtraHeaders = $null,
        [switch]$NoAuth,
        [int]$TargetPort = 0
    )
    $rawJson = if ($null -ne $Body) { $Body | ConvertTo-Json -Depth 6 -Compress } else { $null }
    $res = Invoke-CoreApiRaw -Method $Method -Path $Path -RawBody $rawJson -TimeoutSec $TimeoutSec -ExtraHeaders $ExtraHeaders -NoAuth:$NoAuth -TargetPort $TargetPort
    if ($res.StatusCode -lt 200 -or $res.StatusCode -ge 300) {
        throw "HTTP $($res.StatusCode) $Method ${Path}: $($res.Text)"
    }
    if ([string]::IsNullOrWhiteSpace($res.Text)) { return $null }
    return ($res.Text | ConvertFrom-Json)
}

function ConvertTo-Base64Url([byte[]]$Bytes) {
    return [Convert]::ToBase64String($Bytes).TrimEnd('=').Replace('+', '-').Replace('/', '_')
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
    $out = & netsh advfirewall firewall show rule name=all 2>&1 | Out-String
    return ($LASTEXITCODE -eq 0 -and ($out -match "LanLink Virtual LAN"))
}

# ==================== Preflight ====================
$isAdmin = Test-IsAdmin
$testMode = if ($isAdmin -and -not $NoTunOnly) { "tun" } else { "no_tun" }

Write-Host "================================================================" -ForegroundColor Magenta
Write-Host "  LanLink Windows 实机全链路压测套件 (T1 ~ T13)" -ForegroundColor Magenta
Write-Host "  管理员权限: $isAdmin | 主测模式: $testMode | 开关机循环: $Cycles 轮" -ForegroundColor Magenta
Write-Host "================================================================" -ForegroundColor Magenta

$resolvedCore = Find-LanLinkCoreExe $CoreExe
if (-not $resolvedCore) {
    Write-Host "[ERROR] 未自动找到 lanlink-core.exe。请先运行一次 LanLink.exe，或手动传参：" -ForegroundColor Red
    Write-Host "        .\stress-test-windows.ps1 -CoreExe 'C:\path\to\lanlink-core.exe'" -ForegroundColor Yellow
    exit 1
}
Write-Host "使用内核: $resolvedCore" -ForegroundColor Gray

$existingEt = @(Get-Process -Name "easytier-core" -ErrorAction SilentlyContinue)
if ($testMode -eq "tun" -and $existingEt.Count -gt 0) {
    Write-Host "[WARN] 检测到本机已有 $($existingEt.Count) 个正在运行的 easytier-core 进程！" -ForegroundColor Yellow
    Write-Host "       请先在 LanLink 界面断开当前联机再测 TUN 模式，或加 -NoTunOnly 仅测免权限模式。" -ForegroundColor Yellow
    exit 2
}

$script:AuthToken = [Guid]::NewGuid().ToString("N")
$tempDataDir = Join-Path $env:TEMP ("lanlink-stress-" + [Guid]::NewGuid().ToString("N").Substring(0, 8))
New-Item -ItemType Directory -Path $tempDataDir -Force | Out-Null

# Pre-seed stale update artifacts BEFORE core starts so T12 can verify startup auto-cleanup!
$updatesDir = Join-Path $tempDataDir "updates"
New-Item -ItemType Directory -Path $updatesDir -Force | Out-Null
$staleExe = Join-Path $updatesDir "LanLink-v0.0.1.exe"
$stalePart = Join-Path $updatesDir "LanLink-v0.0.1.exe.part"
$stalePs1 = Join-Path $updatesDir "apply-update-stale.ps1"
$detectedVer = ""
try {
    $verOut = (& $resolvedCore --version 2>&1 | Out-String).Trim()
    if ($verOut -match "(\d+\.\d+\.\d+)") { $detectedVer = $Matches[1] }
} catch {}
$keepCurVer = if ($detectedVer) { $detectedVer } else { "0.10.1" }
$keepCurExe = Join-Path $updatesDir "LanLink-v$keepCurVer.exe"
foreach ($f in @($staleExe, $stalePart, $stalePs1, $keepCurExe)) {
    [System.IO.File]::WriteAllText($f, "dummy")
    (Get-Item $f).LastWriteTime = (Get-Date).AddMinutes(-15)
}

$coreDir = Split-Path -Parent $resolvedCore
$easytierDir = Join-Path $coreDir "bin"
if (-not (Test-Path $easytierDir)) { $easytierDir = $coreDir }
$stderrLog = Join-Path $tempDataDir "core-stderr.log"
$stdoutLog = Join-Path $tempDataDir "core-stdout.log"
$coreProc = $null

function Write-CoreCrashDiagnostics([string]$Context) {
    if ($coreProc) {
        $exited = $coreProc.HasExited
        $ec = if ($exited) { $coreProc.ExitCode } else { "running" }
        Write-Host "  [DIAG][$Context] coreProc HasExited=$exited ExitCode=$ec" -ForegroundColor DarkYellow
        if ($exited) {
            if (Test-Path $stdoutLog) {
                Write-Host "  --- core-stdout.log (last 20 lines) ---" -ForegroundColor DarkGray
                Get-Content $stdoutLog -Tail 20 -ErrorAction SilentlyContinue | ForEach-Object { Write-Host "    $_" -ForegroundColor DarkGray }
            }
            if (Test-Path $stderrLog) {
                $errLines = @(Get-Content $stderrLog -Tail 20 -ErrorAction SilentlyContinue)
                if ($errLines.Count -gt 0) {
                    Write-Host "  --- core-stderr.log (last 20 lines) ---" -ForegroundColor DarkRed
                    $errLines | ForEach-Object { Write-Host "    $_" -ForegroundColor DarkRed }
                }
            }
        }
    }
}

$prevOfflineEnv = $env:LANLINK_OFFLINE_TEST
$env:LANLINK_OFFLINE_TEST = "1"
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
        $errDump = if (Test-Path $stderrLog) { Get-Content $stderrLog -Raw -ErrorAction SilentlyContinue } else { "" }
        $outDump = if (Test-Path $stdoutLog) { Get-Content $stdoutLog -Raw -ErrorAction SilentlyContinue } else { "" }
        Add-Result "FAIL" "内核冷启动" "未响应 /api/v1/health (PID=$($coreProc.Id), HasExited=$($coreProc.HasExited), err=$lastBootErr)"
        if ($errDump) { Write-Host "  [stderr] $errDump" -ForegroundColor DarkRed }
        if ($outDump) { Write-Host "  [stdout] $outDump" -ForegroundColor DarkGray }
        throw "Core failed to start"
    }
    $coreVer = "$($healthInfo.version)"
    Add-Result "PASS" "内核冷启动" "v$coreVer 耗时 $($bootSw.ElapsedMilliseconds)ms (PID=$($coreProc.Id), admin=$($healthInfo.is_elevated_admin))"

    # ==================== T1: Security, Auth & Input Hardening ====================
    Write-Section "T1. API 鉴权、跨源隔离与安全加固"
    $rNoAuth = Invoke-CoreApiRaw -Method "GET" -Path "/api/v1/snapshot" -NoAuth
    if ($rNoAuth.StatusCode -eq 401) {
        Add-Result "PASS" "无令牌拦截" "GET /api/v1/snapshot 正确返回 HTTP 401"
    } else {
        Add-Result "FAIL" "无令牌拦截" "期望 HTTP 401，实际返回 HTTP $($rNoAuth.StatusCode)"
    }

    $rQueryRest = Invoke-CoreApiRaw -Method "GET" -Path "/api/v1/snapshot?token=$($script:AuthToken)" -NoAuth
    if ($rQueryRest.StatusCode -eq 401) {
        Add-Result "PASS" "REST 禁用 URL Query Token" "GET /api/v1/snapshot?token=... 正确返回 HTTP 401（仅 /api/v1/ws 放行）"
    } else {
        Add-Result "FAIL" "REST 禁用 URL Query Token" "期望 HTTP 401，实际返回 HTTP $($rQueryRest.StatusCode)"
    }

    $rEvilOrigin = Invoke-CoreApiRaw -Method "GET" -Path "/api/v1/health" -NoAuth -ExtraHeaders @{ "Origin" = "https://evil.example.com" }
    if ($rEvilOrigin.StatusCode -eq 403) {
        Add-Result "PASS" "恶意跨域 Origin 拦截" "正确返回 HTTP 403"
    } else {
        Add-Result "FAIL" "恶意跨域 Origin 拦截" "期望 HTTP 403，实际返回 HTTP $($rEvilOrigin.StatusCode)"
    }

    $rBadJson = Invoke-CoreApiRaw -Method "POST" -Path "/api/v1/session/quick-host" -RawBody "{broken_json"
    if ($rBadJson.StatusCode -eq 400) {
        Add-Result "PASS" "畸形 JSON 拒绝(不回落默认 TUN)" "POST /api/v1/session/quick-host 传坏 JSON 正确返回 HTTP 400"
    } else {
        Add-Result "FAIL" "畸形 JSON 拒绝" "期望 HTTP 400，实际返回 HTTP $($rBadJson.StatusCode)"
    }

    $bigPayload = '{"label":"' + ('A' * 280000) + '"}'
    $rBig = Invoke-CoreApiRaw -Method "POST" -Path "/api/v1/rooms/quick" -RawBody $bigPayload
    if ($rBig.StatusCode -eq 413) {
        Add-Result "PASS" "256KB 请求体上限拦截" "发送 280KB JSON 正确返回 HTTP 413 Payload Too Large"
    } else {
        Add-Result "FAIL" "256KB 请求体上限拦截" "期望 HTTP 413，实际返回 HTTP $($rBig.StatusCode)"
    }

    $ssrfRes = Invoke-CoreApi -Method "POST" -Path "/api/v1/diagnostics/test-port" -Body @{ target_ip = "8.8.8.8"; port = 53; protocol = "tcp" } -TimeoutSec 5
    if ($ssrfRes.reachable -eq $false -and ($ssrfRes.detail -match "仅允许|私网|虚拟局域网|RFC1918|非私网")) {
        Add-Result "PASS" "端口测试器 SSRF 防护" "公网 IP 8.8.8.8 被安全拒绝：$($ssrfRes.detail)"
    } else {
        Add-Result "FAIL" "端口测试器 SSRF 防护" "未按预期拦截公网 IP：reachable=$($ssrfRes.reachable) detail=$($ssrfRes.detail)"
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

    # ==================== T3: Start/Stop Torture Loop + os error 6 check ====================
    Write-Section "T3. 连续 $Cycles 轮开关机抗造压测 (模式: $testMode，重点核查 os error 6)"
    $startTimes = @()
    $stopTimes = @()
    $netDropCount = 0
    $metricWarnCount = 0
    $defaultRouteLeak = 0
    $error10049Count = 0
    $osErr6Count = 0
    $fwLeakCount = 0
    $orphanEtCount = 0

    for ($c = 1; $c -le $Cycles; $c++) {
        Write-Host "  -> 第 $c/$Cycles 轮: 启动 -> 检查路由/Metric/日志 -> 断开 -> 检查清理..." -ForegroundColor DarkGray
        $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/logs/clear" -TimeoutSec 5

        $swStart = [System.Diagnostics.Stopwatch]::StartNew()
        $startErr = $null
        try {
            $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/session/start" -Body @{
                role = "host"
                nickname = "StressHost"
                room_name = "ll-stress-cycle-$c"
                room_secret = "ll-stress-secret-$c"
                mode = $testMode
                peer_uris = @()
                use_public_relays = $false
                enable_kcp = $false
            } -TimeoutSec 20
        } catch {
            $startErr = "$_"
        }
        if ($startErr) {
            $swStart.Stop()
            if ($startErr -match "os error 6|句柄无效|INVALID_HANDLE") { $osErr6Count++ }
            Add-Result "FAIL" "第 $c 轮启动异常" $startErr
            try { $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/session/stop" -TimeoutSec 15 } catch {}
            Start-Sleep -Milliseconds 500
            continue
        }
        $connected = $false
        $snap = $null
        for ($w = 0; $w -lt 40; $w++) {
            Start-Sleep -Milliseconds 250
            $snap = Invoke-CoreApi -Method "GET" -Path "/api/v1/snapshot" -TimeoutSec 5
            if ($snap.session.status -eq "connected") { $connected = $true; break }
            if ($snap.session.status -eq "error") { break }
        }
        $swStart.Stop()
        $startTimes += $swStart.ElapsedMilliseconds

        if (-not $connected) {
            if ("$($snap.session.error_message)" -match "os error 6|句柄无效") { $osErr6Count++ }
            Add-Result "FAIL" "第 $c 轮启动" "未能进入 connected，当前 status=$($snap.session.status) err=$($snap.session.error_message)"
            $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/session/stop" -TimeoutSec 15
            continue
        }

        Start-Sleep -Milliseconds 1500
        if (-not (Test-TcpReachable $ConnectivityHost $ConnectivityPort 2500)) {
            $netDropCount++
        }

        if ($testMode -eq "tun") {
            $badRoutes = @(Get-NetRoute -InterfaceAlias "LanLink" -ErrorAction SilentlyContinue |
                Where-Object { $_.DestinationPrefix -eq "0.0.0.0/0" -or $_.DestinationPrefix -eq "::/0" })
            if ($badRoutes.Count -gt 0) { $defaultRouteLeak++ }
            $ifv4 = Get-NetIPInterface -InterfaceAlias "LanLink" -AddressFamily IPv4 -ErrorAction SilentlyContinue
            if (-not $ifv4 -or $ifv4.InterfaceMetric -ne 200) {
                $actualMetric = if ($ifv4) { $ifv4.InterfaceMetric } else { "未找到网卡" }
                Write-Host "     [注] 第 $c 轮 LanLink IPv4 Metric=$actualMetric (期望 200)" -ForegroundColor Yellow
                $metricWarnCount++
            }
        }

        $snapMid = Invoke-CoreApi -Method "GET" -Path "/api/v1/snapshot" -TimeoutSec 5
        $spamLogs = @($snapMid.recent_logs | Where-Object { $_.message -match "10049|bind addr fail" })
        if ($spamLogs.Count -gt 0) { $error10049Count += $spamLogs.Count }
        $err6Logs = @($snapMid.recent_logs | Where-Object { $_.message -match "os error 6|句柄无效" })
        if ($err6Logs.Count -gt 0) { $osErr6Count += $err6Logs.Count }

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
        if ($leftEt.Count -gt 0) { $orphanEtCount += $leftEt.Count }
        if ($testMode -eq "tun" -and (Test-LanLinkVirtualFwRuleExists)) { $fwLeakCount++ }
        if (-not (Test-TcpReachable $ConnectivityHost $ConnectivityPort 2500)) { $netDropCount++ }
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
    if ($osErr6Count -eq 0) {
        Add-Result "PASS" "os error 6 句柄污染回归" "连续 $Cycles 轮 AttachConsole/FreeConsole 优雅退出后 0 次句柄无效报错"
    } else {
        Add-Result "FAIL" "os error 6 句柄污染回归" "检测到 $osErr6Count 次 os error 6 / 句柄无效！"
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
            $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/session/start" -Body @{
                role = "host"
                nickname = "StressHost"
                room_name = "ll-stress-t4-switch"
                room_secret = "ll-stress-t4-secret"
                mode = "tun"
                peer_uris = @()
                use_public_relays = $false
                enable_kcp = $false
            } -TimeoutSec 20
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
            Write-CoreCrashDiagnostics "T4"
            try { $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/session/stop" -TimeoutSec 15 } catch {}
        }
    }

    # ==================== T5: Concurrency Chaos / Rapid-Click Race ====================
    Write-Section "T5. 并发疯狂连点 / 竞态抗死锁压测"
    try {
        $pool = [RunspaceFactory]::CreateRunspacePool(1, 6)
        $pool.Open()
        $jobs = @()
        $offlineChaosBody = @{
            role = "host"
            nickname = "ChaosHost"
            room_name = "ll-stress-chaos"
            room_secret = "ll-stress-chaos-sec"
            mode = $testMode
            peer_uris = @()
            use_public_relays = $false
            enable_kcp = $false
        }
        $actions = @(
            @{ Method = "POST"; Path = "/api/v1/session/start"; Body = $offlineChaosBody },
            @{ Method = "POST"; Path = "/api/v1/diagnostics/run"; Body = $null },
            @{ Method = "POST"; Path = "/api/v1/session/mode"; Body = @{ mode = "no_tun" } },
            @{ Method = "POST"; Path = "/api/v1/session/stop"; Body = $null },
            @{ Method = "POST"; Path = "/api/v1/session/start"; Body = $offlineChaosBody },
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
        $chaosErrors = @()
        foreach ($j in $jobs) {
            $res = @($j.PS.EndInvoke($j.Handle)) -join " "
            if ($res -match '^ERR:' -and $res -notmatch '\(400\)|\(409\)') {
                $chaosErrors += $res
            }
            $j.PS.Dispose()
        }
        $pool.Close()
        $pool.Dispose()
        $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/session/stop" -TimeoutSec 15
        $chaosSw.Stop()
        Start-Sleep -Milliseconds 400
        $snapChaos = Invoke-CoreApi -Method "GET" -Path "/api/v1/snapshot" -TimeoutSec 5
        $etChaos = Get-ChildEasyTierPids $coreProc.Id
        if ($chaosErrors.Count -eq 0 -and $snapChaos.session.status -eq "disconnected" -and $etChaos.Count -eq 0) {
            Add-Result "PASS" "并发竞态抗死锁" "6 路并发冲突请求 + 终态断开全部完成 ($($chaosSw.ElapsedMilliseconds)ms)，无 5xx/超时，状态干净且 0 残留进程"
        } else {
            Add-Result "FAIL" "并发竞态抗死锁" "errors=$($chaosErrors.Count) ($($chaosErrors -join '; ')), status=$($snapChaos.session.status), easytier=$($etChaos.Count)"
        }
    } catch {
        Add-Result "FAIL" "并发竞态抗死锁" "$_"
        Write-CoreCrashDiagnostics "T5"
    }

    # ==================== T6: Rooms, Invite Hardening, Port Forward Guards ====================
    Write-Section "T6. 房间 CRUD + 恶意邀请码过滤 + 端口转发防冲突 + 隐形字符清洗"
    try {
        $snapBefore = Invoke-CoreApi -Method "GET" -Path "/api/v1/snapshot" -TimeoutSec 5
        $origActiveId = $snapBefore.active_room_id

        # 6.1 Create quick room + invite roundtrip + preset toggle
        $qRoom = Invoke-CoreApi -Method "POST" -Path "/api/v1/rooms/quick" -Body @{ label = "压测房间"; mode = $testMode } -TimeoutSec 5
        $inv = Invoke-CoreApi -Method "POST" -Path "/api/v1/invite/generate" -Body @{ include_secret = $true; include_relays = $true; room_id = $qRoom.id } -TimeoutSec 5
        $parsed = Invoke-CoreApi -Method "POST" -Path "/api/v1/invite/parse" -Body @{ invite_code = $inv.invite_code } -TimeoutSec 5
        $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/games/presets/toggle" -Body @{ preset_id = "minecraft_java"; enable = $true } -TimeoutSec 5
        $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/games/presets/toggle" -Body @{ preset_id = "minecraft_java"; enable = $false } -TimeoutSec 5

        # 6.2 Edit a non-active room must NOT hijack active_room_id
        $snapMidRoom = Invoke-CoreApi -Method "GET" -Path "/api/v1/snapshot" -TimeoutSec 5
        $curActive = $snapMidRoom.active_room_id
        $otherRoom = $snapMidRoom.rooms | Where-Object { $_.id -ne $curActive } | Select-Object -First 1
        if ($otherRoom) {
            $null = Invoke-CoreApi -Method "PUT" -Path "/api/v1/rooms/$($otherRoom.id)" -Body @{
                label = "后台编辑不抢焦点"
                role = $otherRoom.role
                mode = $otherRoom.mode
                room_name = $otherRoom.room_name
                room_secret = $otherRoom.room_secret
                peer_uris = @()
                use_public_relays = $false
                civ6_addon = $false
                game_presets = @()
            } -TimeoutSec 5
            $snapAfterEdit = Invoke-CoreApi -Method "GET" -Path "/api/v1/snapshot" -TimeoutSec 5
            if ($snapAfterEdit.active_room_id -eq $curActive) {
                Add-Result "PASS" "后台编辑房间不劫持激活项" "active_room_id 保持为 $curActive"
            } else {
                Add-Result "FAIL" "后台编辑房间不劫持激活项" "被意外改为 $($snapAfterEdit.active_room_id)"
            }
        }
        $null = Invoke-CoreApi -Method "DELETE" -Path "/api/v1/rooms/$($qRoom.id)" -TimeoutSec 5
        if ($parsed.room_name -eq $qRoom.room_name -and $qRoom.room_name.Length -eq 10) {
            Add-Result "PASS" "房间/邀请码/预设基础链路" "房间号 $($qRoom.room_name) (10位紧凑Base31) + 编解码 + 预设联动 + 删除通过"
        } else {
            Add-Result "WARN" "房间/邀请码校验" "room_name=$($qRoom.room_name), parsed=$($parsed.room_name)"
        }

        # 6.3 Crafted malicious invite: loopback/APIPA peer_uris & public host_virtual_ip must be stripped/reset
        $malObj = @{
            version = 1
            room_name = "sec-test-room"
            room_secret = "pass123"
            peer_uris = @("tcp://127.0.0.1:11010", "tcp://169.254.1.1:11010", "tcp://public.easytier.top:11010")
            host_virtual_ip = "8.8.8.8"
        }
        $malB64 = ConvertTo-Base64Url ([System.Text.Encoding]::UTF8.GetBytes(($malObj | ConvertTo-Json -Compress)))
        $malParsed = Invoke-CoreApi -Method "POST" -Path "/api/v1/invite/parse" -Body @{ invite_code = "lanlink://v1/$malB64" } -TimeoutSec 5
        $hasBadPeer = @($malParsed.peer_uris | Where-Object { $_ -match "127\.0\.0\.1|169\.254\." }).Count -gt 0
        $hasGoodPeer = @($malParsed.peer_uris | Where-Object { $_ -match "public\.easytier\.top" }).Count -gt 0
        if (-not $hasBadPeer -and $hasGoodPeer -and $malParsed.host_virtual_ip -ne "8.8.8.8") {
            Add-Result "PASS" "恶意邀请码内网节点/公网VIP清洗" "127.0.0.1 & 169.254 已剔除，host_virtual_ip 已回落安全私网 $($malParsed.host_virtual_ip)"
        } else {
            Add-Result "FAIL" "恶意邀请码清洗" "peer_uris=$($malParsed.peer_uris -join ','), host_vip=$($malParsed.host_virtual_ip)"
        }

        # 6.4 Crafted invite with BiDi RLO invisible char U+202E must be rejected (HTTP 400)
        $bidiName = "room" + [char]0x202E + "evil"
        $bidiObj = @{ version = 1; room_name = $bidiName; room_secret = "pass123" }
        $bidiB64 = ConvertTo-Base64Url ([System.Text.Encoding]::UTF8.GetBytes(($bidiObj | ConvertTo-Json -Compress)))
        $rBidi = Invoke-CoreApiRaw -Method "POST" -Path "/api/v1/invite/parse" -RawBody (@{ invite_code = "lanlink://v1/$bidiB64" } | ConvertTo-Json -Compress)
        if ($rBidi.StatusCode -eq 400) {
            Add-Result "PASS" "隐形 BiDi 欺骗字符拦截" "含 U+202E 的恶意邀请码正确返回 HTTP 400"
        } else {
            Add-Result "FAIL" "隐形 BiDi 欺骗字符拦截" "期望 HTTP 400，实际返回 HTTP $($rBidi.StatusCode)"
        }

        # 6.5 Port forward: block core listen port + duplicate local_port conflict + clean removal
        $rCorePort = Invoke-CoreApiRaw -Method "POST" -Path "/api/v1/games/forwards" -RawBody (@{ name = "hack"; protocol = "tcp"; local_port = $Port; remote_port = 25565 } | ConvertTo-Json -Compress)
        if ($rCorePort.StatusCode -eq 400) {
            Add-Result "PASS" "端口转发保护内核服务端口" "映射本机核心端口 $Port 正确被拒绝 (HTTP 400)"
        } else {
            Add-Result "FAIL" "端口转发保护内核服务端口" "期望 HTTP 400，实际返回 HTTP $($rCorePort.StatusCode)"
        }
        $pf1 = Invoke-CoreApi -Method "POST" -Path "/api/v1/games/forwards" -Body @{ name = "StressPort"; protocol = "tcp"; local_port = 39876; remote_port = 39876 } -TimeoutSec 5
        $rDup = Invoke-CoreApiRaw -Method "POST" -Path "/api/v1/games/forwards" -RawBody (@{ name = "StressDup"; protocol = "tcp"; local_port = 39876; remote_port = 39877 } | ConvertTo-Json -Compress)
        $null = Invoke-CoreApi -Method "DELETE" -Path "/api/v1/games/forwards/$($pf1.id)" -TimeoutSec 5
        if ($rDup.StatusCode -eq 400) {
            Add-Result "PASS" "端口转发冲突检测" "重复占用本地 TCP 39876 正确被拒 (HTTP 400) 且已清理"
        } else {
            Add-Result "FAIL" "端口转发冲突检测" "重复端口期望 HTTP 400，实际 HTTP $($rDup.StatusCode)"
        }
    } catch {
        Add-Result "FAIL" "T6 房间/邀请码/端口转发校验" "$_"
    }

    # ==================== T7: Mirror Bench + Update Check + Ed25519 Sig ====================
    if (-not $SkipMirrorBench) {
        Write-Section "T7. 在线更新检查 + Ed25519 统一签名核验 + 全镜像 206 测速"
        $benchTag = "v$coreVer"
        try {
            $updSw = [System.Diagnostics.Stopwatch]::StartNew()
            $updInfo = Invoke-CoreApi -Method "GET" -Path "/api/v1/update/check" -TimeoutSec 25
            $updSw.Stop()
            if ($updInfo.latest_version) { $benchTag = "v$($updInfo.latest_version)" }
            Add-Result "PASS" "内核检查更新接口 ($($updSw.ElapsedMilliseconds)ms)" "current=$($updInfo.current_version) | latest=$($updInfo.latest_version) | via=$($updInfo.checked_via) | sig_url=$([bool]$updInfo.sig_url)"
        } catch {
            Add-Result "WARN" "内核检查更新接口" "检查更新超时/失败（国内网络波动可能出现）: $_"
        }

        $targetExe = "https://github.com/x1BF52/LanLink/releases/download/$benchTag/LanLink.exe"
        $targetSig = "https://github.com/x1BF52/LanLink/releases/download/$benchTag/SHA256SUMS.sig"
        $mirrors = @(
            @{ Name = "gh-proxy.org"; Prefix = "https://gh-proxy.org/" },
            @{ Name = "hk.gh-proxy.com"; Prefix = "https://hk.gh-proxy.com/" },
            @{ Name = "cdn.gh-proxy.org"; Prefix = "https://cdn.gh-proxy.org/" },
            @{ Name = "edgeone.gh-proxy.com"; Prefix = "https://edgeone.gh-proxy.com/" },
            @{ Name = "gh-proxy.com"; Prefix = "https://gh-proxy.com/" },
            @{ Name = "GitHub 直连"; Prefix = "" }
        )

        # Verify unified SHA256SUMS.sig reachable via any mirror
        $sigOk = $false
        $sigVia = ""
        foreach ($m in $mirrors) {
            try {
                $reqSig = [System.Net.HttpWebRequest]::Create("$($m.Prefix)$targetSig")
                $reqSig.UserAgent = "LanLink-Bench/$coreVer"
                $reqSig.Timeout = 5000
                $respSig = $reqSig.GetResponse()
                $srSig = New-Object System.IO.StreamReader($respSig.GetResponseStream(), [System.Text.Encoding]::UTF8)
                $sigText = $srSig.ReadToEnd().Trim()
                $srSig.Close()
                $respSig.Close()
                if ($sigText -match "^v1:[A-Za-z0-9+/=]{80,}$") {
                    $sigOk = $true
                    $sigVia = $m.Name
                    break
                }
            } catch {}
        }
        if ($sigOk) {
            Add-Result "PASS" "Ed25519 官方签名文件可用" "经由 $sigVia 成功拉取 $benchTag SHA256SUMS.sig (格式合法)"
        } else {
            Add-Result "WARN" "Ed25519 签名文件拉取" "所有镜像均超时未能拉取 $benchTag SHA256SUMS.sig"
        }

        $benchRows = @()
        foreach ($m in $mirrors) {
            $url = "$($m.Prefix)$targetExe"
            $sw = [System.Diagnostics.Stopwatch]::StartNew()
            try {
                $req = [System.Net.HttpWebRequest]::Create($url)
                $req.UserAgent = "LanLink-Bench/$coreVer"
                $req.Timeout = 6000
                $req.ReadWriteTimeout = 8000
                $req.AddRange(0, 262143)
                $resp = $req.GetResponse()
                $statusCode = [int]$resp.StatusCode
                $rangeOk = ($statusCode -eq 206)
                $stream = $resp.GetResponseStream()
                $buf = New-Object byte[] 32768
                $total = 0
                $mzOk = $false
                $firstRead = $true
                while ($total -lt 262144) {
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
                    $rTag = if ($rangeOk) { "206支持4线程" } else { "HTTP $statusCode" }
                    $benchRows += [PSCustomObject]@{ Mirror = $m.Name; Range = $rangeOk; SpeedKBps = $kbps; TimeMs = $sw.ElapsedMilliseconds }
                    Write-Host ("  {0,-22} -> {1,8} KB/s  ({2,4} ms)  [{3}]" -f $m.Name, $kbps, $sw.ElapsedMilliseconds, $rTag) -ForegroundColor Green
                } else {
                    Write-Host ("  {0,-22} -> 响应异常/限流 (bytes=$total, MZ=$mzOk)" -f $m.Name) -ForegroundColor Yellow
                }
            } catch {
                $sw.Stop()
                Write-Host ("  {0,-22} -> 失败/超时 ($($_.Exception.Message))" -f $m.Name) -ForegroundColor DarkGray
            }
        }
        if ($benchRows.Count -gt 0) {
            $winner = $benchRows | Sort-Object SpeedKBps -Descending | Select-Object -First 1
            $rangeCnt = @($benchRows | Where-Object { $_.Range }).Count
            Add-Result "PASS" "镜像 256KB 竞速实测" "最快: $($winner.Mirror) ($($winner.SpeedKBps) KB/s)，支持 4 线程 206 分片镜像: $rangeCnt/$($benchRows.Count)"
        } else {
            Add-Result "WARN" "镜像测速" "全部镜像 256KB 探测均超时或失败"
        }
    }

    # ==================== T8: WebSocket Real-Time Stream (NEW) ====================
    Write-Section "T8. [新增] WebSocket (/api/v1/ws) 鉴权与实时事件流"
    try {
        # 8.1 Unauthenticated WS must fail (401)
        $rWsNoAuth = Invoke-CoreApiRaw -Method "GET" -Path "/api/v1/ws" -NoAuth
        if ($rWsNoAuth.StatusCode -eq 401) {
            Add-Result "PASS" "WebSocket 无令牌拦截" "GET /api/v1/ws 正确返回 HTTP 401"
        } else {
            Add-Result "FAIL" "WebSocket 无令牌拦截" "期望 HTTP 401，实际 HTTP $($rWsNoAuth.StatusCode)"
        }

        # 8.2 Authenticated WS connects, receives initial snapshot, and receives live broadcast
        $ws = New-Object System.Net.WebSockets.ClientWebSocket
        $cts = New-Object System.Threading.CancellationTokenSource(8000)
        try {
            $wsUri = [Uri]("ws://127.0.0.1:$Port/api/v1/ws?token=$($script:AuthToken)")
            $null = $ws.ConnectAsync($wsUri, $cts.Token).GetAwaiter().GetResult()

            function Read-WsTextMessage($socket, $token) {
                $ms = New-Object System.IO.MemoryStream
                $buf = New-Object byte[] 16384
                $seg = [System.ArraySegment[byte]]::new($buf)
                do {
                    $res = $socket.ReceiveAsync($seg, $token).GetAwaiter().GetResult()
                    if ($res.Count -gt 0) { $ms.Write($buf, 0, $res.Count) }
                } while (-not $res.EndOfMessage)
                $str = [System.Text.Encoding]::UTF8.GetString($ms.ToArray())
                $ms.Dispose()
                return $str
            }

            $firstFrame = Read-WsTextMessage $ws $cts.Token
            $firstObj = $firstFrame | ConvertFrom-Json
            # Trigger a live snapshot broadcast via clear logs
            $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/logs/clear" -TimeoutSec 5
            $secondFrame = Read-WsTextMessage $ws $cts.Token
            $secondObj = $secondFrame | ConvertFrom-Json

            if ($firstObj.type -eq "snapshot" -and $secondObj.type) {
                Add-Result "PASS" "WebSocket 实时推送" "成功建立 WS，收到首包 type=$($firstObj.type) (v$($firstObj.data.core_version)) 及实时事件 type=$($secondObj.type)"
            } else {
                Add-Result "FAIL" "WebSocket 实时推送" "首包=$($firstObj.type) 次包=$($secondObj.type)"
            }
            try {
                $null = $ws.CloseAsync([System.Net.WebSockets.WebSocketCloseStatus]::NormalClosure, "done", $cts.Token).GetAwaiter().GetResult()
            } catch {}
        } finally {
            $cts.Dispose()
            $ws.Dispose()
        }
    } catch {
        Add-Result "FAIL" "WebSocket 实时推送" "$_"
    }

    # ==================== T9: LAN Broadcast Relay (NEW) ====================
    Write-Section "T9. [新增] 通用局域网广播转发 (Broadcast Relay)"
    try {
        # 9.1 Must reject in No-TUN mode
        $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/session/mode" -Body @{ mode = "no_tun" } -TimeoutSec 10
        $rNoTunBc = Invoke-CoreApiRaw -Method "POST" -Path "/api/v1/games/broadcast/toggle" -RawBody '{"enable":true,"ports":[4445]}'
        if ($rNoTunBc.StatusCode -eq 400) {
            Add-Result "PASS" "广播转发模式守卫" "No-TUN 模式下开启局域网广播转发正确返回 HTTP 400"
        } else {
            Add-Result "FAIL" "广播转发模式守卫" "No-TUN 下期望 HTTP 400，实际 HTTP $($rNoTunBc.StatusCode)"
        }

        if ($testMode -eq "tun") {
            # 9.2 Enable while TUN session is active with 20 ports -> must cap at 16 & bind ports
            $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/session/start" -Body @{
                role = "host"
                nickname = "StressBcHost"
                room_name = "ll-stress-t9-bc"
                room_secret = "ll-stress-t9-secret"
                mode = "tun"
                peer_uris = @()
                use_public_relays = $false
                enable_kcp = $false
            } -TimeoutSec 20
            Start-Sleep -Milliseconds 1000
            $twentyPorts = @(4445, 24642, 47777, 19132) + (31101..31116)
            $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/games/broadcast/toggle" -Body @{ enable = $true; ports = $twentyPorts } -TimeoutSec 10
            $snapBcOn = Invoke-CoreApi -Method "GET" -Path "/api/v1/snapshot" -TimeoutSec 5
            $bc = $snapBcOn.broadcast_relay
            $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/games/broadcast/toggle" -Body @{ enable = $false } -TimeoutSec 10
            $snapBcOff = Invoke-CoreApi -Method "GET" -Path "/api/v1/snapshot" -TimeoutSec 5
            $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/session/stop" -TimeoutSec 15

            if ($bc.enabled -eq $true -and $bc.ports.Count -le 16 -and $bc.bound_ports.Count -gt 0 -and $snapBcOff.broadcast_relay.enabled -eq $false) {
                Add-Result "PASS" "TUN 广播转发绑定/限流/释放" "传入 20 端口自动截断为 $($bc.ports.Count) 个（成功绑定 $($bc.bound_ports.Count) 个），关闭后干净释放"
            } else {
                Add-Result "FAIL" "TUN 广播转发绑定/限流/释放" "on.enabled=$($bc.enabled), ports=$($bc.ports.Count), bound=$($bc.bound_ports.Count), off.enabled=$($snapBcOff.broadcast_relay.enabled)"
            }
        } else {
            Add-Result "WARN" "TUN 广播转发实绑跳过" "当前为 No-TUN 模式，跳过 TUN 实绑端口测试（以管理员运行可测）"
        }
    } catch {
        Add-Result "FAIL" "T9 局域网广播转发" "$_"
        try { $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/session/stop" -TimeoutSec 15 } catch {}
    }

    # ==================== T10: Civ VI Optional Add-on (NEW) ====================
    Write-Section "T10. [新增] 文明 6 可选插件 (Civ VI Add-on) 全生命周期"
    try {
        $snapC0 = Invoke-CoreApi -Method "GET" -Path "/api/v1/snapshot" -TimeoutSec 5
        if ($snapC0.civ6.enabled -eq $false) {
            Add-Result "PASS" "文明 6 插件默认零开销关闭" "初始状态 enabled=false"
        } else {
            Add-Result "FAIL" "文明 6 插件默认状态" "期望默认关闭，实际 enabled=$($snapC0.civ6.enabled)"
        }
        # 10.1 Offline toggle must only persist room preference and keep live adapter disabled
        $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/adapters/civ6/toggle" -Body @{ enable = $true; target_host_ip = "10.144.144.1" } -TimeoutSec 10
        $snapOfflineOn = Invoke-CoreApi -Method "GET" -Path "/api/v1/snapshot" -TimeoutSec 5
        $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/adapters/civ6/toggle" -Body @{ enable = $false } -TimeoutSec 10
        if ($snapOfflineOn.civ6.enabled -eq $false) {
            Add-Result "PASS" "文明 6 离线开关不盲目绑定监听" "离线开启仅持久化偏好，实时 civ6.enabled=false"
        } else {
            Add-Result "FAIL" "文明 6 离线开关隔离" "离线状态不应启动实时监听，实际 enabled=$($snapOfflineOn.civ6.enabled)"
        }

        # 10.2 Start an isolated offline session so the live Civ6 adapter binds and tears down cleanly
        $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/session/start" -Body @{
            role = "host"
            nickname = "Civ6Test"
            room_name = "ll-civ6-offline-test"
            room_secret = "ll-civ6-secret-01"
            mode = $testMode
            peer_uris = @()
            use_public_relays = $false
            enable_kcp = $false
        } -TimeoutSec 20
        Start-Sleep -Milliseconds 800
        try {
            $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/adapters/civ6/toggle" -Body @{ enable = $true; target_host_ip = "10.144.144.1" } -TimeoutSec 10
            $snapC1 = Invoke-CoreApi -Method "GET" -Path "/api/v1/snapshot" -TimeoutSec 5
            $probeRaw = Invoke-CoreApiRaw -Method "POST" -Path "/api/v1/adapters/civ6/probe" -RawBody '{"target_host_ip":"10.144.144.1"}' -TimeoutSec 10
            $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/adapters/civ6/toggle" -Body @{ enable = $false } -TimeoutSec 10
            $snapC2 = Invoke-CoreApi -Method "GET" -Path "/api/v1/snapshot" -TimeoutSec 5

            $probeOk = ($probeRaw.StatusCode -eq 200) -or ($probeRaw.StatusCode -eq 400 -and $probeRaw.Text -match "62900")
            if ($snapC1.civ6.enabled -eq $true -and $probeOk -and $snapC2.civ6.enabled -eq $false) {
                $probeTag = if ($probeRaw.StatusCode -eq 200) { "收到 Civ6 响应" } else { "未开游戏时正常超时提示 62900" }
                Add-Result "PASS" "文明 6 插件启停与探针" "开启成功 (62900=$($snapC1.civ6.room_port_62900_ready), 62056=$($snapC1.civ6.session_port_62056_ready)) | 探针: $probeTag | 关闭释放正常"
            } else {
                Add-Result "FAIL" "文明 6 插件启停与探针" "c1=$($snapC1.civ6.enabled), probeCode=$($probeRaw.StatusCode), c2=$($snapC2.civ6.enabled)"
            }
        } finally {
            try { $null = Invoke-CoreApi -Method "POST" -Path "/api/v1/session/stop" -TimeoutSec 15 } catch {}
        }
    } catch {
        Add-Result "FAIL" "T10 文明 6 可选插件" "$_"
    }

    # ==================== T11: Relay Management & Injection Guard (NEW) ====================
    Write-Section "T11. [新增] 节点管理 CRUD、测速与协议注入防护"
    try {
        $rBadProto = Invoke-CoreApiRaw -Method "POST" -Path "/api/v1/relays" -RawBody '{"name":"Bad","uri":"http://evil.com:80"}'
        $rBadNl = Invoke-CoreApiRaw -Method "POST" -Path "/api/v1/relays" -RawBody '{"name":"Inject","uri":"tcp://1.2.3.4:11010\nflags=bad"}'
        if ($rBadProto.StatusCode -eq 400 -and $rBadNl.StatusCode -eq 400) {
            Add-Result "PASS" "节点协议与换行注入拦截" "非法 http:// 及 TOML 换行注入均正确返回 HTTP 400"
        } else {
            Add-Result "FAIL" "节点协议与换行注入拦截" "badProto=$($rBadProto.StatusCode), badNl=$($rBadNl.StatusCode)"
        }

        $addedRelay = Invoke-CoreApi -Method "POST" -Path "/api/v1/relays" -Body @{ name = "压测节点"; uri = "tcp://127.0.0.1:$Port"; notes = "stress" } -TimeoutSec 5
        $pinged = Invoke-CoreApi -Method "POST" -Path "/api/v1/relays/$($addedRelay.id)/ping" -TimeoutSec 10
        $toggled = Invoke-CoreApi -Method "POST" -Path "/api/v1/relays/$($addedRelay.id)/toggle" -Body @{ enabled = $false } -TimeoutSec 5
        $null = Invoke-CoreApi -Method "DELETE" -Path "/api/v1/relays/$($addedRelay.id)" -TimeoutSec 5
        if ($toggled.enabled -eq $false) {
            Add-Result "PASS" "节点添加/测速/开关/删除" "离线节点 CRUD 与测速链路通过 (reachable=$($pinged.reachable), rtt=$($pinged.last_rtt_ms)ms)"
        } else {
            Add-Result "FAIL" "节点测速结果" "reachable=$($pinged.reachable) rtt=$($pinged.last_rtt_ms)ms toggled=$($toggled.enabled)"
        }
    } catch {
        Add-Result "FAIL" "T11 节点管理" "$_"
    }

    # ==================== T12: Updates Auto-Cleanup & Parent-PID Watchdog (NEW) ====================
    Write-Section "T12. [新增] updates/ 过期清理 & 父进程看门狗 (Watchdog) 实机验证"
    $staleGone = (-not (Test-Path $staleExe)) -and (-not (Test-Path $stalePart)) -and (-not (Test-Path $stalePs1))
    $curKept = (Test-Path $keepCurExe)
    if ($staleGone -and $curKept) {
        Add-Result "PASS" "updates/ 启动自动清理" "已自动删掉旧版 v0.0.1.exe / .part / .ps1 垃圾，同时保留当前版本安装包"
    } else {
        Add-Result "FAIL" "updates/ 启动自动清理" "staleExeExists=$(Test-Path $staleExe), stalePartExists=$(Test-Path $stalePart), stalePs1Exists=$(Test-Path $stalePs1), keepCurExists=$curKept"
    }

    # Watchdog test: spawn a short-lived dummy parent process + temporary lanlink-core bound to --parent-pid
    $wdPort = $Port + 1
    $wdData = Join-Path $tempDataDir "wd-data"
    New-Item -ItemType Directory -Path $wdData -Force | Out-Null
    $dummyParent = $null
    $wdCore = $null
    try {
        $dummyParent = Start-Process -FilePath "powershell.exe" -ArgumentList "-NoProfile -Command Start-Sleep -Milliseconds 2500" -PassThru -WindowStyle Hidden
        $wdToken = [Guid]::NewGuid().ToString("N")
        $wdArgs = "--port $wdPort --data-dir `"$wdData`" --easytier-dir `"$easytierDir`" --auth-token $wdToken --parent-pid $($dummyParent.Id)"
        $wdCore = Start-Process -FilePath $resolvedCore -ArgumentList $wdArgs -PassThru -WindowStyle Hidden

        # Confirm watchdog-bound core boots healthy first
        $wdBooted = $false
        for ($k = 0; $k -lt 25; $k++) {
            Start-Sleep -Milliseconds 100
            try {
                $wh = Invoke-CoreApi -Method "GET" -Path "/api/v1/health" -NoAuth -TimeoutSec 2 -TargetPort $wdPort
                if ($wh -and $wh.status -eq "ok") { $wdBooted = $true; break }
            } catch {}
        }
        if (-not $wdBooted) {
            Add-Result "FAIL" "父进程看门狗测试" "辅助内核未在预期时间内启动"
        } else {
            # Wait for dummy parent to exit naturally, then time how fast wdCore auto-exits
            $null = $dummyParent.WaitForExit(7000)
            $wdSw = [System.Diagnostics.Stopwatch]::StartNew()
            $wdAutoExited = $wdCore.WaitForExit(5000)
            $wdSw.Stop()
            if ($wdAutoExited) {
                Add-Result "PASS" "父进程看门狗防僵尸自毁" "父进程退出后，$($wdSw.ElapsedMilliseconds)ms 内 lanlink-core 自动优雅退出"
            } else {
                Add-Result "FAIL" "父进程看门狗防僵尸自毁" "父进程退出后超过 5000ms 仍未退出！"
            }
        }
    } catch {
        Add-Result "FAIL" "父进程看门狗测试" "$_"
    } finally {
        if ($wdCore -and -not $wdCore.HasExited) { try { $wdCore.Kill() } catch {} }
        if ($dummyParent -and -not $dummyParent.HasExited) { try { $dummyParent.Kill() } catch {} }
    }

    # ==================== T13: Graceful Shutdown & Zero Leak ====================
    Write-Section "T13. 优雅退出与零泄漏终检"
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
    if ($null -eq $prevOfflineEnv) {
        Remove-Item Env:LANLINK_OFFLINE_TEST -ErrorAction SilentlyContinue
    } else {
        $env:LANLINK_OFFLINE_TEST = $prevOfflineEnv
    }
    if ($coreProc -and -not $coreProc.HasExited) {
        try { $coreProc.Kill() } catch {}
    }
    Start-Sleep -Milliseconds 250
    if (Test-Path $tempDataDir) {
        Remove-Item -Path $tempDataDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}

Write-Host ""
Write-Host "==================== LanLink 全链路压测总报告 ====================" -ForegroundColor Magenta
Write-Host ("  PASS: {0}   |   WARN: {1}   |   FAIL: {2}" -f $script:PassCount, $script:WarnCount, $script:FailCount) -ForegroundColor $(if ($script:FailCount -gt 0) { "Red" } elseif ($script:WarnCount -gt 0) { "Yellow" } else { "Green" })
if ($script:FailCount -gt 0) {
    exit 1
}
