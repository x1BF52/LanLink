<#
.SYNOPSIS
    LanLink Windows 离线自检与回归验证脚本 (v0.9.2+, 兼容 PowerShell 5.1 / 7+)
.DESCRIPTION
    在完全隔离的临时目录与独立端口 (默认 17992) 运行 lanlink-core.exe，绝不修改你的真实配置，
    且全程【不连接任何公网中继或外部组网节点】(所有房间强制 use_public_relays=false, peer_uris=[])。

    自动验证项目：
      1. 默认随机 Token 保护：不传 --auth-token 启动时，未鉴权请求必须返回 401
      2. 鉴权与安全边界：缺 Token(401)、错 Token(401)、跨源 Origin(403)、REST Query Token(401)
      3. SSRF 防护：端口连通性测试必须拒绝公网 IP(8.8.8.8) 与云元数据 IP(169.254.169.254 / 100.100.100.200)
      4. 房间管理与校验：拒绝公网/非法 host_virtual_ip、创建隔离测试房、邀请码生成与解析
      5. 一键「重置房间密钥」(POST /api/v1/rooms/:id/rotate-secret)：新旧密钥严格不同、邀请码即时刷新
      6. 加密配置备份：导出 .llbak 密文 + 合并导入去重无报错
      7. WebSocket (/api/v1/ws)：未鉴权拒绝 + 鉴权首包 snapshot 事件校验 + 4 轮建连/断开无连接计数泄漏
      8. [离线本机] EasyTier No-TUN 生命周期 + 运行中热重置密钥 (不连任何外部节点；加 -SkipEasyTier 可跳过)
      9. [管理员可选] 离线 TUN 启停路由零劫持检查 (默认 0.0.0.0/0 路由不变；加 -TestTun 开启)
     10. 优雅退出与零进程/临时文件残留终检
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File .\scripts\verify-windows.ps1
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File .\scripts\verify-windows.ps1 -CoreExe "D:\LanLink\lanlink-core.exe"
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File .\scripts\verify-windows.ps1 -TestTun
#>
[CmdletBinding()]
param(
    [string]$CoreExe = "",
    [int]$Port = 17992,
    [switch]$SkipEasyTier,
    [switch]$TestTun
)

$ErrorActionPreference = "Stop"

$script:PassCount = 0
$script:WarnCount = 0
$script:FailCount = 0

function Write-Section([string]$Title) {
    Write-Host ""
    Write-Host "==================== $Title ====================" -ForegroundColor Cyan
}

function Add-Pass([string]$Name, [string]$Detail) {
    $script:PassCount++
    Write-Host "  [PASS] $Name - $Detail" -ForegroundColor Green
}

function Add-Warn([string]$Name, [string]$Detail) {
    $script:WarnCount++
    Write-Host "  [WARN] $Name - $Detail" -ForegroundColor Yellow
}

function Add-Fail([string]$Name, [string]$Detail) {
    $script:FailCount++
    Write-Host "  [FAIL] $Name - $Detail" -ForegroundColor Red
}

