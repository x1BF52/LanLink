import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:isolate';
import 'dart:math';

import '../models/app_models.dart';
import '../utils/crypto_util.dart';
import '../utils/win_titlebar.dart';
import 'android_bridge.dart';

class CoreApiException implements Exception {
  CoreApiException(this.message, {this.statusCode});
  final String message;
  final int? statusCode;

  @override
  String toString() => message;
}

/// Thrown when a WebSocket connection attempt was superseded by a newer connection epoch.
class WebSocketSupersededException implements Exception {
  const WebSocketSupersededException();

  @override
  String toString() => 'WebSocketSupersededException';
}

class CoreHealthInfo {
  const CoreHealthInfo({
    required this.version,
    required this.isElevatedAdmin,
    this.bootNonce = '',
    this.pid,
    this.parentPid,
    this.authRequired = false,
    this.runMode = 'managed',
    this.challenge = '',
    this.authProof,
  });

  final String version;
  final bool isElevatedAdmin;
  final String bootNonce;
  final int? pid;
  final int? parentPid;
  final bool authRequired;
  final String runMode;
  final String challenge;
  final String? authProof;
}

enum _AuthProbeResult { ok, unauthorized, transientError }

/// Manages the bundled `lanlink-core` daemon process and communicates over localhost REST + WebSocket.
class CoreClient {
  CoreClient({this.host = '127.0.0.1', this.port = 17890})
      : _authToken = _generateSessionToken();

  final String host;
  final int port;
  String _authToken;
  String _attachedCoreMode = 'managed';

  final HttpClient _http = HttpClient()
    ..connectionTimeout = const Duration(seconds: 5)
    ..findProxy = (_) => 'DIRECT';

  Process? _daemonProcess;
  WebSocket? _ws;
  int _wsConnectEpoch = 0;
  bool _disposed = false;

  String get baseUrl => 'http://$host:$port';
  String get attachedCoreMode => _attachedCoreMode;
  bool get isAttachedToExternalCore =>
      _attachedCoreMode == 'service' ||
      _attachedCoreMode == 'headless' ||
      _attachedCoreMode == 'cli-daemon';
  // Auth token is sent strictly via the `X-LanLink-Token` WebSocket upgrade header
  // (never embedded in the URL query string so error logs/diagnostics can never leak it).
  String get wsUrl => 'ws://$host:$port/api/v1/ws';

  static const String expectedCoreVersion = '0.10.0';

  static final RegExp _externalTokenFormatRe =
      RegExp(r'^[0-9a-fA-F]{32,128}$');

  /// Optional client-side log hook so daemon launch failures / early exits are captured
  /// in diagnostic exports even if `lanlink-core.exe` never came online.
  void Function(String level, String message)? onClientLog;

  Future<bool>? _ensureDaemonInFlight;

  void _logClient(String level, String message) {
    onClientLog?.call(level, message);
  }

  /// Proper Windows `CommandLineToArgvW`-compliant argument quoting (handles spaces, embedded
  /// quotes, and trailing backslashes such as `C:\Users\Foo\`).
  static String quoteWindowsArg(String arg) {
    if (arg.isEmpty) return '""';
    final needsQuotes = arg.contains(' ') || arg.contains('\t') || arg.contains('"');
    if (!needsQuotes) return arg;
    final buf = StringBuffer('"');
    var backslashes = 0;
    for (var i = 0; i < arg.length; i++) {
      final ch = arg[i];
      if (ch == '\\') {
        backslashes++;
      } else if (ch == '"') {
        buf.write('\\' * (backslashes * 2 + 1));
        buf.write('"');
        backslashes = 0;
      } else {
        if (backslashes > 0) {
          buf.write('\\' * backslashes);
          backslashes = 0;
        }
        buf.write(ch);
      }
    }
    if (backslashes > 0) {
      buf.write('\\' * (backslashes * 2));
    }
    buf.write('"');
    return buf.toString();
  }

  static String _generateSessionToken() {
    final rng = Random.secure();
    final bytes = List<int>.generate(32, (_) => rng.nextInt(256));
    return bytes.map((b) => b.toRadixString(16).padLeft(2, '0')).join();
  }

  /// Check if `lanlink-core` is listening on localhost and return its version + elevation state.
  /// Sends a fresh random challenge nonce so callers can cryptographically verify the peer's
  /// possession of the local auth token BEFORE ever transmitting `X-LanLink-Token`.
  Future<CoreHealthInfo?> fetchHealthInfo({
    Duration timeout = const Duration(seconds: 2),
  }) async {
    try {
      final deadline = DateTime.now().add(timeout);
      final challenge = _generateChallengeNonce();
      final req = await _http
          .getUrl(Uri.parse('$baseUrl/api/v1/health?challenge=$challenge'))
          .timeout(_remainingTimeout(deadline));
      final resp = await req.close().timeout(_remainingTimeout(deadline));
      final raw =
          await utf8.decodeStream(resp).timeout(_remainingTimeout(deadline));
      if (resp.statusCode != 200) return null;
      final decoded = jsonDecode(raw);
      if (decoded is Map<String, dynamic>) {
        if (decoded['service'] != 'lanlink-core') {
          return null;
        }
        final ver = (decoded['version'] as String?) ?? '';
        if (ver.isEmpty) return null;
        return CoreHealthInfo(
          version: ver,
          isElevatedAdmin: (decoded['is_elevated_admin'] as bool?) ?? false,
          bootNonce: (decoded['boot_nonce'] as String?) ?? '',
          pid: (decoded['pid'] as num?)?.toInt(),
          parentPid: (decoded['parent_pid'] as num?)?.toInt(),
          authRequired: (decoded['auth_required'] as bool?) ?? false,
          runMode: (decoded['run_mode'] as String?) ?? 'managed',
          challenge: challenge,
          authProof: decoded['auth_proof'] as String?,
        );
      }
      return null;
    } catch (_) {
      return null;
    }
  }

  static String _generateChallengeNonce() {
    final rng = Random.secure();
    final bytes = List<int>.generate(16, (_) => rng.nextInt(256));
    return bytes.map((b) => b.toRadixString(16).padLeft(2, '0')).join();
  }

  static bool verifyCoreIdentityProof(
    CoreHealthInfo info,
    String candidateToken,
  ) {
    final proof = info.authProof;
    if (proof == null ||
        proof.length != 64 ||
        info.bootNonce.isEmpty ||
        info.challenge.isEmpty) {
      return false;
    }
    final expected = LanLinkCrypto.hmacSha256Hex(
      candidateToken,
      'LanLink-Core-Identity-v1\n${info.bootNonce}\n${info.challenge}',
    );
    return LanLinkCrypto.constantTimeEquals(proof.toLowerCase(), expected);
  }

  /// Verify that the running daemon accepts our per-session auth token using a lightweight
  /// authenticated endpoint (never touching heavy locks/crypto during cold startup).
  Future<_AuthProbeResult> _probeAuthenticatedAccess({
    String? tokenOverride,
    Duration timeout = const Duration(seconds: 4),
  }) async {
    try {
      final deadline = DateTime.now().add(timeout);
      final uri = Uri.parse('$baseUrl/api/v1/games/presets');
      final req = await _http
          .openUrl('GET', uri)
          .timeout(_remainingTimeout(deadline));
      req.headers.set('X-LanLink-Token', tokenOverride ?? _authToken);
      final resp = await req.close().timeout(_remainingTimeout(deadline));
      await resp.drain<void>().timeout(_remainingTimeout(deadline));
      if (resp.statusCode == 200) {
        return _AuthProbeResult.ok;
      }
      if (resp.statusCode == 401 ||
          resp.statusCode == 403 ||
          resp.statusCode == 404) {
        return _AuthProbeResult.unauthorized;
      }
      return _AuthProbeResult.transientError;
    } catch (_) {
      return _AuthProbeResult.transientError;
    }
  }

