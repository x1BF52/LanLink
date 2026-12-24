<#
.SYNOPSIS
    LanLink Android 真机 ADB 离线自动化自检脚本 (兼容 PowerShell 5.1 / 7+)
.DESCRIPTION
    通过 USB 或无线调试 ADB 连接安卓真机，全程【不连接任何公网中继或外部组网节点】，自动验证：
      1. ADB 与设备环境检查（确认 arm64-v8a 架构与在线状态）
      2. 可选 APK 覆盖安装测试（验证与旧版签名指纹兼容，无 INSTALL_FAILED_UPDATE_INCOMPATIBLE）
      3. 冷启动 + Logcat 监控（检查进程存活、无 FATAL EXCEPTION / UnsatisfiedLinkError / JNI 错误 / ANR）
      4. 本地端口映射 (adb forward -> 手机内嵌 127.0.0.1:17890) 离线探测：
         - /api/v1/health 返回 200、auth_required=true，且不泄露敏感路径/PID（Android 隐私加固）
         - /api/v1/snapshot 无令牌返回 401（防止手机上其他 App 跨应用访问）
         - /api/v1/snapshot 伪造跨源 Origin 返回 403
         - /api/v1/ws 无令牌握手被拒绝
      5. 退后台 -> 回前台存活与零崩溃复检
      6. 可选交互模式 (-InteractiveVpnCheck)：引导你在手机上点 2 下实测免 VPN / TUN 授权启停并抓取 LanLinkVpnService 日志
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File .\scripts\verify-android-adb.ps1
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File .\scripts\verify-android-adb.ps1 -ApkPath ".\LanLink-android-arm64.apk"
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File .\scripts\verify-android-adb.ps1 -ApkPath ".\LanLink-android-arm64.apk" -InteractiveVpnCheck
#>
[CmdletBinding()]
param(
    [string]$ApkPath = "",
    [string]$AdbExe = "",
    [string]$Serial = "",
    [int]$LocalPort = 17995,
    [switch]$InteractiveVpnCheck
)

$ErrorActionPreference = "Stop"

$script:PackageName = "com.lanlink.app"
$script:MainActivity = "com.lanlink.app/.MainActivity"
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

function Convert-JsonSafe([string]$Text) {
    if ([string]::IsNullOrWhiteSpace($Text)) { return $null }
    try {
        return ($Text | ConvertFrom-Json)
    } catch {
        return $null
    }
}

function Find-AdbExe([string]$Hint) {
    if ($Hint -and (Test-Path -LiteralPath $Hint -PathType Leaf)) {
        return (Resolve-Path -LiteralPath $Hint).Path
    }
    $cmd = Get-Command "adb" -ErrorAction SilentlyContinue
    if ($cmd -and $cmd.Source) {
        return $cmd.Source
    }
    $candidates = @(
        (Join-Path $env:LOCALAPPDATA "Android\Sdk\platform-tools\adb.exe"),
        (Join-Path $env:USERPROFILE "AppData\Local\Android\Sdk\platform-tools\adb.exe"),
        "C:\Android\platform-tools\adb.exe"
    )
    foreach ($p in $candidates) {
        if ($p -and (Test-Path -LiteralPath $p -PathType Leaf)) {
            return $p
        }
    }
    return $null
}

function Find-ApkPath([string]$Hint) {
    # Never silently overwrite-install a random APK from CWD/dist unless -ApkPath was explicitly passed!
    if ([string]::IsNullOrWhiteSpace($Hint)) {
        return ""
    }
    if (Test-Path -LiteralPath $Hint -PathType Leaf) {
        return (Resolve-Path -LiteralPath $Hint).Path
    }
    return ""
}