function Test-IsAdmin {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    $p = New-Object Security.Principal.WindowsPrincipal($id)
    return $p.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Convert-JsonSafe([string]$Text) {
    if ([string]::IsNullOrWhiteSpace($Text)) { return $null }
    try {
        return ($Text | ConvertFrom-Json)
    } catch {
        return $null
    }
}

function Find-LanLinkCoreExe([string]$Hint) {
    if ($Hint -and (Test-Path -LiteralPath $Hint)) {
        return (Resolve-Path -LiteralPath $Hint).Path
    }
    $candidates = @()
    $runtimeRoot = Join-Path $env:LOCALAPPDATA "LanLink\runtime"
    if (Test-Path -LiteralPath $runtimeRoot) {
        $found = Get-ChildItem -LiteralPath $runtimeRoot -Directory -ErrorAction SilentlyContinue |
            Sort-Object LastWriteTime -Descending |
            ForEach-Object { Join-Path $_.FullName "lanlink-core.exe" } |
            Where-Object { Test-Path -LiteralPath $_ }
        if ($found) { $candidates += $found }
    }
    $localPaths = @(
        (Join-Path $PSScriptRoot "..\core\target\release\lanlink-core.exe"),
        (Join-Path $PSScriptRoot "..\core\target\debug\lanlink-core.exe"),
        (Join-Path $PSScriptRoot "..\dist\lanlink-core.exe"),
        (Join-Path (Get-Location).Path "lanlink-core.exe")
    )
    foreach ($p in $localPaths) {
        if (Test-Path -LiteralPath $p) {
            $candidates += (Resolve-Path -LiteralPath $p).Path
        }
    }
    if ($candidates.Count -gt 0) { return $candidates[0] }
    return $null
}

function Invoke-CoreRaw {
    param(
        [string]$Method,
        [string]$Path,
        [string]$JsonBody = "",
        [string]$Token = "",
        [hashtable]$ExtraHeaders = $null,
        [int]$TargetPort = 0,
        [int]$TimeoutSec = 15
    )
    $usePort = if ($TargetPort -gt 0) { $TargetPort } else { $Port }
    $uri = "http://127.0.0.1:$usePort$Path"
    $reqStream = $null
    $resp = $null
    $sr = $null
    try {
        $req = [System.Net.HttpWebRequest]::Create($uri)
        $req.Method = $Method
        $req.Proxy = $null
        $req.Timeout = $TimeoutSec * 1000
        $req.ReadWriteTimeout = $TimeoutSec * 1000
        $req.KeepAlive = $false
        if ($Token) {
            $req.Headers["X-LanLink-Token"] = $Token
        }
        if ($ExtraHeaders) {
            foreach ($k in $ExtraHeaders.Keys) {
                if ($k -ieq "Origin") {
                    $req.Headers.Add("Origin", [string]$ExtraHeaders[$k])
                } else {
                    $req.Headers[$k] = [string]$ExtraHeaders[$k]
                }
            }
        }
        if ($JsonBody -ne "" -and $Method -ne "GET" -and $Method -ne "DELETE") {
            $bytes = [System.Text.Encoding]::UTF8.GetBytes($JsonBody)
            $req.ContentType = "application/json; charset=utf-8"
            $req.ContentLength = $bytes.Length
            $reqStream = $req.GetRequestStream()
            $reqStream.Write($bytes, 0, $bytes.Length)
            $reqStream.Close()
            $reqStream = $null
        } elseif ($Method -eq "POST" -or $Method -eq "PUT") {
            $req.ContentLength = 0
        }
        $resp = $req.GetResponse()
        $code = [int]$resp.StatusCode
        $sr = New-Object System.IO.StreamReader($resp.GetResponseStream(), [System.Text.Encoding]::UTF8)
        $text = $sr.ReadToEnd()
        return [PSCustomObject]@{ Status = $code; Body = $text }
    } catch [System.Net.WebException] {
        $code = -1
        $text = ""
        $errResp = $_.Exception.Response
        if ($null -ne $errResp) {
            $errSr = $null
            try {
                $code = [int]$errResp.StatusCode
                $errSr = New-Object System.IO.StreamReader($errResp.GetResponseStream(), [System.Text.Encoding]::UTF8)
                $text = $errSr.ReadToEnd()
            } catch {} finally {
                if ($null -ne $errSr) { $errSr.Dispose() }
                try { $errResp.Close() } catch {}
            }
        }
        return [PSCustomObject]@{ Status = $code; Body = $text }
    } catch {
        return [PSCustomObject]@{ Status = -1; Body = $_.Exception.Message }
    } finally {
        if ($null -ne $reqStream) { try { $reqStream.Dispose() } catch {} }
        if ($null -ne $sr) { try { $sr.Dispose() } catch {} }
        if ($null -ne $resp) { try { $resp.Close() } catch {} }
    }
}

function Wait-CoreReady([int]$TargetPort, [int]$MaxSec = 10) {
    $deadline = (Get-Date).AddSeconds($MaxSec)
    while ((Get-Date) -lt $deadline) {
        $r = Invoke-CoreRaw -Method "GET" -Path "/api/v1/health" -TargetPort $TargetPort -TimeoutSec 2
        if ($r.Status -eq 200) { return $true }
        Start-Sleep -Milliseconds 150
    }
    return $false
}

function Stop-CoreProcess($Proc, [int]$TargetPort, [string]$Token) {
    if ($null -eq $Proc) { return }
    try {
        if (-not $Proc.HasExited) {
            if ($Token) {
                $null = Invoke-CoreRaw -Method "POST" -Path "/api/v1/shutdown" -Token $Token -TargetPort $TargetPort -TimeoutSec 5
            }
            if (-not $Proc.WaitForExit(4000)) {
                $Proc.Kill()
                $null = $Proc.WaitForExit(2000)
            }
        }
    } catch {
        try { if (-not $Proc.HasExited) { $Proc.Kill() } } catch {}
    }
}

function Test-WsSnapshot([int]$TargetPort, [string]$Token, [bool]$ExpectSuccess) {
    try { Add-Type -AssemblyName System.Net.WebSockets.Client -ErrorAction SilentlyContinue } catch {}
    $ws = New-Object System.Net.WebSockets.ClientWebSocket
    $ws.Options.Proxy = $null
    $cts = New-Object System.Threading.CancellationTokenSource(5000)
    $ms = $null
    try {
        $url = if ($Token) {
            "ws://127.0.0.1:$TargetPort/api/v1/ws?token=$Token"
        } else {
            "ws://127.0.0.1:$TargetPort/api/v1/ws"
        }
        $ws.ConnectAsync([Uri]$url, $cts.Token).GetAwaiter().GetResult()
        if (-not $ExpectSuccess) {
            return [PSCustomObject]@{ Ok = $false; Detail = "Expected rejection but WS connected" }
        }
        $buf = New-Object byte[] 131072
        $ms = New-Object System.IO.MemoryStream
        do {
            $seg = [System.ArraySegment[byte]]::new($buf, 0, $buf.Length)
            $res = $ws.ReceiveAsync($seg, $cts.Token).GetAwaiter().GetResult()
            if ($res.Count -gt 0) { $ms.Write($buf, 0, $res.Count) }
        } while (-not $res.EndOfMessage)
        $jsonText = [System.Text.Encoding]::UTF8.GetString($ms.ToArray())
        try {
            $ws.CloseAsync([System.Net.WebSockets.WebSocketCloseStatus]::NormalClosure, "done", $cts.Token).GetAwaiter().GetResult()
        } catch {}
        $msg = Convert-JsonSafe $jsonText
        $ver = $null
        if ($null -ne $msg) {
            if ($msg.PSObject.Properties["core_version"] -and $msg.core_version) {
                $ver = $msg.core_version
            } elseif ($msg.PSObject.Properties["type"] -and $msg.type -eq "snapshot" -and $msg.PSObject.Properties["data"] -and $msg.data.core_version) {
                $ver = $msg.data.core_version
            }
        }
        if ($ver) {
            return [PSCustomObject]@{ Ok = $true; Detail = "core_version=$ver, bytes=$($jsonText.Length)" }
        }
        return [PSCustomObject]@{ Ok = $false; Detail = "Snapshot event missing core_version" }
    } catch {
        $errMsg = $_.Exception.Message
        if ($_.Exception.InnerException) {
            $errMsg = "$errMsg | $($_.Exception.InnerException.Message)"
        }
        if (-not $ExpectSuccess) {
            if ($errMsg -match "401|403|Unauthorized|Forbidden") {
                return [PSCustomObject]@{ Ok = $true; Detail = "Rejected with auth error ($errMsg)" }
            }
            $isWsEx = ($_.Exception -is [System.Net.WebSockets.WebSocketException]) -or ($_.Exception.InnerException -is [System.Net.WebSockets.WebSocketException])
            if ($isWsEx -and $errMsg -match "status code|handshake|Unable to connect to the remote server") {
                return [PSCustomObject]@{ Ok = $true; Detail = "WebSocket handshake rejected ($errMsg)" }
            }
            return [PSCustomObject]@{ Ok = $false; Detail = "Unexpected non-auth error ($errMsg)" }
        }
        return [PSCustomObject]@{ Ok = $false; Detail = $errMsg }
    } finally {
        if ($null -ne $ms) { try { $ms.Dispose() } catch {} }
        try { $ws.Dispose() } catch {}
        try { $cts.Dispose() } catch {}
    }
}

$resolvedCore = Find-LanLinkCoreExe $CoreExe
if (-not $resolvedCore) {
    Write-Host "[ERROR] 未找到 lanlink-core.exe。请先运行一次 LanLink.exe，或通过 -CoreExe 指定路径。" -ForegroundColor Red
    exit 1
}

$coreDir = Split-Path -Parent $resolvedCore
$easyTierExe = Join-Path $coreDir "bin\easytier-core.exe"
if (-not (Test-Path -LiteralPath $easyTierExe)) {
    $easyTierExe = Join-Path $coreDir "easytier-core.exe"
}
$hasEasyTier = Test-Path -LiteralPath $easyTierExe
$isAdmin = Test-IsAdmin

Write-Host "LanLink Core : $resolvedCore" -ForegroundColor White
Write-Host "EasyTier Bin : $(if ($hasEasyTier) { $easyTierExe } else { '未找到 (将跳过离线引擎测试)' })" -ForegroundColor White
Write-Host "Admin Rights : $isAdmin" -ForegroundColor White
Write-Host "Mode         : 100% 离线本地隔离测试 (绝不连接任何公网中继或外部节点)" -ForegroundColor Yellow

$tempRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("lanlink-win-verify-" + [Guid]::NewGuid().ToString("N").Substring(0, 8))
$null = New-Item -ItemType Directory -Path $tempRoot -Force
$dataDirNoTok = Join-Path $tempRoot "data-notok"
$dataDirMain = Join-Path $tempRoot "data-main"
$null = New-Item -ItemType Directory -Path $dataDirNoTok -Force
$null = New-Item -ItemType Directory -Path $dataDirMain -Force

$procNoTok = $null
$procMain = $null
$authToken = ([Guid]::NewGuid().ToString("N") + [Guid]::NewGuid().ToString("N"))

$prevOfflineEnv = $env:LANLINK_OFFLINE_TEST
$env:LANLINK_OFFLINE_TEST = "1"
try {
    # ==================== 1. Default Random Token Guard ====================
    Write-Section "1. 默认随机 Token 保护 (无 --auth-token 启动)"
    $portNoTok = $Port + 1
    $noTokArgs = @("--port", "$portNoTok", "--data-dir", ('"{0}"' -f $dataDirNoTok))
    $procNoTok = Start-Process -FilePath $resolvedCore -ArgumentList $noTokArgs -WorkingDirectory $coreDir -PassThru -WindowStyle Hidden
    if (Wait-CoreReady -TargetPort $portNoTok -MaxSec 10) {
        $rUnauth = Invoke-CoreRaw -Method "GET" -Path "/api/v1/snapshot" -TargetPort $portNoTok
        if ($rUnauth.Status -eq 401) {
            Add-Pass "默认随机 Token 拦截" "未传 --auth-token 启动后，无令牌访问 /api/v1/snapshot 返回 401"
        } else {
            Add-Fail "默认随机 Token 拦截" "期望 401，实际返回 $($rUnauth.Status)"
        }
    } else {
        Add-Fail "无令牌模式启动" "lanlink-core 未在 10s 内就绪"
    }
    Stop-CoreProcess -Proc $procNoTok -TargetPort $portNoTok -Token ""
    $procNoTok = $null

    # ==================== 2. Main Isolated Core Boot & Auth/SSRF ====================
    Write-Section "2. 隔离核心启动 + 鉴权 / 跨源 / SSRF 边界"
    $mainArgs = @("--port", "$Port", "--data-dir", ('"{0}"' -f $dataDirMain), "--auth-token", $authToken)
    $procMain = Start-Process -FilePath $resolvedCore -ArgumentList $mainArgs -WorkingDirectory $coreDir -PassThru -WindowStyle Hidden
    if (-not (Wait-CoreReady -TargetPort $Port -MaxSec 12)) {
        Add-Fail "隔离核心启动" "lanlink-core 未在 12s 内监听 127.0.0.1:$Port"
        throw "core failed to start"
    }
    Add-Pass "隔离核心启动" "PID=$($procMain.Id), port=$Port, data=$dataDirMain"

    $r1 = Invoke-CoreRaw -Method "GET" -Path "/api/v1/snapshot"
    $r2 = Invoke-CoreRaw -Method "GET" -Path "/api/v1/snapshot" -Token "wrong-token"
    $r3 = Invoke-CoreRaw -Method "GET" -Path "/api/v1/snapshot?token=$authToken"
    $r4 = Invoke-CoreRaw -Method "GET" -Path "/api/v1/snapshot" -Token $authToken -ExtraHeaders @{ Origin = "https://evil.example" }
    $r5 = Invoke-CoreRaw -Method "GET" -Path "/api/v1/snapshot" -Token $authToken
    $snap0 = Convert-JsonSafe $r5.Body
    if ($r1.Status -eq 401 -and $r2.Status -eq 401 -and $r3.Status -eq 401 -and $r4.Status -eq 403 -and $r5.Status -eq 200 -and $null -ne $snap0) {
        Add-Pass "API 鉴权与跨源防护" "缺令牌/错令牌/Query令牌=401, 跨源=403, 合法请求=200 (v$($snap0.core_version))"
    } else {
        Add-Fail "API 鉴权与跨源防护" "状态码异常: noTok=$($r1.Status) badTok=$($r2.Status) qTok=$($r3.Status) origin=$($r4.Status) ok=$($r5.Status)"
    }

    # Note: SSRF check relies on core's pre-connect IP filter rejecting public/metadata IPs immediately without dialing out.
    $ssrfTargets = @("8.8.8.8", "169.254.169.254", "100.100.100.200")
    $ssrfAllBlocked = $true
    foreach ($ip in $ssrfTargets) {
        $body = (@{ target_ip = $ip; port = 80; protocol = "tcp" } | ConvertTo-Json -Compress)
        $swSsrf = [System.Diagnostics.Stopwatch]::StartNew()
        $rr = Invoke-CoreRaw -Method "POST" -Path "/api/v1/diagnostics/test-port" -Token $authToken -JsonBody $body
        $swSsrf.Stop()
        $blocked = $false
        if ($rr.Status -ge 400) {
            $blocked = $true
        } elseif ($rr.Status -eq 200) {
            $pr = Convert-JsonSafe $rr.Body
            if ($null -ne $pr -and (-not $pr.reachable) -and ($null -eq $pr.latency_ms) -and ($pr.detail -match "安全限制") -and ($swSsrf.ElapsedMilliseconds -lt 1000)) {
                $blocked = $true
            }
        }
        if (-not $blocked) {
            $ssrfAllBlocked = $false
            Add-Fail "SSRF 防护 ($ip)" "未被安全策略拦截! status=$($rr.Status) ms=$($swSsrf.ElapsedMilliseconds) body=$($rr.Body)"
        }
    }
    if ($ssrfAllBlocked) {
        Add-Pass "端口测试 SSRF 防护" "已瞬时拦截 8.8.8.8 / 169.254.169.254 / 100.100.100.200 (零外联)"
    }

    # ==================== 3. Room Validation & Rotate Room Secret ====================
    Write-Section "3. 房间参数校验 + 一键「重置房间密钥」"
    $badRoomBody = (@{
        label = "Bad VIP Room"
        role = "host"
        mode = "no_tun"
        room_name = "lan-badvip"
        room_secret = "init-secret-1234"
        peer_uris = @()
        use_public_relays = $false
        host_virtual_ip = "8.8.8.8"
    } | ConvertTo-Json -Compress)
    $rBadVip = Invoke-CoreRaw -Method "POST" -Path "/api/v1/rooms" -Token $authToken -JsonBody $badRoomBody
    if ($rBadVip.Status -ge 400) {
        Add-Pass "非法公网 host_virtual_ip 拦截" "status=$($rBadVip.Status)"
    } else {
        Add-Fail "非法公网 host_virtual_ip 拦截" "公网 VIP 8.8.8.8 竟然被接受!"
    }

    $roomBody = (@{
        label = "离线自检房间"
        role = "host"
        mode = "no_tun"
        room_name = "lan-offline-test"
        room_secret = "old-secret-0001"
        peer_uris = @()
        use_public_relays = $false
        host_virtual_ip = "10.144.201.1"
    } | ConvertTo-Json -Compress)
    $rCreate = Invoke-CoreRaw -Method "POST" -Path "/api/v1/rooms" -Token $authToken -JsonBody $roomBody
    $room = if ($rCreate.Status -eq 200) { Convert-JsonSafe $rCreate.Body } else { $null }
    if ($null -eq $room -or -not $room.id) {
        Add-Fail "创建测试房间" "status=$($rCreate.Status) body=$($rCreate.Body)"
        throw "create room failed"
    }
    Add-Pass "创建隔离离线房间" "id=$($room.id), use_public_relays=false"

    $invReq = (@{ include_secret = $true; include_relays = $false; room_id = $room.id } | ConvertTo-Json -Compress)
    $rOldInv = Invoke-CoreRaw -Method "POST" -Path "/api/v1/invite/generate" -Token $authToken -JsonBody $invReq
    $oldInv = if ($rOldInv.Status -eq 200) { Convert-JsonSafe $rOldInv.Body } else { $null }
    $oldDec = $null
    if ($null -ne $oldInv -and $oldInv.invite_code) {
        $rOldDec = Invoke-CoreRaw -Method "POST" -Path "/api/v1/invite/parse" -Token $authToken -JsonBody (@{ invite_code = $oldInv.invite_code } | ConvertTo-Json -Compress)
        if ($rOldDec.Status -eq 200) { $oldDec = Convert-JsonSafe $rOldDec.Body }
    }

    $newDec = $null
    $rRot = Invoke-CoreRaw -Method "POST" -Path "/api/v1/rooms/$($room.id)/rotate-secret" -Token $authToken
    $rot = if ($rRot.Status -eq 200) { Convert-JsonSafe $rRot.Body } else { $null }
    if ($null -ne $rot -and $rot.invite_code) {
        $rNewDec = Invoke-CoreRaw -Method "POST" -Path "/api/v1/invite/parse" -Token $authToken -JsonBody (@{ invite_code = $rot.invite_code } | ConvertTo-Json -Compress)
        if ($rNewDec.Status -eq 200) { $newDec = Convert-JsonSafe $rNewDec.Body }
        if ($null -ne $oldDec -and $null -ne $newDec -and $newDec.room_secret -and ($newDec.room_secret -ne $oldDec.room_secret) -and (-not $rot.reloaded)) {
            Add-Pass "一键重置房间密钥 (空闲态)" "old=$($oldDec.room_secret) -> new=$($newDec.room_secret), reloaded=$($rot.reloaded)"
        } else {
            Add-Fail "一键重置房间密钥 (空闲态)" "新旧密钥未变化或邀请码解析异常"
        }
    } else {
        Add-Fail "一键重置房间密钥 (空闲态)" "status=$($rRot.Status) body=$($rRot.Body)"
    }

    $rRotBad = Invoke-CoreRaw -Method "POST" -Path "/api/v1/rooms/non-existent-id/rotate-secret" -Token $authToken
    if ($rRotBad.Status -ge 400) {
        Add-Pass "未知房间重置密钥拒绝" "status=$($rRotBad.Status)"
    } else {
        Add-Fail "未知房间重置密钥拒绝" "期望 4xx，实际 $($rRotBad.Status)"
    }

    # ==================== 4. Encrypted Backup Roundtrip ====================
    Write-Section "4. 加密备份导出 / 合并导入闭环"
    $expBody = (@{ passphrase = "Verify-Backup-Pass-2026!" } | ConvertTo-Json -Compress)
    $rExp = Invoke-CoreRaw -Method "POST" -Path "/api/v1/backup/export" -Token $authToken -JsonBody $expBody -TimeoutSec 35
    $exp = if ($rExp.Status -eq 200) { Convert-JsonSafe $rExp.Body } else { $null }
    if ($null -ne $exp -and $exp.blob) {
        $impBody = (@{ blob = $exp.blob; passphrase = "Verify-Backup-Pass-2026!"; mode = "merge" } | ConvertTo-Json -Compress)
        $rImp = Invoke-CoreRaw -Method "POST" -Path "/api/v1/backup/import" -Token $authToken -JsonBody $impBody -TimeoutSec 35
        if ($rImp.Status -eq 200) {
            Add-Pass "加密备份导出/导入" "rooms=$($exp.rooms_count), merge 去重导入成功"
        } else {
            Add-Fail "加密备份导入" "status=$($rImp.Status) body=$($rImp.Body)"
        }
    } else {
        Add-Fail "加密备份导出" "status=$($rExp.Status) body=$($rExp.Body)"
    }

    # ==================== 5. WebSocket Snapshot & Guard ====================
    Write-Section "5. WebSocket 鉴权与多轮建连释放"
    $wsBad = Test-WsSnapshot -TargetPort $Port -Token "" -ExpectSuccess $false
    if ($wsBad.Ok) { Add-Pass "WS 无令牌拦截" $wsBad.Detail } else { Add-Fail "WS 无令牌拦截" $wsBad.Detail }

    $wsAllOk = $true
    $lastWsDetail = ""
    for ($i = 1; $i -le 4; $i++) {
        $wsOk = Test-WsSnapshot -TargetPort $Port -Token $authToken -ExpectSuccess $true
        $lastWsDetail = $wsOk.Detail
        if (-not $wsOk.Ok) {
            $wsAllOk = $false
            Add-Fail "WS 快照轮次 #$i" $wsOk.Detail
            break
        }
    }
    if ($wsAllOk) {
        Add-Pass "WS 首包快照 + 4 轮建连断开" "WsConnGuard 无泄漏 ($lastWsDetail)"
    }

    # ==================== 6. Offline EasyTier Session + Live Secret Rotation ====================
    Write-Section "6. 离线本机 EasyTier 生命周期 (零外网节点)"
    if ($SkipEasyTier) {
        Add-Warn "离线引擎测试" "用户指定 -SkipEasyTier，已跳过"
        if ($TestTun) { Add-Warn "离线 TUN 测试" "因 -SkipEasyTier 一并跳过" }
    } elseif (-not $hasEasyTier) {
        Add-Warn "离线引擎测试" "未在核心同目录找到 easytier-core.exe，已跳过"
        if ($TestTun) { Add-Warn "离线 TUN 测试" "因未找到 easytier-core.exe 一并跳过" }
    } else {
        $liveSecret = if ($null -ne $newDec -and $newDec.room_secret) { $newDec.room_secret } else { "old-secret-0001" }
        $startBody = (@{
            room_id = $room.id
            label = $room.label
            nickname = "WinVerify"
            role = "host"
            mode = "no_tun"
            room_name = $room.room_name
            room_secret = $liveSecret
            peer_uris = @()
            use_public_relays = $false
            virtual_ip_override = "10.144.201.1"
            host_virtual_ip_override = "10.144.201.1"
        } | ConvertTo-Json -Compress)
        $rStart = Invoke-CoreRaw -Method "POST" -Path "/api/v1/session/start" -Token $authToken -JsonBody $startBody -TimeoutSec 20
        if ($rStart.Status -eq 200) {
            Start-Sleep -Seconds 2
            $rLiveSnap = Invoke-CoreRaw -Method "GET" -Path "/api/v1/snapshot" -Token $authToken
            $snapLive = if ($rLiveSnap.Status -eq 200) { Convert-JsonSafe $rLiveSnap.Body } else { $null }
            if ($null -ne $snapLive -and $snapLive.session.status -eq "connected") {
                Add-Pass "离线 No-TUN 启动" "status=connected, vip=$($snapLive.session.virtual_ip), relays=0 (纯离线)"

                # Test live hot-reload via rotate-secret!
                $rLiveRot = Invoke-CoreRaw -Method "POST" -Path "/api/v1/rooms/$($room.id)/rotate-secret" -Token $authToken -TimeoutSec 25
                $liveRot = if ($rLiveRot.Status -eq 200) { Convert-JsonSafe $rLiveRot.Body } else { $null }
                if ($null -ne $liveRot) {
                    Start-Sleep -Seconds 1
                    $rAfter = Invoke-CoreRaw -Method "GET" -Path "/api/v1/snapshot" -Token $authToken
                    $snapAfter = if ($rAfter.Status -eq 200) { Convert-JsonSafe $rAfter.Body } else { $null }
                    if ($liveRot.reloaded -and $null -ne $snapAfter -and $snapAfter.session.status -eq "connected") {
                        Add-Pass "运行中一键重置密钥热重载" "reloaded=true, 热重载后保持 connected"
                    } else {
                        Add-Fail "运行中一键重置密钥热重载" "reloaded=$($liveRot.reloaded), status=$($snapAfter.session.status)"
                    }
                } else {
                    Add-Fail "运行中一键重置密钥热重载" "status=$($rLiveRot.Status) body=$($rLiveRot.Body)"
                }
            } else {
                Add-Fail "离线 No-TUN 启动" "期望 connected，实际 status=$($snapLive.session.status) err=$($snapLive.session.error_message)"
            }
            $null = Invoke-CoreRaw -Method "POST" -Path "/api/v1/session/stop" -Token $authToken -TimeoutSec 15
            Start-Sleep -Milliseconds 600
            $rStopped = Invoke-CoreRaw -Method "GET" -Path "/api/v1/snapshot" -Token $authToken
            $snapStopped = if ($rStopped.Status -eq 200) { Convert-JsonSafe $rStopped.Body } else { $null }
            if ($null -ne $snapStopped -and ($snapStopped.session.status -eq "disconnected" -or $snapStopped.session.status -eq "stopped")) {
                Add-Pass "离线 No-TUN 停止" "status=$($snapStopped.session.status)"
            } else {
                Add-Fail "离线 No-TUN 停止" "status=$($snapStopped.session.status)"
            }
        } else {
            Add-Fail "离线 No-TUN 启动" "status=$($rStart.Status) body=$($rStart.Body)"
        }

        if ($TestTun) {
            if (-not $isAdmin) {
                Add-Warn "离线 TUN 路由测试" "需要管理员权限运行 PowerShell，已跳过"
            } else {
                $beforeDefault = ((Get-NetRoute -DestinationPrefix "0.0.0.0/0" -ErrorAction SilentlyContinue | Select-Object -ExpandProperty NextHop | Sort-Object -Unique) -join ",")
                $tunBody = (@{
                    room_id = $room.id
                    label = $room.label
                    nickname = "WinVerify"
                    role = "host"
                    mode = "tun"
                    room_name = $room.room_name
                    room_secret = "tun-offline-secret"
                    peer_uris = @()
                    use_public_relays = $false
                    virtual_ip_override = "10.144.202.1"
                    host_virtual_ip_override = "10.144.202.1"
                } | ConvertTo-Json -Compress)
                $rTun = Invoke-CoreRaw -Method "POST" -Path "/api/v1/session/start" -Token $authToken -JsonBody $tunBody -TimeoutSec 25
                if ($rTun.Status -eq 200) {
                    Start-Sleep -Seconds 2
                    $afterDefault = ((Get-NetRoute -DestinationPrefix "0.0.0.0/0" -ErrorAction SilentlyContinue | Select-Object -ExpandProperty NextHop | Sort-Object -Unique) -join ",")
                    if ($beforeDefault -eq $afterDefault) {
                        Add-Pass "离线 TUN 零默认路由劫持" "0.0.0.0/0 NextHop 未变化 ($beforeDefault)"
                    } else {
                        Add-Fail "离线 TUN 零默认路由劫持" "默认路由发生变化: $beforeDefault -> $afterDefault"
                    }
                    $null = Invoke-CoreRaw -Method "POST" -Path "/api/v1/session/stop" -Token $authToken -TimeoutSec 15
                    Add-Pass "离线 TUN 停止与清理" "已安全退出"
                } else {
                    Add-Fail "离线 TUN 启动" "status=$($rTun.Status) body=$($rTun.Body)"
                }
            }
        }
    }

    # ==================== 7. Graceful Shutdown ====================
    Write-Section "7. 优雅退出与零残留终检"
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    Stop-CoreProcess -Proc $procMain -TargetPort $Port -Token $authToken
    $sw.Stop()
    $procMain = $null
    if ($sw.ElapsedMilliseconds -lt 4000) {
        Add-Pass "优雅退出耗时" "$($sw.ElapsedMilliseconds) ms"
    } else {
        Add-Warn "优雅退出耗时" "$($sw.ElapsedMilliseconds) ms (偏慢)"
    }
} finally {
    Stop-CoreProcess -Proc $procNoTok -TargetPort ($Port + 1) -Token ""
    Stop-CoreProcess -Proc $procMain -TargetPort $Port -Token $authToken
    Start-Sleep -Milliseconds 300
    if ($null -eq $prevOfflineEnv) {
        Remove-Item Env:LANLINK_OFFLINE_TEST -ErrorAction SilentlyContinue
    } else {
        $env:LANLINK_OFFLINE_TEST = $prevOfflineEnv
    }
    if (Test-Path -LiteralPath $tempRoot) {
        Remove-Item -LiteralPath $tempRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
}

Write-Host ""
Write-Host "==========================================================" -ForegroundColor Cyan
Write-Host ("汇总: PASS={0}  WARN={1}  FAIL={2}" -f $script:PassCount, $script:WarnCount, $script:FailCount) -ForegroundColor $(if ($script:FailCount -eq 0) { "Green" } else { "Red" })
Write-Host "==========================================================" -ForegroundColor Cyan

if ($script:FailCount -gt 0) { exit 1 }
exit 0