  Future<bool> _verifyAuthenticatedAccess({
    String? tokenOverride,
    Duration? timeout,
  }) async =>
      await _probeAuthenticatedAccess(
        tokenOverride: tokenOverride,
        timeout: timeout ?? const Duration(seconds: 4),
      ) ==
      _AuthProbeResult.ok;

  /// Check if `lanlink-core` is already listening on localhost.
  Future<bool> checkHealth() async => (await fetchHealthInfo()) != null;

  String? _resolveDataDir() {
    if (Platform.isWindows) {
      final localAppData = Platform.environment['LOCALAPPDATA'];
      if (localAppData != null && localAppData.isNotEmpty) {
        return '$localAppData\\LanLink';
      }
    }
    if (Platform.isLinux) {
      final sep = Platform.pathSeparator;
      final xdgData = Platform.environment['XDG_DATA_HOME'];
      if (xdgData != null && xdgData.isNotEmpty) {
        return '$xdgData${sep}lanlink';
      }
      final home = Platform.environment['HOME'];
      if (home != null && home.isNotEmpty) {
        return '$home$sep.local${sep}share${sep}lanlink';
      }
    }
    return null;
  }

  List<String> _buildCoreArgs(String coreExePath, {String? authTokenFile}) {
    final sep = Platform.pathSeparator;
    final coreDir = File(coreExePath).parent.path;
    final binDir = '$coreDir${sep}bin';
    final dataDir = _resolveDataDir();
    final launcherExe = Platform.environment['LANLINK_LAUNCHER_EXE'];
    return <String>[
      '--port',
      '$port',
      '--parent-pid',
      '$pid',
      if (authTokenFile != null && authTokenFile.isNotEmpty) ...[
        '--auth-token-file',
        authTokenFile,
      ],
      if (dataDir != null) ...['--data-dir', dataDir],
      if (Directory(binDir).existsSync()) ...['--easytier-dir', binDir],
      if (launcherExe != null && launcherExe.trim().isNotEmpty) ...[
        '--launcher-exe',
        launcherExe.trim(),
      ],
    ];
  }

  /// Last-resort cleanup on Windows when a stale/hung `lanlink-core.exe` cannot be stopped
  /// via `/api/v1/shutdown`. Targets ONLY the exact verified PID (never blanket `/IM` killing).
  Future<void> _forceStopStaleWindowsCore(
    CoreHealthInfo? staleInfo, {
    bool allowOwnChild = false,
  }) async {
    if (!Platform.isWindows || staleInfo == null) return;
    if (!allowOwnChild && staleInfo.parentPid == pid) return;
    final targetPid = staleInfo.pid ?? (allowOwnChild ? _daemonProcess?.pid : null);
    if (targetPid == null || targetPid <= 0) return;
    try {
      await Process.run(
        'taskkill',
        ['/F', '/FI', 'IMAGENAME eq lanlink-core.exe', '/PID', '$targetPid'],
        runInShell: false,
      ).timeout(const Duration(seconds: 3));
    } catch (_) {}
  }

  /// Verifies on Linux that `/proc/<pid>/cmdline` still belongs to `lanlink-core`,
  /// failing closed if unreadable or missing to prevent accidental kills after PID reuse.
  Future<bool> _linuxCoreCmdlineMatches(int targetPid) async {
    if (!Platform.isLinux) return true;
    final procFile = File('/proc/$targetPid/cmdline');
    try {
      if (!await procFile.exists()) return false;
      final raw = await procFile.readAsString();
      return raw.contains('lanlink-core');
    } catch (_) {
      return false;
    }
  }

  Future<bool> _isProcessAlive(int targetPid) async {
    if (targetPid <= 0) return false;
    if (Platform.isLinux) {
      try {
        return Directory('/proc/$targetPid').existsSync();
      } catch (_) {
        return false;
      }
    }
    if (Platform.isMacOS) {
      try {
        final res = await Process.run(
          'ps',
          ['-p', '$targetPid', '-o', 'pid='],
          runInShell: false,
        ).timeout(const Duration(seconds: 2));
        return res.exitCode == 0 &&
            (res.stdout ?? '').toString().trim().isNotEmpty;
      } catch (_) {
        return false;
      }
    }
    if (Platform.isWindows) {
      try {
        final res = await Process.run(
          'tasklist',
          ['/FI', 'PID eq $targetPid', '/NH', '/FO', 'CSV'],
          runInShell: false,
        ).timeout(const Duration(seconds: 2));
        return (res.stdout ?? '').toString().contains('"$targetPid"');
      } catch (_) {
        return false;
      }
    }
    return false;
  }

  /// Last-resort cleanup on Linux/macOS when a stale/hung `lanlink-core` cannot be stopped
  /// via `/api/v1/shutdown`. Targets ONLY the exact verified PID (never other live GUIs).
  Future<void> _forceStopStaleUnixCore(
    CoreHealthInfo? staleInfo, {
    bool allowOwnChild = false,
  }) async {
    if (!(Platform.isLinux || Platform.isMacOS) || staleInfo == null) return;
    if (!allowOwnChild && staleInfo.parentPid == pid) return;
    final targetPid = staleInfo.pid ?? (allowOwnChild ? _daemonProcess?.pid : null);
    if (targetPid == null || targetPid <= 0 || targetPid == pid) return;
    try {
      if (Platform.isLinux && !await _linuxCoreCmdlineMatches(targetPid)) {
        return;
      }
      Process.killPid(targetPid, ProcessSignal.sigterm);
      if (Platform.isLinux) {
        await Future<void>.delayed(const Duration(milliseconds: 450));
        if (!await Directory('/proc/$targetPid').exists()) return;
        if (!await _linuxCoreCmdlineMatches(targetPid)) return;
        Process.killPid(targetPid, ProcessSignal.sigkill);
      }
    } catch (_) {}
  }

  /// Auto-launch the bundled `lanlink-core` with `--parent-pid` and per-session `--auth-token`
  /// so the daemon automatically exits when the GUI closes and rejects unauthorized local/browser callers.
  /// Re-entrancy guarded so concurrent `init()` + reconnect timer never double-spawn the daemon.
  Future<bool> ensureDaemonRunning() {
    final existing = _ensureDaemonInFlight;
    if (existing != null) return existing;
    final fut = _ensureDaemonRunningInternal();
    _ensureDaemonInFlight = fut;
    unawaited(
      fut.then<void>(
        (_) {
          if (identical(_ensureDaemonInFlight, fut)) {
            _ensureDaemonInFlight = null;
          }
        },
        onError: (_) {
          if (identical(_ensureDaemonInFlight, fut)) {
            _ensureDaemonInFlight = null;
          }
        },
      ),
    );
    return fut;
  }

  bool _isRegularTokenFile(File file) {
    try {
      final rawType = FileSystemEntity.typeSync(file.path, followLinks: false);
      if (rawType != FileSystemEntityType.file) return false;
      final stat = file.statSync();
      return stat.type == FileSystemEntityType.file &&
          stat.size <= 64 * 1024;
    } catch (_) {
      return false;
    }
  }