function Invoke-Adb {
    param(
        [string[]]$AdbArgs,
        [switch]$NoSerial,
        [int]$TimeoutMs = 15000
    )
    $allArgs = New-Object System.Collections.Generic.List[string]
    if (-not $NoSerial -and $script:ResolvedSerial) {
        $allArgs.Add("-s")
        $allArgs.Add($script:ResolvedSerial)
    }
    foreach ($a in $AdbArgs) {
        $allArgs.Add($a)
    }
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $script:ResolvedAdb
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.CreateNoWindow = $true
    $psi.StandardOutputEncoding = [System.Text.Encoding]::UTF8
    $psi.StandardErrorEncoding = [System.Text.Encoding]::UTF8
    $escaped = @()
    foreach ($a in $allArgs) {
        if ($null -eq $a) { $a = "" }
        if ($a.Length -eq 0 -or $a -match '[\s"]') {
            # Windows C runtime argv rules: double backslashes before quotes and trailing backslashes inside quotes.
            $q = $a -replace '(\\*)"', '$1$1\"'
            $q = $q -replace '(\\+)$', '$1$1'
            $escaped += ('"{0}"' -f $q)
        } else {
            $escaped += $a
        }
    }
    $psi.Arguments = ($escaped -join " ")
    $proc = New-Object System.Diagnostics.Process
    $proc.StartInfo = $psi
    try {
        $null = $proc.Start()
        $stdoutTask = $proc.StandardOutput.ReadToEndAsync()
        $stderrTask = $proc.StandardError.ReadToEndAsync()
        if (-not $proc.WaitForExit($TimeoutMs)) {
            try { $proc.Kill() } catch {}
            return [PSCustomObject]@{ ExitCode = -1; StdOut = ""; StdErr = "adb command timed out after $($TimeoutMs / 1000)s" }
        }
        $outText = if ($stdoutTask.Wait(3000)) { $stdoutTask.Result } else { "" }
        $errText = if ($stderrTask.Wait(3000)) { $stderrTask.Result } else { "" }
        return [PSCustomObject]@{ ExitCode = $proc.ExitCode; StdOut = $outText; StdErr = $errText }
    } finally {
        $proc.Dispose()
    }
}

