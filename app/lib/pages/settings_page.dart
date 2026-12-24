import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../models/app_models.dart';
import '../services/desktop_window_service.dart';
import '../state/app_controller.dart';
import '../theme/breakpoints.dart';
import '../theme/md3_theme.dart';
import '../utils/ui_helpers.dart';
import '../widgets/backup_dialog.dart';
import '../widgets/brand_logo.dart';
import '../widgets/common_card.dart';
import '../widgets/md3_motion.dart';
import '../widgets/room_dialogs.dart';
import '../widgets/update_dialog.dart';

part 'settings/appearance_section.dart';
part 'settings/network_section.dart';
part 'settings/service_autostart_section.dart';
part 'settings/logs_backup_about_section.dart';

class SettingsPage extends StatefulWidget {
  const SettingsPage({
    super.key,
    required this.controller,
    this.onExitForUpdate,
  });

  final AppController controller;
  final Future<void> Function()? onExitForUpdate;

  @override
  State<SettingsPage> createState() => _SettingsPageState();
}

enum _LogFilterMode { all, errors, coreOnly }

class _SettingsPageState extends State<SettingsPage> {
  late final TextEditingController _nicknameCtrl;
  late final FocusNode _nickFocus;
  late final TextEditingController _listenPortCtrl;
  late final FocusNode _listenPortFocus;
  String _syncedNickname = '';
  int? _syncedListenPort;
  bool _fixingFirewall = false;
  bool _exportingLog = false;
  bool _authorizingTun = false;
  bool _updatingAutoStart = false;
  String? _serviceActionStep;
  String? _serviceActionKind; // 'install' | 'uninstall'
  ({List<String> missingFiles, bool binaryOutdated}) _localSvcCheck = (
    missingFiles: const <String>[],
    binaryOutdated: false,
  );
  bool _lastSvcInstalledFlag = false;
  bool _svcCheckScheduled = false;
  bool _settingsSyncScheduled = false;
  _LogFilterMode _logFilter = _LogFilterMode.all;

  void _refreshLocalSvcCheck() {
    _localSvcCheck = widget.controller.inspectLocalWindowsServiceFiles();
  }

  void _updateState(VoidCallback fn) => setState(fn);