  String? _readExternalCoreToken(String runMode) {
    try {
      if (runMode == 'cli-daemon') {
        final candidates = <String>[];
        final envDir = Platform.environment['LANLINK_DATA_DIR']?.trim();
        if (envDir != null && envDir.isNotEmpty) {
          candidates.add('$envDir${Platform.pathSeparator}daemon.json');
        }
        if (Platform.isWindows) {
          final appdata = Platform.environment['APPDATA']?.trim();
          if (appdata != null && appdata.isNotEmpty) {
            candidates.add('$appdata\\LanLink\\daemon.json');
          }
        } else {
          final xdg = Platform.environment['XDG_CONFIG_HOME']?.trim();
          if (xdg != null && xdg.isNotEmpty) {
            candidates.add('$xdg/lanlink/daemon.json');
          }
          final home = Platform.environment['HOME']?.trim();
          if (home != null && home.isNotEmpty) {
            candidates.add('$home/.config/lanlink/daemon.json');
          }
          candidates.add('/etc/lanlink/daemon.json');
        }
        for (final path in candidates) {
          final f = File(path);
          if (!_isRegularTokenFile(f)) continue;
          try {
            final decoded = jsonDecode(f.readAsStringSync());
            if (decoded is Map<String, dynamic>) {
              final tokenRaw = decoded['token'];
              final raw = tokenRaw is String ? tokenRaw.trim() : '';
              final portRaw = decoded['port'];
              final metaPort = portRaw is num ? portRaw.toInt() : null;
              if (metaPort == port && _externalTokenFormatRe.hasMatch(raw)) {
                return raw;
              }
            }
          } catch (_) {}
        }
        return null;
      }
      if (!Platform.isWindows) return null;
      final File file;
      if (runMode == 'service') {
        final pd = Platform.environment['PROGRAMDATA'] ?? r'C:\ProgramData';
        file = File('$pd\\LanLink\\service\\service_token.txt');
      } else if (runMode == 'headless') {
        final local = Platform.environment['LOCALAPPDATA'];
        if (local == null || local.isEmpty) return null;
        file = File('$local\\LanLink\\headless_token.txt');
      } else {
        return null;
      }
      if (!_isRegularTokenFile(file)) return null;
      final raw = file.readAsStringSync().trim();
      return _externalTokenFormatRe.hasMatch(raw) ? raw : null;
    } catch (_) {
      return null;
    }
  }

  Future<bool> _ensureDaemonRunningInternal() async {
    final running = await fetchHealthInfo();
    if (running != null) {
      // 1. Hot-attach to a running Windows Service, Headless background core, or CLI daemon!
      final isAttachableExternal = running.runMode == 'cli-daemon' ||
          (Platform.isWindows &&
              (running.runMode == 'service' || running.runMode == 'headless'));
      if (isAttachableExternal) {
        final extToken = _readExternalCoreToken(running.runMode);
        if (extToken != null) {
          // Security: cryptographically verify the listening process proves possession of
          // `extToken` via HMAC-SHA256(token, boot_nonce, challenge) BEFORE transmitting it.
          final proofValid = verifyCoreIdentityProof(running, extToken);
          if (!proofValid) {
            _logClient(
              'warn',
              '端口 $port 响应的服务身份校验失败（HMAC 挑战未通过），已拒绝发送本地令牌以防端口冒充',
            );
            return false;
          }
          if (await _verifyAuthenticatedAccess(tokenOverride: extToken)) {
            _authToken = extToken;
            _attachedCoreMode = running.runMode;
            _daemonProcess = null;
            _logClient(
              'info',
              running.runMode == 'service'
                  ? '已热挂载到后台 Windows 系统服务 (PID=${running.pid}, v${running.version})'
                  : running.runMode == 'cli-daemon'
                      ? '已热挂载到后台 CLI 守护进程 (PID=${running.pid}, v${running.version})'
                      : '已热挂载到后台无头引擎 (PID=${running.pid}, v${running.version})',
            );
            return true;
          }
        }
        _logClient(
          'warn',
          running.runMode == 'service'
              ? '检测到 LanLink 系统服务正在运行，但当前账号无权读取服务令牌（请以安装服务的账号或管理员运行）'
              : running.runMode == 'cli-daemon'
                  ? '检测到 LanLink CLI 守护进程正在占用端口 $port，但无法读取或校验其 daemon.json 令牌（请使用相同账号或先运行 `lanlink stop --daemon`）'
                  : '检测到后台无头引擎正在运行，但无法读取或校验其鉴权令牌，已避免强制终止后台联机',
        );
        return false;
      }

      if (running.version == expectedCoreVersion && running.authRequired) {
        final probe = await _probeAuthenticatedAccess();
        if (probe == _AuthProbeResult.ok) {
          _attachedCoreMode = running.runMode;
          return true;
        }
        // If this is already OUR own child daemon and the probe only timed out transiently
        // (e.g. heavy CPU load or software-rendered VM), wait for it instead of killing & respawning!
        if (probe == _AuthProbeResult.transientError &&
            running.parentPid == pid) {
          if (await _waitUntilHealthy(verifyAuth: true)) {
            _attachedCoreMode = running.runMode;
            return true;
          }
        }
      }
      // Never kill another live GUI instance's core (regardless of core version)!
      final parentPid = running.parentPid;
      final ownedByAnotherLiveGui = running.authRequired &&
          parentPid != null &&
          parentPid > 0 &&
          parentPid != pid &&
          (await _isProcessAlive(parentPid));
      if (ownedByAnotherLiveGui) {
        _logClient(
          'warn',
          '检测到另一个 LanLink 实例正在运行核心引擎 (PID=${running.pid}, parent=$parentPid, v${running.version})，已避免强制终止冲突进程',
        );
        return false;
      }
      if (!Platform.isAndroid) {
        await shutdownDaemonCleanly(forceStopExternal: true);
        final wentDown = await _waitUntilDown();
        if (!wentDown) {
          await _forceStopStaleWindowsCore(running, allowOwnChild: true);
          await _forceStopStaleUnixCore(running, allowOwnChild: true);
          await _waitUntilDown(maxAttempts: 10);
        }
      }
    }
    _attachedCoreMode = 'managed';
    if (Platform.isAndroid) {
      final res = await AndroidBridge.instance.startCore(
        authToken: _authToken,
        port: port,
      );
      if (res == null || res['ok'] != true) {
        final err = res?['error'] ?? 'code=${res?['code']}';
        _logClient('error', '启动 Android 内嵌引擎失败: $err');
        return false;
      }
      _logClient('info', '已启动 Android 内嵌核心引擎 (127.0.0.1:$port)');
      final healthy = await _waitUntilHealthy(verifyAuth: true);
      if (!healthy) {
        _logClient('error', 'Android 核心引擎健康检查未通过 (127.0.0.1:$port)');
      }
      return healthy;
    }
    final exePath = _findCoreExecutable();
    if (exePath == null) {
      final coreName = Platform.isWindows ? 'lanlink-core.exe' : 'lanlink-core';
      _logClient('error', '未找到本地核心程序 $coreName（请检查解压目录或杀软隔离区）');
      return await checkHealth();
    }
    try {
      final proc = await Process.start(
        exePath,
        _buildCoreArgs(exePath),
        workingDirectory: File(exePath).parent.path,
        environment: {'LANLINK_AUTH_TOKEN': _authToken},
        runInShell: false,
      );
      _daemonProcess = proc;
      _logClient('info', '已拉起核心引擎 (PID: ${proc.pid})');
      // Drain stdout so the child can never block on a full 64 KB pipe buffer.
      unawaited(proc.stdout.drain<void>().catchError((_) {}));
      proc.stderr
          .transform(utf8.decoder)
          .transform(const LineSplitter())
          .listen((line) {
        final trimmed = line.trim();
        if (trimmed.isNotEmpty) {
          _logClient('warn', 'core stderr: $trimmed');
        }
      }, onError: (_) {});
      unawaited(
        proc.exitCode.then((code) {
          if (_daemonProcess == proc) {
            _logClient(
              code == 0 ? 'info' : 'error',
              '核心引擎已退出 (exitCode=$code)',
            );
          }
        }),
      );
      final healthy = await _waitUntilHealthy(verifyAuth: true);
      if (!healthy) {
        _logClient('error', '核心引擎启动超时或健康检查未通过 (127.0.0.1:$port)');
      }
      return healthy;
    } catch (e) {
      _logClient('error', '拉起 lanlink-core 异常: $e');
      return false;
    }
  }