function Invoke-HttpRaw {
    param(
        [string]$Method,
        [string]$Path,
        [hashtable]$ExtraHeaders = $null,
        [int]$TimeoutSec = 10
    )
    $uri = "http://127.0.0.1:$LocalPort$Path"
    $resp = $null
    $sr = $null
    try {
        $req = [System.Net.HttpWebRequest]::Create($uri)
        $req.Method = $Method
        $req.Proxy = $null
        $req.Timeout = $TimeoutSec * 1000
        $req.ReadWriteTimeout = $TimeoutSec * 1000
        $req.KeepAlive = $false
        if ($ExtraHeaders) {
            foreach ($k in $ExtraHeaders.Keys) {
                if ($k -ieq "Origin") {
                    $req.Headers.Add("Origin", [string]$ExtraHeaders[$k])
                } else {
                    $req.Headers[$k] = [string]$ExtraHeaders[$k]
                }
            }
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
        if ($null -ne $sr) { try { $sr.Dispose() } catch {} }
        if ($null -ne $resp) { try { $resp.Close() } catch {} }
    }
}

function Get-AppPid {
    $r = Invoke-Adb -AdbArgs @("shell", "pidof", $script:PackageName) -TimeoutMs 5000
    $m = [regex]::Match($r.StdOut, '\d+')
    if ($m.Success) { return $m.Value }

    $r2 = Invoke-Adb -AdbArgs @("shell", "ps", "-A") -TimeoutMs 5000
    foreach ($ln in ($r2.StdOut -split "`r?`n")) {
        if ($ln -match ("\s" + [regex]::Escape($script:PackageName) + "\s*$")) {
            $cols = ($ln.Trim() -split "\s+")
            if ($cols.Length -ge 2 -and $cols[1] -match '^\d+$') {
                return $cols[1]
            }
        }
    }
    return ""
}

function Test-WsUnauthRejected([int]$TargetPort) {
    $ws = $null
    $cts = $null
    try {
        try { Add-Type -AssemblyName System.Net.WebSockets.Client -ErrorAction SilentlyContinue } catch {}
        $ws = New-Object System.Net.WebSockets.ClientWebSocket
        try { $ws.Options.Proxy = $null } catch {}
        $cts = New-Object System.Threading.CancellationTokenSource(5000)
        $url = "ws://127.0.0.1:$TargetPort/api/v1/ws"
        $ws.ConnectAsync([Uri]$url, $cts.Token).GetAwaiter().GetResult()
        return [PSCustomObject]@{ Ok = $false; Detail = "Expected 401 rejection but WS connected without token" }
    } catch {
        $ex = $_.Exception
        $inner = $ex.InnerException
        $errMsg = $ex.Message
        if ($null -ne $inner) {
            $errMsg = "$errMsg | $($inner.Message)"
        }
        $isTimeout = ($ex -is [System.OperationCanceledException]) -or ($null -ne $inner -and $inner -is [System.OperationCanceledException])
        if ((-not $isTimeout) -and ($errMsg -match "401|403|Unauthorized|Forbidden")) {
            return [PSCustomObject]@{ Ok = $true; Detail = "Handshake rejected with auth error ($errMsg)" }
        }
        return [PSCustomObject]@{ Ok = $false; Detail = "Expected 401/403 auth rejection, got: $errMsg" }
    } finally {
        if ($null -ne $ws) { try { $ws.Dispose() } catch {} }
        if ($null -ne $cts) { try { $cts.Dispose() } catch {} }
    }
}

function Check-LogcatHealth([string]$StageName) {
    $rLog = Invoke-Adb -AdbArgs @("logcat", "-d", "-t", "500", "-v", "brief")
    if ($rLog.ExitCode -ne 0) {
        Add-Warn "Logcat 采集 ($StageName)" "读取失败: $($rLog.StdErr)"
        return
    }
    $lines = $rLog.StdOut -split "`r?`n"
    $badLines = @()
    foreach ($ln in $lines) {
        if ($ln -match "FATAL EXCEPTION|UnsatisfiedLinkError|JNI DETECTED ERROR|ANR in com\.lanlink\.app|LanLinkCoreJni.*(failed|error|exception)") {
            $badLines += $ln.Trim()
        }
    }
    if ($badLines.Count -eq 0) {
        Add-Pass "Logcat 崩溃/JNI 检查 ($StageName)" "无 FATAL / UnsatisfiedLinkError / JNI 错误 / ANR"
    } else {
        $preview = ($badLines | Select-Object -First 3) -join " || "
        Add-Fail "Logcat 崩溃/JNI 检查 ($StageName)" "发现 $($badLines.Count) 条异常: $preview"
    }
}

$script:ResolvedAdb = Find-AdbExe $AdbExe
if (-not $script:ResolvedAdb) {
    Write-Host "[ERROR] 未找到 adb.exe。请安装 Android Platform-Tools 并加入 PATH，或通过 -AdbExe 指定路径。" -ForegroundColor Red
    exit 1
}

$script:ResolvedSerial = $Serial
$forwardCreated = $false

try {
    # ==================== 1. ADB & Device Check ====================
    Write-Section "1. ADB 与安卓真机连接检查"
    $rDev = Invoke-Adb -AdbArgs @("devices") -NoSerial
    if ($rDev.ExitCode -ne 0) {
        Add-Fail "adb devices" $rDev.StdErr
        throw "adb devices failed"
    }
    $onlineDevices = @()
    foreach ($line in ($rDev.StdOut -split "`r?`n")) {
        if ($line -match "^(\S+)\s+device\s*$") {
            $onlineDevices += $Matches[1]
        }
    }
    if ($onlineDevices.Count -eq 0) {
        Add-Fail "设备连接" "未检测到已授权的在线设备（请开启 USB 调试并在手机端允许调试）"
        throw "no online adb device"
    }
    if (-not $script:ResolvedSerial) {
        if ($onlineDevices.Count -gt 1) {
            Add-Fail "多设备安全保护" "检测到 $($onlineDevices.Count) 台在线设备 ($($onlineDevices -join ', '))，为防误操作其他手机已中止，请显式传 -Serial <设备号>"
            throw "multiple adb devices without -Serial"
        }
        $script:ResolvedSerial = $onlineDevices[0]
    } elseif ($onlineDevices -notcontains $script:ResolvedSerial) {
        Add-Fail "指定设备在线检查" "设备 $($script:ResolvedSerial) 不在在线列表 ($($onlineDevices -join ', '))"
        throw "selected device offline"
    }

    $model = (Invoke-Adb -AdbArgs @("shell", "getprop", "ro.product.model")).StdOut.Trim()
    $androidVer = (Invoke-Adb -AdbArgs @("shell", "getprop", "ro.build.version.release")).StdOut.Trim()
    $abiList = (Invoke-Adb -AdbArgs @("shell", "getprop", "ro.product.cpu.abilist")).StdOut.Trim()
    if (-not $abiList) {
        $abiList = (Invoke-Adb -AdbArgs @("shell", "getprop", "ro.product.cpu.abi")).StdOut.Trim()
    }
    Add-Pass "ADB 真机就绪" "serial=$($script:ResolvedSerial), model=$model, Android=$androidVer, abi=$abiList"
    if ($abiList -notmatch "arm64-v8a") {
        Add-Fail "CPU 架构检查" "设备不支持 arm64-v8a ($abiList)"
        throw "unsupported abi"
    }

    # ==================== 2. Optional APK Install / Overwrite Upgrade ====================
    Write-Section "2. APK 安装 / 覆盖升级签名兼容性检查"
    $resolvedApk = Find-ApkPath $ApkPath
    if ($ApkPath -and -not $resolvedApk) {
        Add-Fail "APK 路径检查" "找不到指定的 APK 文件: $ApkPath"
        throw "apk not found"
    }
    $pkgCheck = Invoke-Adb -AdbArgs @("shell", "pm", "path", $script:PackageName)
    $wasInstalled = ($pkgCheck.ExitCode -eq 0 -and $pkgCheck.StdOut -match "package:")
    if ($resolvedApk) {
        Write-Host "  APK 文件: $resolvedApk" -ForegroundColor White
        $rInst = Invoke-Adb -AdbArgs @("install", "-r", $resolvedApk) -TimeoutMs 90000
        $instText = ($rInst.StdOut + " " + $rInst.StdErr).Trim()
        if ($rInst.ExitCode -eq 0 -and $instText -match "Success") {
            $modeLabel = if ($wasInstalled) { "覆盖升级安装成功（证书指纹兼容无冲突）" } else { "全新安装成功" }
            Add-Pass "APK 安装" $modeLabel
        } else {
            Add-Fail "APK 安装" "exit=$($rInst.ExitCode) out=$instText"
            throw "apk install failed"
        }
    } elseif ($wasInstalled) {
        Add-Warn "APK 安装" "未指定 -ApkPath，将直接测试手机中已安装的 $($script:PackageName)"
    } else {
        Add-Fail "应用未安装" "手机未安装 $($script:PackageName) 且未提供 -ApkPath"
        throw "app not installed"
    }

    # ==================== 3. Cold Start + Logcat Watch ====================
    Write-Section "3. 冷启动与 JNI 加载自检 (离线，无外网连接)"
    $null = Invoke-Adb -AdbArgs @("shell", "am", "force-stop", $script:PackageName)
    Start-Sleep -Milliseconds 500
    $null = Invoke-Adb -AdbArgs @("logcat", "-c")

    $rStart = Invoke-Adb -AdbArgs @("shell", "am", "start", "-W", "-n", $script:MainActivity)
    if ($rStart.ExitCode -eq 0 -and ($rStart.StdOut -match "Status:\s*ok")) {
        Add-Pass "冷启动 MainActivity" "Activity 启动成功"
    } else {
        Add-Fail "冷启动 MainActivity" "exit=$($rStart.ExitCode) out=$($rStart.StdOut.Trim()) err=$($rStart.StdErr.Trim())"
    }

    Start-Sleep -Seconds 5
    $appPid = Get-AppPid
    if ($appPid) {
        Add-Pass "App 进程存活" "PID=$appPid"
    } else {
        Add-Fail "App 进程存活" "启动 5 秒后进程已退出（可能闪退）"
    }
    Check-LogcatHealth "冷启动 5s"

    # ==================== 4. Embedded Core Loopback Probe (via adb forward) ====================
    Write-Section "4. 内嵌核心健康与跨应用安全隔离 (adb forward 离线回环)"
    $rFwd = Invoke-Adb -AdbArgs @("forward", "tcp:$LocalPort", "tcp:17890")
    if ($rFwd.ExitCode -ne 0) {
        Add-Fail "adb forward" $rFwd.StdErr.Trim()
        throw "adb forward failed"
    }
    $forwardCreated = $true

    $healthReady = $false
    $healthObj = $null
    $deadline = (Get-Date).AddSeconds(12)
    while ((Get-Date) -lt $deadline) {
        $rh = Invoke-HttpRaw -Method "GET" -Path "/api/v1/health" -TimeoutSec 2
        if ($rh.Status -eq 200) {
            $healthObj = Convert-JsonSafe $rh.Body
            if ($null -ne $healthObj -and $healthObj.status -eq "ok") {
                $healthReady = $true
                break
            }
        }
        Start-Sleep -Milliseconds 300
    }

    if ($healthReady) {
        $hasLeakedPid = ($null -ne $healthObj.PSObject.Properties["pid"])
        $hasLeakedDir = ($null -ne $healthObj.PSObject.Properties["data_dir"])
        if ($healthObj.auth_required -eq $true -and (-not $hasLeakedPid) -and (-not $hasLeakedDir)) {
            Add-Pass "内嵌核心 /health 与隐私加固" "v$($healthObj.version), auth_required=true, 无敏感 pid/data_dir 泄露"
        } else {
            Add-Fail "内嵌核心 /health 与隐私加固" "auth_required=$($healthObj.auth_required), pidLeak=$hasLeakedPid, dirLeak=$hasLeakedDir"
        }

        $rNoTok = Invoke-HttpRaw -Method "GET" -Path "/api/v1/snapshot"
        $rEvilOrigin = Invoke-HttpRaw -Method "GET" -Path "/api/v1/snapshot" -ExtraHeaders @{ Origin = "https://evil.example" }
        if ($rNoTok.Status -eq 401 -and ($rEvilOrigin.Status -eq 403 -or $rEvilOrigin.Status -eq 401)) {
            Add-Pass "跨应用本地 API 隔离" "无令牌=/snapshot->$($rNoTok.Status), 跨源Origin->$($rEvilOrigin.Status)"
        } else {
            Add-Fail "跨应用本地 API 隔离" "期望 401/403，实际 noTok=$($rNoTok.Status) origin=$($rEvilOrigin.Status)"
        }

        $wsCheck = Test-WsUnauthRejected -TargetPort $LocalPort
        if ($wsCheck.Ok) {
            Add-Pass "跨应用 WS 无令牌拦截" $wsCheck.Detail
        } else {
            Add-Fail "跨应用 WS 无令牌拦截" $wsCheck.Detail
        }
    } else {
        Add-Fail "内嵌核心 /health" "12 秒内未能通过 adb forward 访问 127.0.0.1:17890（确认核心线程是否启动）"
    }

    # ==================== 5. Background / Foreground Lifecycle ====================
    Write-Section "5. 退后台 -> 回前台存活复检"
    Write-Host "  -> 记录切后台前进程 PID..." -ForegroundColor DarkGray
    $pidBeforeBg = Get-AppPid
    Write-Host "  -> 切回桌面（使用 HOME Intent，免安全输入权限）..." -ForegroundColor DarkGray
    $rHome = Invoke-Adb -AdbArgs @("shell", "am", "start", "-a", "android.intent.action.MAIN", "-c", "android.intent.category.HOME")
    if ($rHome.ExitCode -ne 0) {
        Add-Warn "切回桌面" "HOME Intent 返回 $($rHome.ExitCode): $($rHome.StdErr.Trim())"
    }
    Start-Sleep -Seconds 2
    Write-Host "  -> 探测后台内嵌核心 /health..." -ForegroundColor DarkGray
    $rhBg = Invoke-HttpRaw -Method "GET" -Path "/api/v1/health" -TimeoutSec 3
    Write-Host "  -> 拉回 LanLink 前台..." -ForegroundColor DarkGray
    $rBack = Invoke-Adb -AdbArgs @("shell", "am", "start", "-f", "0x10200000", "-n", $script:MainActivity) -TimeoutMs 8000
    if ($rBack.ExitCode -ne 0) {
        Write-Host "  -> am start 返回 $($rBack.ExitCode) ($($rBack.StdErr.Trim()))，尝试 monkey 唤起..." -ForegroundColor DarkGray
        $null = Invoke-Adb -AdbArgs @("shell", "monkey", "-p", $script:PackageName, "-c", "android.intent.category.LAUNCHER", "1") -TimeoutMs 8000
    }
    Start-Sleep -Seconds 2
    Write-Host "  -> 检查前台进程 PID..." -ForegroundColor DarkGray
    $pidAfter = Get-AppPid
    if ($rhBg.Status -eq 200 -and $pidAfter -and (-not $pidBeforeBg -or $pidAfter -eq $pidBeforeBg)) {
        Add-Pass "前后台切换存活" "后台健康探测=200，回前台同进程存活 PID=$pidAfter"
    } elseif ($rhBg.Status -eq 200 -and $pidAfter) {
        Add-Warn "前后台切换存活" "后台健康探测=200，但进程 PID 发生变化 ($pidBeforeBg -> $pidAfter，可能曾被系统回收重启)"
    } else {
        Add-Fail "前后台切换存活" "bgHealth=$($rhBg.Status), pidBefore=$pidBeforeBg, pidAfter=$pidAfter"
    }
    Check-LogcatHealth "前后台切换后"

    # ==================== 6. Optional Interactive VPN / No-VPN Check ====================
    if ($InteractiveVpnCheck) {
        Write-Section "6. 交互式免 VPN / TUN 实机核验 (请操作手机，勿连公网节点)"
        Write-Host "  请在手机 LanLink 中新建/使用一个【关闭公共节点、无中继地址】的离线测试房：" -ForegroundColor Yellow
        Write-Host "    步骤 A: 选「免 VPN」模式点击开启联机 -> 等待就绪 -> 点击断开" -ForegroundColor White
        Write-Host "    步骤 B: 切「TUN」模式点击开启联机 -> 允许系统 VPN 弹窗 -> 确认状态栏出现钥匙图标 -> 点击断开并确认钥匙消失" -ForegroundColor White
        $null = Read-Host "  完成上述操作后按 Enter 键抓取 LanLinkVpnService 日志"

        $rVpnLog = Invoke-Adb -AdbArgs @("logcat", "-d", "-s", "LanLinkVpnService:V", "LanLinkCoreJni:V", "AndroidRuntime:E")
        $vpnLines = $rVpnLog.StdOut -split "`r?`n"
        $timeoutWarns = @($vpnLines | Where-Object { $_ -match "timed out|vpn_failed|FATAL EXCEPTION|UnsatisfiedLinkError" })
        if ($timeoutWarns.Count -eq 0) {
            Add-Pass "LanLinkVpnService 交互日志检查" "未发现 vpn_failed / JNI 超时 / 崩溃"
        } else {
            Add-Warn "LanLinkVpnService 日志告警" ("共 $($timeoutWarns.Count) 条: " + (($timeoutWarns | Select-Object -First 3) -join " || "))
        }
    }
} finally {
    if ($forwardCreated) {
        try {
            $null = Invoke-Adb -AdbArgs @("forward", "--remove", "tcp:$LocalPort")
        } catch {}
    }
}

Write-Host ""
Write-Host "==========================================================" -ForegroundColor Cyan
Write-Host ("汇总: PASS={0}  WARN={1}  FAIL={2}" -f $script:PassCount, $script:WarnCount, $script:FailCount) -ForegroundColor $(if ($script:FailCount -eq 0) { "Green" } else { "Red" })
Write-Host "==========================================================" -ForegroundColor Cyan

if ($script:FailCount -gt 0) { exit 1 }
exit 0