  void _scheduleLocalSvcRefresh() {
    if (_svcCheckScheduled) return;
    _svcCheckScheduled = true;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      _svcCheckScheduled = false;
      if (!mounted) return;
      final next = widget.controller.inspectLocalWindowsServiceFiles();
      if (next.binaryOutdated != _localSvcCheck.binaryOutdated ||
          next.missingFiles.join(',') != _localSvcCheck.missingFiles.join(',')) {
        setState(() => _localSvcCheck = next);
      }
    });
  }

  void _onInputFocusChanged() {
    if (mounted && (!_nickFocus.hasFocus || !_listenPortFocus.hasFocus)) {
      setState(() {});
    }
  }

  @override
  void initState() {
    super.initState();
    _syncedNickname = widget.controller.settings.nickname;
    _syncedListenPort = widget.controller.settings.listenPort;
    _nicknameCtrl = TextEditingController(text: _syncedNickname);
    _nickFocus = FocusNode()..addListener(_onInputFocusChanged);
    _listenPortCtrl = TextEditingController(
      text: _syncedListenPort?.toString() ?? '',
    );
    _listenPortFocus = FocusNode()..addListener(_onInputFocusChanged);
    _refreshLocalSvcCheck();
    _lastSvcInstalledFlag = widget.controller.snapshot.serviceStatus.installed;
  }

  Future<bool> _applySettings(UserSettings next) async {
    try {
      await widget.controller.updateSettings(next);
      return true;
    } catch (e) {
      if (mounted) context.showToast(e.toString());
      return false;
    }
  }

  Future<void> _applyAutoStart({
    required bool enabled,
    required bool silent,
    bool headless = false,
    required List<String> roomIds,
    bool preferElevated = false,
  }) async {
    if (_updatingAutoStart) return;
    final controller = widget.controller;
    final s = controller.strings;
    void showResultToast(AutoStartStatus status) {
      if (controller.snapshot.serviceStatus.activeInThisCore) {
        context.showToast(
          s.t('系统服务自连房间已更新', 'Service auto-connect rooms updated'),
        );
      } else if (!status.enabled) {
        context.showToast(s.t('已关闭开机自启', 'Auto-start disabled'));
      } else if (preferElevated && status.isTaskScheduler) {
        context.showToast(
          s.t('已配置管理员计划任务自启', 'Scheduled Task auto-start ready'),
        );
      } else {
        context.showToast(s.t('开机自启配置已更新', 'Auto-start updated'));
      }
    }

    setState(() => _updatingAutoStart = true);
    try {
      if (preferElevated && !controller.snapshot.diagnostics.isElevatedAdmin) {
        final ok = await controller.elevateCoreInPlaceWindows();
        if (!ok) {
          if (mounted) {
            context.showToast(
              s.t('未获取到管理员权限', 'Elevation cancelled or denied'),
            );
          }
          return;
        }
      }
      final status = await controller.configureAutoStart(
        enabled: enabled,
        silent: silent,
        headless: headless,
        roomIds: roomIds,
        preferElevated: preferElevated,
      );
      if (mounted) showResultToast(status);
    } catch (e) {
      final err = e.toString();
      if (err.contains('NEEDS_ELEVATION:') && Platform.isWindows && mounted) {
        final ok = await controller.elevateCoreInPlaceWindows();
        if (ok) {
          try {
            final retryStatus = await controller.configureAutoStart(
              enabled: enabled,
              silent: silent,
              headless: headless,
              roomIds: roomIds,
              preferElevated: preferElevated,
            );
            if (mounted) showResultToast(retryStatus);
            return;
          } catch (retryErr) {
            if (mounted) context.showToast(retryErr.toString());
            return;
          }
        }
      }
      if (mounted) {
        context.showToast(err.replaceFirst('NEEDS_ELEVATION:', ''));
      }
    } finally {
      if (mounted) setState(() => _updatingAutoStart = false);
    }
  }

  Future<void> _installOrUpgradeService() async {
    if (_updatingAutoStart || !mounted) return;
    final controller = widget.controller;
    final s = controller.strings;
    void setStep(String step) {
      if (mounted) setState(() => _serviceActionStep = step);
    }

    setState(() {
      _updatingAutoStart = true;
      _serviceActionKind = 'install';
      _serviceActionStep = s.t('准备部署服务…', 'Preparing...');
    });
    try {
      final validIds = controller.snapshot.settings.autoStartRoomIds
          .where((id) => controller.snapshot.rooms.any((r) => r.id == id))
          .toList();
      final svcStatus = controller.snapshot.serviceStatus;
      final localCheck = controller.inspectLocalWindowsServiceFiles();
      final needsInPlaceUpgrade = svcStatus.installed &&
          (svcStatus.activeInThisCore ||
              svcStatus.versionMismatch ||
              svcStatus.needsRepair ||
              localCheck.missingFiles.isNotEmpty ||
              localCheck.binaryOutdated);

      if (needsInPlaceUpgrade) {
        final msg = await controller.upgradeOrRepairWindowsService(
          onStep: setStep,
        );
        if (mounted) context.showToast(msg);
        return;
      }

      if (!controller.snapshot.diagnostics.isElevatedAdmin) {
        setStep(s.t('请求管理员权限…', 'Requesting admin...'));
        final ok = await controller.elevateCoreInPlaceWindows();
        if (!ok) {
          if (mounted) {
            context.showToast(
              s.t('安装系统服务需要管理员权限', 'Admin permission required'),
            );
          }
          return;
        }
      }
      final msg = await controller.installWindowsService(
        autoStartRoomIds: validIds,
        onStep: setStep,
      );
      if (mounted) context.showToast(msg);
    } catch (e) {
      if (mounted) {
        context.showToast(e.toString().replaceFirst('NEEDS_ELEVATION:', ''));
      }
    } finally {
      if (mounted) {
        _refreshLocalSvcCheck();
        setState(() {
          _updatingAutoStart = false;
          _serviceActionKind = null;
          _serviceActionStep = null;
        });
      }
    }
  }

  Future<void> _uninstallService() async {
    if (_updatingAutoStart || !mounted) return;
    final controller = widget.controller;
    final s = controller.strings;
    void setStep(String step) {
      if (mounted) setState(() => _serviceActionStep = step);
    }

    setState(() {
      _updatingAutoStart = true;
      _serviceActionKind = 'uninstall';
      _serviceActionStep = s.t('准备卸载服务…', 'Preparing...');
    });
    try {
      if (!controller.snapshot.diagnostics.isElevatedAdmin &&
          !controller.snapshot.serviceStatus.activeInThisCore) {
        setStep(s.t('请求管理员权限…', 'Requesting admin...'));
        final ok = await controller.elevateCoreInPlaceWindows();
        if (!ok) {
          if (mounted) {
            context.showToast(
              s.t('卸载系统服务需要管理员权限', 'Admin permission required'),
            );
          }
          return;
        }
      }
      final msg = await controller.uninstallWindowsService(onStep: setStep);
      if (mounted) context.showToast(msg);
    } catch (e) {
      if (mounted) {
        context.showToast(e.toString().replaceFirst('NEEDS_ELEVATION:', ''));
      }
    } finally {
      if (mounted) {
        _refreshLocalSvcCheck();
        setState(() {
          _updatingAutoStart = false;
          _serviceActionKind = null;
          _serviceActionStep = null;
        });
      }
    }
  }

  @override
  void dispose() {
    _nickFocus.removeListener(_onInputFocusChanged);
    _listenPortFocus.removeListener(_onInputFocusChanged);
    _nicknameCtrl.dispose();
    _nickFocus.dispose();
    _listenPortCtrl.dispose();
    _listenPortFocus.dispose();
    super.dispose();
  }

  double _nearestUiScaleOption(double raw) {
    const options = [0.9, 1.0, 1.1, 1.25];
    var best = 1.0;
    var bestDiff = 999.0;
    for (final opt in options) {
      final d = (raw - opt).abs();
      if (d < bestDiff) {
        bestDiff = d;
        best = opt;
      }
    }
    return best;
  }

  @override
  Widget build(BuildContext context) {
    final snap = widget.controller.snapshot;
    final settings = snap.settings;

    if (!_settingsSyncScheduled &&
        ((settings.nickname != _syncedNickname && !_nickFocus.hasFocus) ||
            (settings.listenPort != _syncedListenPort &&
                !_listenPortFocus.hasFocus))) {
      _settingsSyncScheduled = true;
      final nextNick = settings.nickname;
      final nextPort = settings.listenPort;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        _settingsSyncScheduled = false;
        if (!mounted) return;
        if (nextNick != _syncedNickname && !_nickFocus.hasFocus) {
          _syncedNickname = nextNick;
          _nicknameCtrl.text = _syncedNickname;
        }
        if (nextPort != _syncedListenPort && !_listenPortFocus.hasFocus) {
          _syncedListenPort = nextPort;
          _listenPortCtrl.text = _syncedListenPort?.toString() ?? '';
        }
      });
    }

    return LayoutBuilder(
      builder: (ctx, outerBox) {
        final isCompact = AppBreakpoints.isMobileWidth(outerBox.maxWidth);
        final hPad = isCompact ? 14.0 : 24.0;
        final subIndent = outerBox.maxWidth < 500 ? 0.0 : 10.0;
        return SingleChildScrollView(
          padding: EdgeInsets.fromLTRB(hPad, 8, hPad, 32),
          child: Center(
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 900),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  // 1. Appearance & Language
                  _buildAppearanceCard(context, isCompact: isCompact),
                  const SizedBox(height: 14),

                  // 2. App Mode (Standalone card — global capability switch across pages)
                  _buildAppModeCard(context, isCompact: isCompact),
                  const SizedBox(height: 14),

                  // 3. Profile & Network Transport Preferences
                  _buildIdentityNetworkCard(context, isCompact: isCompact),
                  if (Platform.isWindows) ...[
                    const SizedBox(height: 14),
                    _buildServiceAutostartCard(context),
                  ],
                  const SizedBox(height: 14),

                  // 4. Network & Environment Diagnostics
                  _buildAdvancedNetworkCard(
                    context,
                    subIndent: subIndent,
                  ),
                  const SizedBox(height: 14),

                  // 5. Software Update
                  _buildUpdateCard(context, snap),
                  const SizedBox(height: 14),

                  // 6. Live Core Logs with Filter, Sanitized Copy & .txt Report Export
                  _buildLogsCard(context),
                  const SizedBox(height: 14),

                  // 7. Encrypted Backup
                  _buildBackupCard(context),
                  const SizedBox(height: 14),

                  // 8. About LanLink
                  _buildAboutCard(context, snap),
                ],
              ),
            ),
          ),
        );
      },
    );
  }
}