  /// FlClash-style in-place core elevation on Windows:
  /// Keeps the Flutter window open while restarting ONLY `lanlink-core.exe` with UAC ("runas").
  /// Strictly verifies a fresh `boot_nonce`, `is_elevated_admin == true`, and matching session auth token.
  Future<bool> elevateCoreInPlaceWindows() async {
    if (!Platform.isWindows) return false;
    final exePath = _findCoreExecutable();
    if (exePath == null) {
      throw CoreApiException('未找到核心程序 lanlink-core.exe，无法提权');
    }

    final previousInfo = await fetchHealthInfo();
    final previousNonce = previousInfo?.bootNonce ?? '';

    final coreDir = File(exePath).parent.path;
    // Pass auth token via a private one-shot file (read & unlinked by lanlink-core on startup)
    // so elevated launch never leaks the bearer token onto the Windows process command line.
    final tokenDir = Directory(_resolveDataDir() ?? Directory.systemTemp.path);
    await tokenDir.create(recursive: true);
    final tokenFile = File(
      '${tokenDir.path}${Platform.pathSeparator}.elevate-token-${DateTime.now().microsecondsSinceEpoch}-$pid',
    );
    await tokenFile.writeAsString(_authToken, flush: true);
    final args = _buildCoreArgs(exePath, authTokenFile: tokenFile.path);
    final quotedArgs = args.map(quoteWindowsArg).join(' ');

    try {
      await shutdownDaemonCleanly(forceStopExternal: true);
      final wentDown = await _waitUntilDown(maxAttempts: 20);
      if (!wentDown) {
        await _forceStopStaleWindowsCore(previousInfo, allowOwnChild: true);
        await _waitUntilDown(maxAttempts: 10);
      }

      // Run ShellExecuteW("runas") off the UI isolate so the UAC dialog never freezes Flutter frames.
      final launched = await Isolate.run(
        () => launchElevatedProcessWindows(
          executablePath: exePath,
          arguments: quotedArgs,
          workingDirectory: coreDir,
        ),
      );

      if (!launched) {
        await ensureDaemonRunning();
        return false;
      }

      final elevated = await _waitUntilHealthy(
        maxAttempts: 35,
        requireElevated: true,
        verifyAuth: true,
        requireNonEmptyBootNonce: true,
        disallowedBootNonce: previousNonce,
      );
      if (!elevated) {
        await ensureDaemonRunning();
        return false;
      }
      return true;
    } finally {
      try {
        if (await tokenFile.exists()) {
          await tokenFile.delete();
        }
      } catch (_) {}
    }
  }

  Future<bool> _waitUntilDown({int maxAttempts = 15}) async {
    for (var i = 0; i < maxAttempts; i++) {
      try {
        final req = await _http
            .getUrl(Uri.parse('$baseUrl/api/v1/health'))
            .timeout(const Duration(milliseconds: 350));
        final resp =
            await req.close().timeout(const Duration(milliseconds: 350));
        await resp.drain<void>().timeout(const Duration(milliseconds: 350));
      } on SocketException {
        // Connection refused / host unreachable => the listening port is already down.
        return true;
      } catch (_) {
        // Response timeout or HTTP-level error: core is still cleaning up, keep waiting.
      }
      await Future<void>.delayed(const Duration(milliseconds: 120));
    }
    return false;
  }

  Future<bool> _waitUntilHealthy({
    int maxAttempts = 40,
    bool requireElevated = false,
    bool verifyAuth = false,
    bool requireNonEmptyBootNonce = false,
    String disallowedBootNonce = '',
  }) async {
    final deadline = DateTime.now().add(Duration(milliseconds: maxAttempts * 500));
    while (DateTime.now().isBefore(deadline)) {
      final remaining = deadline.difference(DateTime.now());
      await Future<void>.delayed(
        remaining < const Duration(milliseconds: 200)
            ? remaining
            : const Duration(milliseconds: 200),
      );
      final probeBudget = deadline.difference(DateTime.now());
      if (probeBudget <= Duration.zero) break;
      final info = await fetchHealthInfo(
        timeout: probeBudget < const Duration(milliseconds: 1200)
            ? probeBudget
            : const Duration(milliseconds: 1200),
      );
      if (info == null) continue;
      if (requireNonEmptyBootNonce && info.bootNonce.isEmpty) {
        continue;
      }
      if (disallowedBootNonce.isNotEmpty &&
          info.bootNonce == disallowedBootNonce) {
        continue;
      }
      if (requireElevated && !info.isElevatedAdmin) {
        continue;
      }
      if (verifyAuth) {
        if (!info.authRequired) continue;
        final authBudget = deadline.difference(DateTime.now());
        if (authBudget <= Duration.zero) break;
        final authTimeout = authBudget < const Duration(seconds: 4)
            ? authBudget
            : const Duration(seconds: 4);
        if (!await _verifyAuthenticatedAccess(timeout: authTimeout)) {
          continue;
        }
      }
      return true;
    }
    return false;
  }

  String? _findCoreExecutable() {
    final name = Platform.isWindows ? 'lanlink-core.exe' : 'lanlink-core';
    final appDir = File(Platform.resolvedExecutable).parent.path;
    final sep = Platform.pathSeparator;
    final candidates = <String>[
      '$appDir$sep$name',
      '$appDir${sep}bin$sep$name',
      '${Directory.current.path}${sep}bin$sep$name',
      '${Directory.current.path}${sep}core${sep}target${sep}release$sep$name',
      '${Directory.current.path}${sep}core${sep}target${sep}debug$sep$name',
      '${Directory.current.path}$sep..${sep}core${sep}target${sep}release$sep$name',
      '${Directory.current.path}$sep..${sep}core${sep}target${sep}debug$sep$name',
      if (Platform.isLinux) ...['/usr/lib/lanlink/lanlink-core', '/usr/local/lib/lanlink/lanlink-core'],
    ];
    for (final path in candidates) {
      if (File(path).existsSync()) {
        return path;
      }
    }
    return null;
  }

  /// Locates the bundled `easytier-core` binary on Linux.
  String? findBundledEasyTierCore({String? hintPath}) {
    if (!Platform.isLinux) return null;
    final trimmedHint = hintPath?.trim() ?? '';
    if (trimmedHint.isNotEmpty && File(trimmedHint).existsSync()) {
      return trimmedHint;
    }
    final sep = Platform.pathSeparator;
    final appDir = File(Platform.resolvedExecutable).parent.path;
    final candidates = <String>[
      '$appDir${sep}bin${sep}easytier-core',
      '/usr/lib/lanlink/bin/easytier-core',
      '/usr/local/lib/lanlink/bin/easytier-core',
    ];
    for (final path in candidates) {
      if (File(path).existsSync()) return path;
    }
    return null;
  }

  /// Grants `easytier-core` the Linux capabilities needed for TUN mode via `pkexec setcap`.
  /// Returns `true` only when the user approves and `setcap` exits 0.
  Future<bool> grantLinuxTunCapability({String? easytierHintPath}) async {
    if (!Platform.isLinux) return false;
    final targetPath = findBundledEasyTierCore(hintPath: easytierHintPath);
    if (targetPath == null) {
      throw CoreApiException('未找到 easytier-core 可执行文件');
    }
    String? setcapBin;
    for (final candidate in const [
      '/usr/sbin/setcap',
      '/sbin/setcap',
      '/usr/bin/setcap',
    ]) {
      if (File(candidate).existsSync()) {
        setcapBin = candidate;
        break;
      }
    }
    if (setcapBin == null) {
      throw CoreApiException('未找到 setcap 命令，请先安装 libcap2-bin');
    }
    try {
      final res = await Process.run(
        'pkexec',
        [setcapBin, 'cap_net_admin+eip', targetPath],
        runInShell: false,
      ).timeout(const Duration(seconds: 60));
      if (res.exitCode == 0) return true;
      if (res.exitCode == 126 || res.exitCode == 127) return false;
      final stderrRaw = (res.stderr ?? '').toString().trim();
      final brief = stderrRaw.length > 300
          ? '${stderrRaw.substring(0, 300)}…'
          : stderrRaw;
      throw CoreApiException(
        brief.isEmpty
            ? '授予 TUN 权限失败 (exit ${res.exitCode})'
            : '授予 TUN 权限失败 (exit ${res.exitCode}): $brief',
      );
    } on CoreApiException {
      rethrow;
    } catch (_) {
      return false;
    }
  }

