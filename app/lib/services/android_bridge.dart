import 'dart:async';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

/// Platform channel bridge to Android native JNI (`liblanlink_core.so`) and
/// `LanLinkVpnService` (Android VpnService TUN + Foreground keep-alive).
/// All methods safely no-op on non-Android platforms.
class AndroidBridge {
  AndroidBridge._();

  static final AndroidBridge instance = AndroidBridge._();

  static const MethodChannel _method = MethodChannel('com.lanlink.app/android');
  static const EventChannel _events = EventChannel('com.lanlink.app/android_events');
  static const Duration _initialResubDelay = Duration(seconds: 2);
  static const int _maxResubDelaySeconds = 30;

  StreamSubscription<dynamic>? _eventSub;
  Timer? _resubTimer;
  Duration _resubDelay = _initialResubDelay;
  final StreamController<String> _eventController = StreamController<String>.broadcast();

  bool get isAndroid => !kIsWeb && Platform.isAndroid;

  Stream<String> get events {
    _ensureEventListening();
    return _eventController.stream;
  }

  void _scheduleEventResubscribe() {
    if (!isAndroid || _resubTimer?.isActive == true) return;
    final delay = _resubDelay;
    final nextSeconds = _resubDelay.inSeconds * 2;
    _resubDelay = Duration(
      seconds: nextSeconds > _maxResubDelaySeconds ? _maxResubDelaySeconds : nextSeconds,
    );
    debugPrint('AndroidBridge: scheduling event resubscribe in ${delay.inSeconds}s');
    _resubTimer = Timer(delay, () {
      _resubTimer = null;
      _ensureEventListening();
    });
  }

  void _ensureEventListening() {
    if (!isAndroid || _eventSub != null) return;
    _resubTimer?.cancel();
    _resubTimer = null;
    _eventSub = _events.receiveBroadcastStream().listen(
      (event) {
        // Healthy data flow: reset exponential resubscribe backoff.
        _resubDelay = _initialResubDelay;
        if (event is String && event.isNotEmpty) {
          _eventController.add(event);
        }
      },
      onError: (Object error) {
        debugPrint('AndroidBridge: event channel error: $error');
        final sub = _eventSub;
        _eventSub = null;
        if (sub != null) {
          unawaited(sub.cancel().catchError((Object e) {
            debugPrint('AndroidBridge: event sub cancel error: $e');
          }));
        }
        _scheduleEventResubscribe();
      },
      onDone: () {
        _eventSub = null;
        _scheduleEventResubscribe();
      },
    );
  }

  /// Start the embedded `liblanlink_core.so` HTTP/WS server in-process on Android.
  Future<Map<String, dynamic>?> startCore({
    required String authToken,
    int port = 17890,
  }) async {
    if (!isAndroid) return null;
    try {
      final raw = await _method.invokeMethod<dynamic>('startCore', {
        'authToken': authToken,
        'port': port,
      });
      if (raw is Map) {
        return raw.map((k, v) => MapEntry(k.toString(), v));
      }
      return null;
    } catch (e) {
      debugPrint('AndroidBridge.startCore error: $e');
      return {'ok': false, 'error': e.toString()};
    }
  }

  /// Request Android `VpnService.prepare()` consent dialog. Returns true if granted.
  Future<bool> prepareVpn() async {
    if (!isAndroid) return true;
    try {
      final ok = await _method
          .invokeMethod<bool>('prepareVpn')
          .timeout(const Duration(seconds: 30), onTimeout: () {
        debugPrint('AndroidBridge.prepareVpn timed out after 30s');
        return false;
      });
      return ok ?? false;
    } catch (e) {
      debugPrint('AndroidBridge.prepareVpn error: $e');
      return false;
    }
  }

  /// Start `LanLinkVpnService` foreground service. When `isTun == true`, establishes
  /// the Android TUN interface (`virtualIp/24` + subnet route) and passes its fd to EasyTier.
  Future<bool> startVpn({
    required String virtualIp,
    required String roomName,
    String subtitle = '',
    required bool isTun,
    List<String> acceptRoutes = const [],
    int? mtu,
    int engineGeneration = 0,
  }) async {
    if (!isAndroid) return true;
    try {
      final ok = await _method.invokeMethod<bool>('startVpn', {
        'virtualIp': virtualIp,
        'roomName': roomName,
        'subtitle': subtitle,
        'isTun': isTun,
        'acceptRoutes': acceptRoutes,
        'mtu': mtu ?? 0,
        'engineGeneration': engineGeneration,
      });
      return ok ?? false;
    } catch (e) {
      debugPrint('AndroidBridge.startVpn error: $e');
      return false;
    }
  }

  /// Update the foreground notification title/subtitle without touching the active TUN fd.
  Future<void> updateVpnNotification({
    required String virtualIp,
    required String roomName,
    required String subtitle,
    required bool isTun,
  }) async {
    if (!isAndroid) return;
    try {
      await _method.invokeMethod<bool>('updateVpnNotification', {
        'virtualIp': virtualIp,
        'roomName': roomName,
        'subtitle': subtitle,
        'isTun': isTun,
      });
    } catch (e) {
      debugPrint('AndroidBridge.updateVpnNotification error: $e');
    }
  }

  /// Stop `LanLinkVpnService` foreground service and close any active TUN fd.
  Future<void> stopVpn() async {
    if (!isAndroid) return;
    try {
      await _method.invokeMethod<bool>('stopVpn');
    } catch (e) {
      debugPrint('AndroidBridge.stopVpn error: $e');
    }
  }

  /// Launch an external https URL in Android's default browser.
  Future<bool> openUrl(String url) async {
    if (!isAndroid) return false;
    try {
      final ok = await _method.invokeMethod<bool>('openUrl', {'url': url});
      return ok ?? false;
    } catch (e) {
      debugPrint('AndroidBridge.openUrl error: $e');
      return false;
    }
  }

  /// Open Android's system share sheet for exporting diagnostic reports or invites.
  Future<bool> shareText(String text, {String? subject}) async {
    if (!isAndroid) return false;
    try {
      final ok = await _method.invokeMethod<bool>('shareText', {
        'text': text,
        if (subject != null) 'subject': subject,
      });
      return ok ?? false;
    } catch (e) {
      debugPrint('AndroidBridge.shareText error: $e');
      return false;
    }
  }

  /// Fetch a clean human-readable Android device model name (e.g. `Xiaomi 14`).
  Future<String?> getDeviceModel() async {
    if (!isAndroid) return null;
    try {
      final model = await _method.invokeMethod<String>('getDeviceModel');
      if (model != null && model.trim().isNotEmpty) {
        return model.trim();
      }
      return null;
    } catch (e) {
      debugPrint('AndroidBridge.getDeviceModel error: $e');
      return null;
    }
  }

  /// Show a native high-priority Android notification (used for peer pokes).
  Future<bool> showPokeNotification({
    required String title,
    required String body,
  }) async {
    if (!isAndroid) return false;
    try {
      final ok = await _method.invokeMethod<bool>('showPokeNotification', {
        'title': title,
        'body': body,
      });
      return ok ?? false;
    } catch (e) {
      debugPrint('AndroidBridge.showPokeNotification error: $e');
      return false;
    }
  }

  /// Returns true when another third-party Android VPN (e.g. Clash/v2ray) is active.
  Future<bool> hasExternalVpn() async {
    if (!isAndroid) return false;
    try {
      final active = await _method.invokeMethod<bool>('hasExternalVpn');
      return active ?? false;
    } catch (e) {
      debugPrint('AndroidBridge.hasExternalVpn error: $e');
      return false;
    }
  }
}