  Future<WebSocket> connectWebSocket() async {
    if (_disposed) {
      throw CoreApiException('核心客户端已关闭');
    }
    await closeWebSocket();
    if (_disposed) {
      throw CoreApiException('核心客户端已关闭');
    }
    final myEpoch = ++_wsConnectEpoch;
    var abandoned = false;
    final connectFuture = WebSocket.connect(
      wsUrl,
      headers: {'X-LanLink-Token': _authToken},
    );
    connectFuture.then((lateWs) {
      if (abandoned || _disposed || myEpoch != _wsConnectEpoch) {
        lateWs.close().catchError((_) {});
      }
    }).catchError((_) {});
    final WebSocket ws;
    try {
      ws = await connectFuture.timeout(const Duration(seconds: 5));
    } catch (_) {
      abandoned = true;
      if (!_disposed && myEpoch != _wsConnectEpoch) {
        throw const WebSocketSupersededException();
      }
      rethrow;
    }
    if (_disposed || myEpoch != _wsConnectEpoch) {
      abandoned = true;
      try {
        await ws.close();
      } catch (_) {}
      if (!_disposed) {
        throw const WebSocketSupersededException();
      }
      throw CoreApiException('核心客户端已关闭');
    }
    _ws = ws;
    return ws;
  }

  Future<void> closeWebSocket() async {
    _wsConnectEpoch++;
    final ws = _ws;
    _ws = null;
    try {
      await ws?.close();
    } catch (_) {}
  }

  /// Ask `lanlink-core` to stop EasyTier and exit cleanly before GUI closes.
  /// When attached to an external Windows Service or headless background core, detaches cleanly
  /// (leaving background rooms connected!) unless `forceStopExternal` is explicitly set.
  Future<void> shutdownDaemonCleanly({bool forceStopExternal = false}) async {
    if (isAttachedToExternalCore && !forceStopExternal) {
      await closeWebSocket();
      return;
    }
    final proc = _daemonProcess;
    try {
      final req = await _http
          .postUrl(Uri.parse('$baseUrl/api/v1/shutdown'))
          .timeout(const Duration(milliseconds: 500));
      req.headers.set('X-LanLink-Token', _authToken);
      final resp = await req.close().timeout(const Duration(milliseconds: 600));
      await resp.drain<void>();
    } catch (_) {}
    await closeWebSocket();

    bool exitedCleanly = false;
    if (proc != null) {
      try {
        // Cover Core's 15s shutdown watchdog (firewall/virtual NIC cleanup) before force-killing.
        await proc.exitCode.timeout(const Duration(seconds: 16));
        exitedCleanly = true;
      } catch (_) {
        exitedCleanly = false;
      }
    } else {
      exitedCleanly = await _waitUntilDown(maxAttempts: 36);
    }

    if (!exitedCleanly && proc != null) {
      try {
        proc.kill();
        await proc.exitCode.timeout(const Duration(milliseconds: 800));
        exitedCleanly = true;
      } catch (_) {}
    }
    if (exitedCleanly || proc == null) {
      _daemonProcess = null;
    }
  }

  void dispose() {
    _disposed = true;
    _wsConnectEpoch++;
    unawaited(closeWebSocket());
    _daemonProcess = null;
    _http.close(force: true);
  }

  Duration _remainingTimeout(DateTime deadline) {
    final left = deadline.difference(DateTime.now());
    return left < const Duration(milliseconds: 200)
        ? const Duration(milliseconds: 200)
        : left;
  }

  Future<dynamic> _request(
    String method,
    String path, {
    Object? body,
    Duration timeout = const Duration(seconds: 15),
  }) async {
    final deadline = DateTime.now().add(timeout);
    final uri = Uri.parse('$baseUrl$path');
    final req = await _http
        .openUrl(method, uri)
        .timeout(_remainingTimeout(deadline));
    req.headers.set('X-LanLink-Token', _authToken);
    if (body != null) {
      req.headers.contentType = ContentType.json;
      req.write(jsonEncode(body));
    }
    final resp = await req.close().timeout(_remainingTimeout(deadline));
    final raw =
        await utf8.decodeStream(resp).timeout(_remainingTimeout(deadline));
    dynamic decoded;
    if (raw.isNotEmpty) {
      try {
        decoded = jsonDecode(raw);
      } catch (_) {
        decoded = raw;
      }
    }
    if (resp.statusCode >= 400) {
      final msg = (decoded is Map && decoded['error'] != null)
          ? decoded['error'].toString()
          : '请求失败 (HTTP ${resp.statusCode})';
      throw CoreApiException(msg, statusCode: resp.statusCode);
    }
    return decoded;
  }

  Map<String, dynamic> _expectMap(dynamic data, String label) {
    if (data is Map<String, dynamic>) return data;
    throw CoreApiException('核心引擎返回异常数据（$label）');
  }

  Future<AppSnapshot> fetchSnapshot() async {
    final data = await _request('GET', '/api/v1/snapshot');
    return AppSnapshot.fromJson(_expectMap(data, 'snapshot'));
  }

  Future<void> clearLogs() async {
    await _request('POST', '/api/v1/logs/clear');
  }

  Future<List<GamePreset>> fetchGamePresets() async {
    final data = await _request('GET', '/api/v1/games/presets');
    if (data is! List) {
      throw CoreApiException('核心引擎返回异常数据（game_presets）');
    }
    return data
        .whereType<Map<String, dynamic>>()
        .map(GamePreset.fromJson)
        .toList();
  }

  // ==================== Rooms ====================

  Future<RoomProfile> createQuickRoom({String? label, String? mode}) async {
    final data = await _request('POST', '/api/v1/rooms/quick', body: {
      if (label != null && label.isNotEmpty) 'label': label,
      if (mode != null && mode.isNotEmpty) 'mode': mode,
    });
    return RoomProfile.fromJson(_expectMap(data, 'createQuickRoom'));
  }

  Future<RoomProfile> createRoom({
    required String label,
    required String role,
    required String mode,
    required String roomName,
    required String roomSecret,
    required List<String> peerUris,
    required bool usePublicRelays,
    required bool civ6Addon,
    bool broadcastRelay = false,
    List<int> broadcastPorts = const [],
    List<String> gamePresets = const [],
    String? hostVirtualIp,
    String? localVirtualIp,
    List<ProxyNetworkRule> proxyNetworks = const [],
    List<String> acceptRoutes = const [],
    bool allowWolRelay = false,
    bool wolWhitelistOnly = false,
    List<WolDevice> wolDevices = const [],
  }) async {
    final data = await _request('POST', '/api/v1/rooms', body: {
      'label': label,
      'role': role,
      'mode': mode,
      'room_name': roomName,
      'room_secret': roomSecret,
      'peer_uris': peerUris,
      'use_public_relays': usePublicRelays,
      'civ6_addon': civ6Addon,
      'broadcast_relay': broadcastRelay,
      'broadcast_ports': broadcastPorts,
      'game_presets': gamePresets,
      if (hostVirtualIp != null && hostVirtualIp.isNotEmpty)
        'host_virtual_ip': hostVirtualIp,
      if (localVirtualIp != null && localVirtualIp.isNotEmpty)
        'local_virtual_ip': localVirtualIp,
      'proxy_networks': proxyNetworks.map((e) => e.toJson()).toList(),
      'accept_routes': acceptRoutes,
      'allow_wol_relay': allowWolRelay,
      'wol_whitelist_only': wolWhitelistOnly,
      'wol_devices': wolDevices.map((e) => e.toJson()).toList(),
    });
    return RoomProfile.fromJson(_expectMap(data, 'createRoom'));
  }

  Future<RoomProfile> updateRoom({
    required String id,
    required String label,
    required String role,
    required String mode,
    required String roomName,
    required String roomSecret,
    required List<String> peerUris,
    required bool usePublicRelays,
    required bool civ6Addon,
    bool broadcastRelay = false,
    List<int> broadcastPorts = const [],
    List<String> gamePresets = const [],
    String? hostVirtualIp,
    String? localVirtualIp,
    List<ProxyNetworkRule> proxyNetworks = const [],
    List<String> acceptRoutes = const [],
    bool allowWolRelay = false,
    bool wolWhitelistOnly = false,
    List<WolDevice> wolDevices = const [],
  }) async {
    final data = await _request('PUT', '/api/v1/rooms/${Uri.encodeComponent(id)}', body: {
      'label': label,
      'role': role,
      'mode': mode,
      'room_name': roomName,
      'room_secret': roomSecret,
      'peer_uris': peerUris,
      'use_public_relays': usePublicRelays,
      'civ6_addon': civ6Addon,
      'broadcast_relay': broadcastRelay,
      'broadcast_ports': broadcastPorts,
      'game_presets': gamePresets,
      if (hostVirtualIp != null && hostVirtualIp.isNotEmpty)
        'host_virtual_ip': hostVirtualIp,
      if (localVirtualIp != null && localVirtualIp.isNotEmpty)
        'local_virtual_ip': localVirtualIp,
      'proxy_networks': proxyNetworks.map((e) => e.toJson()).toList(),
      'accept_routes': acceptRoutes,
      'allow_wol_relay': allowWolRelay,
      'wol_whitelist_only': wolWhitelistOnly,
      'wol_devices': wolDevices.map((e) => e.toJson()).toList(),
    });
    return RoomProfile.fromJson(_expectMap(data, 'updateRoom'));
  }

  Future<RoomProfile> updateRoomWolDevices({
    required String id,
    required List<WolDevice> wolDevices,
  }) async {
    final data = await _request(
      'PUT',
      '/api/v1/rooms/${Uri.encodeComponent(id)}/wol-devices',
      body: {
        'wol_devices': wolDevices.map((e) => e.toJson()).toList(),
      },
    );
    return RoomProfile.fromJson(_expectMap(data, 'updateRoomWolDevices'));
  }

  Future<void> selectRoom(String id) async {
    await _request('POST', '/api/v1/rooms/${Uri.encodeComponent(id)}/select');
  }

  Future<void> deleteRoom(String id) async {
    await _request('DELETE', '/api/v1/rooms/${Uri.encodeComponent(id)}');
  }

  Future<RotateRoomSecretResult> rotateRoomSecret(String id) async {
    final data = _expectMap(
      await _request('POST', '/api/v1/rooms/${Uri.encodeComponent(id)}/rotate-secret'),
      'rotateRoomSecret',
    );
    return RotateRoomSecretResult.fromJson(data);
  }

  Future<void> startActiveRoom({String? roomId, bool concurrent = false}) async {
    await _request(
      'POST',
      '/api/v1/rooms/start-active',
      body: {
        if (roomId != null) 'room_id': roomId,
        if (concurrent) 'concurrent': true,
      },
      timeout: const Duration(seconds: 25),
    );
  }

  // ==================== Session ====================

  Future<void> startSession({
    required String role,
    required String nickname,
    required String roomName,
    required String roomSecret,
    required String mode,
    List<String> peerUris = const [],
    bool enableKcp = true,
    String? hostVirtualIpOverride,
    bool broadcastRelay = false,
    List<int> broadcastPorts = const [],
    bool civ6Addon = false,
    bool concurrent = false,
    String? roomId,
    String? label,
    List<String> gamePresets = const [],
    bool? usePublicRelays,
    List<InvitePortForward> customPortForwards = const [],
  }) async {
    await _request(
      'POST',
      '/api/v1/session/start',
      body: {
        'role': role,
        'nickname': nickname,
        'room_name': roomName,
        'room_secret': roomSecret,
        'mode': mode,
        'peer_uris': peerUris,
        'enable_kcp': enableKcp,
        'broadcast_relay': broadcastRelay,
        if (broadcastPorts.isNotEmpty) 'broadcast_ports': broadcastPorts,
        if (civ6Addon) 'civ6_addon': true,
        if (concurrent) 'concurrent': true,
        if (roomId != null && roomId.isNotEmpty) 'room_id': roomId,
        if (label != null && label.isNotEmpty) 'label': label,
        if (gamePresets.isNotEmpty) 'game_presets': gamePresets,
        if (usePublicRelays != null) 'use_public_relays': usePublicRelays,
        if (customPortForwards.isNotEmpty)
          'custom_port_forwards':
              customPortForwards.map((e) => e.toJson()).toList(),
        if (hostVirtualIpOverride != null && hostVirtualIpOverride.isNotEmpty)
          'host_virtual_ip_override': hostVirtualIpOverride,
      },
      timeout: const Duration(seconds: 25),
    );
  }

  Future<void> startQuickTemporaryHost({
    String? mode,
    bool concurrent = false,
  }) async {
    await _request(
      'POST',
      '/api/v1/session/quick-host',
      body: {
        if (mode != null && mode.isNotEmpty) 'mode': mode,
        if (concurrent) 'concurrent': true,
      },
      timeout: const Duration(seconds: 25),
    );
  }

  Future<RoomProfile> saveCurrentSessionAsRoom({
    String? label,
    String? sessionId,
  }) async {
    final data = await _request('POST', '/api/v1/session/save-current', body: {
      if (label != null && label.trim().isNotEmpty) 'label': label.trim(),
      if (sessionId != null && sessionId.isNotEmpty) 'session_id': sessionId,
    });
    return RoomProfile.fromJson(_expectMap(data, 'saveCurrentSessionAsRoom'));
  }

  Future<void> stopSession({
    String? sessionId,
    bool stopAll = false,
    int? expectedGeneration,
  }) async {
    await _request('POST', '/api/v1/session/stop', body: {
      if (sessionId != null && sessionId.isNotEmpty) 'session_id': sessionId,
      if (stopAll) 'all': true,
      if (expectedGeneration != null && expectedGeneration > 0)
        'expected_generation': expectedGeneration,
    });
  }

  Future<void> focusSession(String sessionId) async {
    await _request('POST', '/api/v1/session/focus', body: {
      'session_id': sessionId,
    });
  }

  Future<String> pokePeer({
    required String targetIp,
    String? sessionId,
  }) async {
    final data = await _request('POST', '/api/v1/session/poke', body: {
      'target_ip': targetIp,
      if (sessionId != null && sessionId.isNotEmpty) 'session_id': sessionId,
    });
    final map = _expectMap(data, 'pokePeer');
    return (map['target'] as String?) ?? targetIp;
  }

  Future<String> wakeWolDevice({
    required String mac,
    String? relayIp,
    String? sessionId,
  }) async {
    final data = await _request('POST', '/api/v1/wol/wake', body: {
      'mac': mac,
      if (relayIp != null && relayIp.trim().isNotEmpty)
        'relay_ip': relayIp.trim(),
      if (sessionId != null && sessionId.isNotEmpty) 'session_id': sessionId,
    });
    final map = _expectMap(data, 'wakeWolDevice');
    return (map['message'] as String?) ?? '已发送远程唤醒指令';
  }

  Future<List<String>> fetchLocalSubnets() async {
    try {
      final data = await _request('GET', '/api/v1/network/local-subnets');
      if (data is Map<String, dynamic> && data['subnets'] is List) {
        return (data['subnets'] as List)
            .map((e) => e.toString())
            .where((s) => s.isNotEmpty)
            .toList();
      }
    } catch (_) {}
    return const [];
  }

  Future<List<ArpNeighbor>> fetchArpNeighbors() async {
    try {
      final data = await _request('GET', '/api/v1/network/arp-neighbors');
      if (data is Map<String, dynamic> && data['neighbors'] is List) {
        return (data['neighbors'] as List)
            .whereType<Map<String, dynamic>>()
            .map(ArpNeighbor.fromJson)
            .where((n) => n.ip.isNotEmpty && n.mac.isNotEmpty)
            .toList();
      }
    } catch (_) {}
    return const [];
  }

  Future<void> toggleAcceptRoute({
    required String cidr,
    required bool accept,
    String? sessionId,
  }) async {
    await _request('POST', '/api/v1/session/accept-route', body: {
      'cidr': cidr,
      'accept': accept,
      if (sessionId != null && sessionId.isNotEmpty) 'session_id': sessionId,
    });
  }

  Future<ContinuousPingReport> runContinuousPing({
    required String targetIp,
    int? port,
    int count = 5,
    String? sessionId,
  }) async {
    final data = await _request(
      'POST',
      '/api/v1/diagnostics/ping',
      body: {
        'target_ip': targetIp,
        if (port != null && port > 0) 'port': port,
        'count': count,
        if (sessionId != null && sessionId.isNotEmpty) 'session_id': sessionId,
      },
      timeout: const Duration(seconds: 20),
    );
    return ContinuousPingReport.fromJson(
      _expectMap(data, 'runContinuousPing'),
    );
  }

  /// Switch active room mode (`tun` / `no_tun`), auto-restarting EasyTier if currently connected.
  Future<bool> switchNetworkMode(String mode, {String? sessionId}) async {
    final data = _expectMap(
      await _request('POST', '/api/v1/session/mode', body: {
        'mode': mode,
        if (sessionId != null && sessionId.isNotEmpty) 'session_id': sessionId,
      }),
      'switchNetworkMode',
    );
    return (data['restarted'] as bool?) ?? false;
  }

  /// Hot-reload one specific live session without disturbing other concurrent rooms.
  Future<void> restartSession(
    String sessionId, {
    int? expectedGeneration,
  }) async {
    await _request(
      'POST',
      '/api/v1/session/restart',
      body: {
        'session_id': sessionId,
        if (expectedGeneration != null)
          'expected_generation': expectedGeneration,
      },
      timeout: const Duration(seconds: 25),
    );
  }

  Future<void> switchActiveRoleToClient({String? sessionId}) async {
    await _request(
      'POST',
      '/api/v1/session/switch-to-client',
      body: sessionId != null && sessionId.isNotEmpty
          ? {'session_id': sessionId}
          : null,
    );
  }

  Future<void> setSessionForceRelay(
    bool forceRelay, {
    String? sessionId,
  }) async {
    await _request(
      'POST',
      '/api/v1/session/force-relay',
      body: {
        'force_relay': forceRelay,
        if (sessionId != null && sessionId.isNotEmpty) 'session_id': sessionId,
      },
      timeout: const Duration(seconds: 20),
    );
  }

  Future<String> fetchPluginsDir() async {
    final data = _expectMap(
      await _request('GET', '/api/v1/games/plugins-dir'),
      'fetchPluginsDir',
    );
    return (data['path'] as String?) ?? '';
  }

  Future<void> toggleAdapter({
    required String adapterId,
    required bool enable,
    String? targetHostIp,
    String? sessionId,
  }) async {
    await _request('POST', '/api/v1/adapters/${Uri.encodeComponent(adapterId)}/toggle', body: {
      'enable': enable,
      if (targetHostIp != null && targetHostIp.isNotEmpty)
        'target_host_ip': targetHostIp,
      if (sessionId != null && sessionId.isNotEmpty) 'session_id': sessionId,
    });
  }

  Future<String> runAdapterAction({
    required String adapterId,
    required String action,
    String? targetHostIp,
    String? sessionId,
  }) async {
    final data = _expectMap(
      await _request(
        'POST',
        '/api/v1/adapters/${Uri.encodeComponent(adapterId)}/action',
        body: {
          'action': action,
          if (targetHostIp != null && targetHostIp.isNotEmpty)
            'target_host_ip': targetHostIp,
          if (sessionId != null && sessionId.isNotEmpty)
            'session_id': sessionId,
        },
      ),
      'runAdapterAction',
    );
    return (data['message'] as String?) ?? 'OK';
  }

  Future<String> generateInvite({
    required bool includeSecret,
    required bool includeRelays,
    String? roomId,
  }) async {
    final data = _expectMap(
      await _request('POST', '/api/v1/invite/generate', body: {
        'include_secret': includeSecret,
        'include_relays': includeRelays,
        if (roomId != null && roomId.isNotEmpty) 'room_id': roomId,
      }),
      'generateInvite',
    );
    return (data['invite_code'] as String?) ?? '';
  }

  Future<InvitePayload> parseInvite(String code) async {
    final data = _expectMap(
      await _request('POST', '/api/v1/invite/parse', body: {
        'invite_code': code,
      }),
      'parseInvite',
    );
    return InvitePayload.fromJson(data);
  }

  // ==================== Relays ====================

  Future<void> addRelay({
    required String name,
    required String uri,
    String notes = '',
  }) async {
    await _request('POST', '/api/v1/relays', body: {
      'name': name,
      'uri': uri,
      'notes': notes,
    });
  }

  Future<RelayNode> updateRelay({
    required String id,
    required String name,
    required String uri,
    String notes = '',
  }) async {
    final data = _expectMap(
      await _request('PUT', '/api/v1/relays/${Uri.encodeComponent(id)}', body: {
        'name': name,
        'uri': uri,
        'notes': notes,
      }),
      'updateRelay',
    );
    return RelayNode.fromJson(data);
  }

  Future<void> removeRelay(String id) async {
    await _request('DELETE', '/api/v1/relays/${Uri.encodeComponent(id)}');
  }

  Future<RelayNode> toggleRelay(String id, bool enabled) async {
    final data = _expectMap(
      await _request('POST', '/api/v1/relays/${Uri.encodeComponent(id)}/toggle', body: {
        'enabled': enabled,
      }),
      'toggleRelay',
    );
    return RelayNode.fromJson(data);
  }

  Future<RelayNode> pingRelay(String id) async {
    final data = _expectMap(
      await _request('POST', '/api/v1/relays/${Uri.encodeComponent(id)}/ping'),
      'pingRelay',
    );
    return RelayNode.fromJson(data);
  }

  Future<void> pingAllRelays() async {
    await _request(
      'POST',
      '/api/v1/relays/ping-all',
      timeout: const Duration(seconds: 45),
    );
  }

  Future<void> syncPublicRelays() async {
    await _request(
      'POST',
      '/api/v1/relays/sync-public',
      timeout: const Duration(seconds: 45),
    );
  }

  // ==================== Games & Add-ons ====================

  Future<void> toggleGamePreset({
    required String presetId,
    required bool enable,
    String? roomId,
    String? sessionId,
  }) async {
    await _request('POST', '/api/v1/games/presets/toggle', body: {
      'preset_id': presetId,
      'enable': enable,
      if (roomId != null && roomId.isNotEmpty) 'room_id': roomId,
      if (sessionId != null && sessionId.isNotEmpty) 'session_id': sessionId,
    });
  }

  Future<void> addPortForward({
    required String name,
    required String protocol,
    required int localPort,
    required int remotePort,
    String? presetId,
    String? roomId,
    String? remoteIp,
  }) async {
    await _request('POST', '/api/v1/games/forwards', body: {
      'name': name,
      'protocol': protocol,
      'local_port': localPort,
      'remote_port': remotePort,
      'preset_id': presetId,
      if (roomId != null && roomId.isNotEmpty) 'room_id': roomId,
      if (remoteIp != null && remoteIp.trim().isNotEmpty)
        'remote_ip': remoteIp.trim(),
    });
  }

  Future<void> removePortForward(String id) async {
    await _request('DELETE', '/api/v1/games/forwards/${Uri.encodeComponent(id)}');
  }

  Future<void> toggleBroadcastRelay({
    required bool enable,
    List<int>? ports,
    String? sessionId,
  }) async {
    await _request('POST', '/api/v1/games/broadcast/toggle', body: {
      'enable': enable,
      if (ports != null) 'ports': ports,
      if (sessionId != null && sessionId.isNotEmpty) 'session_id': sessionId,
    });
  }

  Future<void> toggleCiv6Addon({
    required bool enable,
    String? targetHostIp,
    String? sessionId,
  }) async {
    await _request('POST', '/api/v1/adapters/civ6/toggle', body: {
      'enable': enable,
      if (targetHostIp != null && targetHostIp.isNotEmpty)
        'target_host_ip': targetHostIp,
      if (sessionId != null && sessionId.isNotEmpty) 'session_id': sessionId,
    });
  }

  Future<String> probeCiv6({String? targetHostIp, String? sessionId}) async {
    final data = _expectMap(
      await _request('POST', '/api/v1/adapters/civ6/probe', body: {
        if (targetHostIp != null && targetHostIp.isNotEmpty)
          'target_host_ip': targetHostIp,
        if (sessionId != null && sessionId.isNotEmpty) 'session_id': sessionId,
      }),
      'probeCiv6',
    );
    return (data['message'] as String?) ?? 'OK';
  }

  Future<void> runDiagnostics() async {
    await _request('POST', '/api/v1/diagnostics/run');
  }

  Future<String> fixWindowsFirewall() async {
    final data = _expectMap(
      await _request('POST', '/api/v1/diagnostics/fix-firewall'),
      'fixWindowsFirewall',
    );
    return (data['message'] as String?) ?? 'OK';
  }

  Future<PortTestResult> testRemotePort({
    required String targetIp,
    required int port,
    String protocol = 'tcp',
  }) async {
    final data = _expectMap(
      await _request('POST', '/api/v1/diagnostics/test-port', body: {
        'target_ip': targetIp,
        'port': port,
        'protocol': protocol,
      }),
      'testRemotePort',
    );
    return PortTestResult.fromJson(data);
  }

  Future<UpdateInfo> checkUpdate() async {
    final data = _expectMap(
      await _request(
        'GET',
        '/api/v1/update/check',
        timeout: const Duration(seconds: 25),
      ),
      'checkUpdate',
    );
    return UpdateInfo.fromJson(data);
  }

  Future<ApplyUpdateResponse> applyUpdate() async {
    final data = _expectMap(
      await _request(
        'POST',
        '/api/v1/update/apply',
        timeout: const Duration(seconds: 180),
      ),
      'applyUpdate',
    );
    return ApplyUpdateResponse.fromJson(data);
  }

  Future<AutoStartStatus> configureAutoStart({
    required bool enabled,
    required bool silent,
    bool headless = false,
    required List<String> roomIds,
    bool preferElevated = false,
  }) async {
    final data = _expectMap(
      await _request('POST', '/api/v1/autostart', body: {
        'enabled': enabled,
        'silent': silent,
        'headless': headless,
        'room_ids': roomIds,
        'prefer_elevated': preferElevated,
      }),
      'configureAutoStart',
    );
    return AutoStartStatus.fromJson(data);
  }

  /// Inspects `C:\ProgramData\LanLink\service\` directly from the GUI side so even an
  /// older running `LanLinkService` (pre-rc12) missing `Packet.dll` or running a different
  /// `lanlink-core.exe` build is immediately detected as needing upgrade/repair.
  ({List<String> missingFiles, bool binaryOutdated})
      inspectLocalWindowsServiceFiles() {
    if (!Platform.isWindows) {
      return (missingFiles: const <String>[], binaryOutdated: false);
    }
    try {
      final pd = Platform.environment['PROGRAMDATA'] ?? r'C:\ProgramData';
      final svcDir = Directory('$pd\\LanLink\\service');
      if (!svcDir.existsSync()) {
        return (missingFiles: const <String>[], binaryOutdated: false);
      }
      final missing = <String>[];
      for (final req in const ['easytier-core.exe', 'Packet.dll', 'wintun.dll']) {
        final f = File('$pd\\LanLink\\service\\bin\\$req');
        if (!f.existsSync() || f.lengthSync() == 0) {
          missing.add(req);
        }
      }
      var binaryOutdated = false;
      final bundledCore = _findCoreExecutable();
      if (bundledCore != null) {
        final bundledFile = File(bundledCore);
        final svcCore = File('$pd\\LanLink\\service\\lanlink-core.exe');
        if (bundledFile.existsSync() && svcCore.existsSync()) {
          if (bundledFile.lengthSync() != svcCore.lengthSync()) {
            binaryOutdated = true;
          } else {
            final bundledHash =
                LanLinkCrypto.sha256Bytes(bundledFile.readAsBytesSync());
            final svcHash =
                LanLinkCrypto.sha256Bytes(svcCore.readAsBytesSync());
            var identical = bundledHash.length == svcHash.length;
            if (identical) {
              for (var i = 0; i < bundledHash.length; i++) {
                if (bundledHash[i] != svcHash[i]) {
                  identical = false;
                  break;
                }
              }
            }
            if (!identical) binaryOutdated = true;
          }
        }
      }
      return (missingFiles: missing, binaryOutdated: binaryOutdated);
    } catch (_) {
      return (missingFiles: const <String>[], binaryOutdated: false);
    }
  }

  /// Launches THIS newly bundled `lanlink-core.exe --upgrade-service` elevated via UAC to stop
  /// an older/broken `LanLinkService`, deploy fresh binaries + DLLs (including `Packet.dll`),
  /// and restart `LanLinkService` cleanly without losing saved rooms or service token.
  Future<bool> upgradeWindowsServiceInPlaceWindows() async {
    if (!Platform.isWindows) return false;
    final exePath = _findCoreExecutable();
    if (exePath == null) {
      throw CoreApiException('未找到新版核心程序 lanlink-core.exe，无法升级服务');
    }
    final coreDir = File(exePath).parent.path;
    final binDir = Directory('$coreDir${Platform.pathSeparator}bin');
    final args = <String>[
      '--upgrade-service',
      if (binDir.existsSync()) ...['--easytier-dir', binDir.path],
    ];
    final quotedArgs = args.map(quoteWindowsArg).join(' ');
    return Isolate.run(
      () => launchElevatedProcessWindows(
        executablePath: exePath,
        arguments: quotedArgs,
        workingDirectory: coreDir,
      ),
    );
  }

  Future<Map<String, dynamic>> installWindowsService({
    List<String>? autoStartRoomIds,
  }) async {
    final data = _expectMap(
      await _request(
        'POST',
        '/api/v1/service/install',
        body: {
          if (autoStartRoomIds != null) 'auto_start_room_ids': autoStartRoomIds,
        },
        timeout: const Duration(seconds: 30),
      ),
      'installWindowsService',
    );
    return data;
  }

  Future<Map<String, dynamic>> uninstallWindowsService() async {
    final data = _expectMap(
      await _request(
        'POST',
        '/api/v1/service/uninstall',
        timeout: const Duration(seconds: 30),
      ),
      'uninstallWindowsService',
    );
    return data;
  }

  Future<void> resetManagedSessionToken() async {
    _attachedCoreMode = 'managed';
    _authToken = _generateSessionToken();
  }

  Future<int> runAutoStartRooms() async {
    final data = _expectMap(
      await _request('POST', '/api/v1/autostart/run'),
      'runAutoStartRooms',
    );
    return (data['scheduled_rooms'] as num?)?.toInt() ?? 0;
  }

  Future<void> updateSettings(UserSettings settings) async {
    await _request('PUT', '/api/v1/settings', body: settings.toJson());
  }

  Future<BackupExportResult> exportEncryptedBackup({
    required String passphrase,
  }) async {
    final data = _expectMap(
      await _request(
        'POST',
        '/api/v1/backup/export',
        body: {'passphrase': passphrase},
        timeout: const Duration(seconds: 45),
      ),
      'exportEncryptedBackup',
    );
    return BackupExportResult.fromJson(data);
  }

  Future<BackupImportResult> importEncryptedBackup({
    required String passphrase,
    required String blob,
    String mode = 'merge',
    bool applySettings = false,
  }) async {
    final data = _expectMap(
      await _request(
        'POST',
        '/api/v1/backup/import',
        body: {
          'passphrase': passphrase,
          'blob': blob,
          'mode': mode,
          'apply_settings': applySettings,
        },
        timeout: const Duration(seconds: 45),
      ),
      'importEncryptedBackup',
    );
    return BackupImportResult.fromJson(data);
  }
}
