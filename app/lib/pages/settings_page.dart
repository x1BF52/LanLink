import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../models/app_models.dart';
import '../services/desktop_window_service.dart';
import '../state/app_controller.dart';
import '../theme/md3_theme.dart';
import '../utils/ui_helpers.dart';
import '../widgets/backup_dialog.dart';
import '../widgets/brand_logo.dart';
import '../widgets/common_card.dart';
import '../widgets/room_dialogs.dart';
import '../widgets/update_dialog.dart';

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
  bool _updatingAutoStart = false;
  String? _serviceActionStep;
  String? _serviceActionKind; // 'install' | 'uninstall'
  ({List<String> missingFiles, bool binaryOutdated}) _localSvcCheck = (
    missingFiles: const <String>[],
    binaryOutdated: false,
  );
  bool _lastSvcInstalledFlag = false;
  bool _svcCheckScheduled = false;
  _LogFilterMode _logFilter = _LogFilterMode.all;

  void _refreshLocalSvcCheck() {
    _localSvcCheck = widget.controller.inspectLocalWindowsServiceFiles();
  }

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

  @override
  void initState() {
    super.initState();
    _syncedNickname = widget.controller.settings.nickname;
    _syncedListenPort = widget.controller.settings.listenPort;
    _nicknameCtrl = TextEditingController(text: _syncedNickname);
    _nickFocus = FocusNode();
    _listenPortCtrl = TextEditingController(
      text: _syncedListenPort?.toString() ?? '',
    );
    _listenPortFocus = FocusNode();
    _refreshLocalSvcCheck();
    _lastSvcInstalledFlag = widget.controller.snapshot.serviceStatus.installed;
  }

  Future<void> _applySettings(UserSettings next) async {
    try {
      await widget.controller.updateSettings(next);
    } catch (e) {
      if (mounted) context.showToast(e.toString());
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
      if (mounted) {
        if (controller.snapshot.serviceStatus.activeInThisCore) {
          context.showToast(s.t('系统服务自连房间已更新', 'Service auto-connect rooms updated'));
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
    } catch (e) {
      final err = e.toString();
      if (err.contains('NEEDS_ELEVATION:') && Platform.isWindows && mounted) {
        final ok = await controller.elevateCoreInPlaceWindows();
        if (ok) {
          try {
            await controller.configureAutoStart(
              enabled: enabled,
              silent: silent,
              headless: headless,
              roomIds: roomIds,
              preferElevated: preferElevated,
            );
            if (mounted) {
              context.showToast(
                enabled
                    ? s.t('开机自启配置已更新', 'Auto-start updated')
                    : s.t('已关闭开机自启', 'Auto-start disabled'),
              );
            }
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
    final controller = widget.controller;
    final s = controller.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final snap = controller.snapshot;
    final settings = snap.settings;
    final diag = snap.diagnostics;
    final autoStart = snap.autoStart;
    final svcStatus = snap.serviceStatus;

    if (settings.nickname != _syncedNickname && !_nickFocus.hasFocus) {
      _syncedNickname = settings.nickname;
      _nicknameCtrl.text = _syncedNickname;
    }
    if (settings.listenPort != _syncedListenPort && !_listenPortFocus.hasFocus) {
      _syncedListenPort = settings.listenPort;
      _listenPortCtrl.text = _syncedListenPort?.toString() ?? '';
    }

    return LayoutBuilder(
      builder: (ctx, outerBox) {
        final isCompact = outerBox.maxWidth < 600;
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
                  CommonCard(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        CardHeader(
                          icon: Icons.palette_outlined,
                          title: s.t('外观与语言', 'Appearance & Language'),
                        ),
                        const SizedBox(height: 6),
                        Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          _buildSettingControlRow(
                            context,
                            label: s.t('主题色', 'Theme Color'),
                            minInlineWidth: 268,
                            control: Wrap(
                              spacing: 8,
                              runSpacing: 8,
                              alignment: WrapAlignment.end,
                              crossAxisAlignment: WrapCrossAlignment.center,
                              children: kSeedColorPresets.map((preset) {
                                final selected =
                                    settings.seedColorHex.toUpperCase() ==
                                        preset.hex.toUpperCase();
                                final label =
                                    s.isZh ? preset.nameZh : preset.nameEn;
                                return Tooltip(
                                  message: label,
                                  child: InkWell(
                                    borderRadius: BorderRadius.circular(999),
                                    onTap: () => _applySettings(
                                      settings.copyWith(
                                        seedColorHex: preset.hex,
                                      ),
                                    ),
                                    child: AnimatedContainer(
                                      duration: const Duration(milliseconds: 180),
                                      width: 28,
                                      height: 28,
                                      padding: const EdgeInsets.all(2),
                                      decoration: BoxDecoration(
                                        shape: BoxShape.circle,
                                        border: Border.all(
                                          color: selected
                                              ? preset.color
                                              : cs.outlineVariant
                                                  .withValues(alpha: 0.45),
                                          width: selected ? 2.0 : 1.0,
                                        ),
                                      ),
                                      child: DecoratedBox(
                                        decoration: BoxDecoration(
                                          color: preset.color,
                                          shape: BoxShape.circle,
                                        ),
                                        child: selected
                                            ? const Icon(
                                                Icons.check_rounded,
                                                size: 14,
                                                color: Colors.white,
                                              )
                                            : null,
                                      ),
                                    ),
                                  ),
                                );
                              }).toList(),
                            ),
                          ),
                    const Divider(height: 1),
                    _buildSettingControlRow(
                      context,
                      label: s.t('明暗主题', 'Theme Mode'),
                      minInlineWidth: 315,
                      control: SingleChildScrollView(
                        scrollDirection: Axis.horizontal,
                        child: SegmentedButton<String>(
                          showSelectedIcon: false,
                          style: isCompact
                              ? ButtonStyle(
                                  padding: WidgetStateProperty.all(
                                    const EdgeInsets.symmetric(
                                      horizontal: 10,
                                      vertical: 0,
                                    ),
                                  ),
                                )
                              : null,
                          segments: [
                            ButtonSegment(
                              value: 'system',
                              label: Row(
                                mainAxisSize: MainAxisSize.min,
                                children: [
                                  const Icon(
                                    Icons.brightness_auto_rounded,
                                    size: 16,
                                  ),
                                  const SizedBox(width: 6),
                                  Text(s.t('自动', 'Auto')),
                                ],
                              ),
                            ),
                            ButtonSegment(
                              value: 'light',
                              label: Row(
                                mainAxisSize: MainAxisSize.min,
                                children: [
                                  const Icon(
                                    Icons.light_mode_outlined,
                                    size: 16,
                                  ),
                                  const SizedBox(width: 6),
                                  Text(s.t('浅色', 'Light')),
                                ],
                              ),
                            ),
                            ButtonSegment(
                              value: 'dark',
                              label: Row(
                                mainAxisSize: MainAxisSize.min,
                                children: [
                                  const Icon(
                                    Icons.dark_mode_outlined,
                                    size: 16,
                                  ),
                                  const SizedBox(width: 6),
                                  Text(s.t('深色', 'Dark')),
                                ],
                              ),
                            ),
                          ],
                          selected: {settings.themeMode},
                          onSelectionChanged: (v) => _applySettings(
                            settings.copyWith(themeMode: v.first),
                          ),
                        ),
                      ),
                    ),
                    const Divider(height: 1),
                    _buildSettingControlRow(
                      context,
                      label: s.t('界面语言', 'Language'),
                      minInlineWidth: 255,
                      control: SingleChildScrollView(
                        scrollDirection: Axis.horizontal,
                        child: SegmentedButton<String>(
                          showSelectedIcon: false,
                          style: isCompact
                              ? ButtonStyle(
                                  padding: WidgetStateProperty.all(
                                    const EdgeInsets.symmetric(
                                      horizontal: 10,
                                      vertical: 0,
                                    ),
                                  ),
                                )
                              : null,
                          segments: const [
                            ButtonSegment(value: 'zh', label: Text('简体中文')),
                            ButtonSegment(value: 'en', label: Text('English')),
                          ],
                          selected: {settings.language},
                          onSelectionChanged: (v) => _applySettings(
                            settings.copyWith(language: v.first),
                          ),
                        ),
                      ),
                    ),
                    if (Platform.isWindows) ...[
                      const Divider(height: 1),
                      _buildSettingControlRow(
                        context,
                        label: s.t('窗口大小', 'Window Size'),
                        minInlineWidth: 260,
                        control: OutlinedButton.icon(
                          style: OutlinedButton.styleFrom(
                            tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                            minimumSize: const Size(0, 38),
                            padding: const EdgeInsets.symmetric(
                              horizontal: 14,
                              vertical: 0,
                            ),
                          ),
                          onPressed: () async {
                            final sz = await DesktopWindowService.instance
                                .resetWindowSize();
                            if (context.mounted) {
                              final w = sz.width.round();
                              final h = sz.height.round();
                              context.showToast(
                                s.t(
                                  '已还原默认窗口大小 ($w×$h)',
                                  'Window size reset to $w×$h',
                                ),
                              );
                            }
                          },
                          icon: const Icon(
                            Icons.aspect_ratio_rounded,
                            size: 17,
                          ),
                          label: Text(
                            s.t('重置窗口大小', 'Reset Window'),
                          ),
                        ),
                      ),
                    ],
                    const Divider(height: 1),
                    _buildSettingControlRow(
                      context,
                      label: s.t('界面缩放', 'UI Scale'),
                      minInlineWidth: 325,
                      control: SingleChildScrollView(
                        scrollDirection: Axis.horizontal,
                        child: SegmentedButton<double>(
                          showSelectedIcon: false,
                          style: isCompact
                              ? ButtonStyle(
                                  padding: WidgetStateProperty.all(
                                    const EdgeInsets.symmetric(
                                      horizontal: 10,
                                      vertical: 0,
                                    ),
                                  ),
                                )
                              : null,
                          segments: const [
                            ButtonSegment(value: 0.9, label: Text('90%')),
                            ButtonSegment(value: 1.0, label: Text('100%')),
                            ButtonSegment(value: 1.1, label: Text('110%')),
                            ButtonSegment(value: 1.25, label: Text('125%')),
                          ],
                          selected: {
                            _nearestUiScaleOption(settings.uiScale),
                          },
                          onSelectionChanged: (v) => _applySettings(
                            settings.copyWith(uiScale: v.first),
                          ),
                        ),
                      ),
                    ),
                        ],
                      ),
                  ],
                ),
              ),
              const SizedBox(height: 14),

              // 2. App Mode (Standalone card — global capability switch across pages)
              CommonCard(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    CardHeader(
                      icon: Icons.layers_outlined,
                      title: s.t('使用模式', 'App Mode'),
                    ),
                    const SizedBox(height: 6),
                    Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        _buildSettingControlRow(
                          context,
                          label: s.t('功能层级', 'Experience'),
                          subtitle: settings.proMode
                              ? s.t(
                                  '显示子网路由、远程唤醒、系统服务等高级选项',
                                  'Unlocks subnet routing, Wake-on-LAN, system service, and transport tuning',
                                )
                              : s.t(
                                  '隐藏高级选项，已保存的配置会保留',
                                  'Hides advanced networking options while preserving saved Pro configs',
                                ),
                            minInlineWidth: 420,
                            control: SingleChildScrollView(
                              scrollDirection: Axis.horizontal,
                              child: SegmentedButton<bool>(
                                showSelectedIcon: false,
                                style: isCompact
                                    ? ButtonStyle(
                                        padding: WidgetStateProperty.all(
                                          const EdgeInsets.symmetric(
                                            horizontal: 10,
                                            vertical: 0,
                                          ),
                                        ),
                                      )
                                    : null,
                                segments: [
                                  ButtonSegment(
                                    value: false,
                                    label: Text(s.t('简洁联机', 'Simple')),
                                  ),
                                  ButtonSegment(
                                    value: true,
                                    label: Text(s.t('专业组网', 'Pro Network')),
                                  ),
                                ],
                                selected: {settings.proMode},
                                onSelectionChanged: (v) async {
                                  final nextPro = v.first;
                                  await _applySettings(
                                    settings.copyWith(proMode: nextPro),
                                  );
                                  if (mounted) {
                                    context.showToast(
                                      nextPro
                                          ? s.t(
                                              '已切换至专业组网模式',
                                              'Switched to Pro Network mode',
                                            )
                                          : s.t(
                                              '已切换至简洁联机模式',
                                              'Switched to Simple mode',
                                            ),
                                    );
                                  }
                                },
                              ),
                            ),
                          ),
                        ],
                      ),
                  ],
                ),
              ),
              const SizedBox(height: 14),
              // 3. Profile & Network Transport Preferences
              CommonCard(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    CardHeader(
                      icon: Icons.tune_rounded,
                      title: s.t('昵称与网络', 'Profile & Network'),
                    ),
                    const SizedBox(height: 14),
                    Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                          Row(
                      children: [
                        Expanded(
                          child: TextField(
                            controller: _nicknameCtrl,
                            focusNode: _nickFocus,
                            maxLength: 24,
                            decoration: InputDecoration(
                              labelText: s.t('联机昵称', 'Display Nickname'),
                              hintText: isCompact
                                  ? s.t('输入昵称', 'Nickname')
                                  : s.t('输入你在房间内显示的昵称', 'Enter your nickname'),
                              prefixIcon: const Icon(
                                Icons.badge_outlined,
                                size: 20,
                              ),
                              suffixIcon: IconButton(
                                tooltip: s.t('随机昵称', 'Random'),
                                onPressed: () {
                                  _nicknameCtrl.text = pickRandomFriendlyNickname(
                                    s.isZh,
                                    avoid: _nicknameCtrl.text,
                                  );
                                },
                                icon: const Icon(
                                  Icons.auto_awesome_outlined,
                                  size: 19,
                                ),
                              ),
                              counterText: '',
                            ),
                          ),
                        ),
                        const SizedBox(width: 8),
                        FilledButton.tonal(
                          style: FilledButton.styleFrom(
                            tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                            minimumSize: const Size(0, 42),
                            padding: const EdgeInsets.symmetric(horizontal: 16),
                          ),
                          onPressed: !controller.coreConnected
                              ? null
                              : () async {
                                  final name = _nicknameCtrl.text.trim();
                                  if (name.isEmpty) {
                                    context.showToast(
                                      s.t('昵称不能为空', 'Nickname cannot be empty'),
                                    );
                                    return;
                                  }
                                  try {
                                    await controller.updateSettings(
                                      settings.copyWith(
                                        nickname: name,
                                        nicknameCustomized: true,
                                      ),
                                    );
                                    _syncedNickname = name;
                                    if (context.mounted) {
                                      context.showToast(
                                        snap.session.isActive
                                            ? s.t(
                                                '昵称已保存为「$name」，重连后生效',
                                                'Saved "$name" (applies on reconnect)',
                                              )
                                            : s.t(
                                                '昵称已更新为「$name」',
                                                'Nickname saved: $name',
                                              ),
                                      );
                                    }
                                  } catch (e) {
                                    if (context.mounted) {
                                      context.showToast(e.toString());
                                    }
                                  }
                                },
                          child: Text(s.t('保存', 'Save')),
                        ),
                      ],
                    ),
                    const SizedBox(height: 14),
                    const Divider(height: 1),
                    _buildSettingControlRow(
                      context,
                      label: s.t('弱网加速', 'TCP Acceleration'),
                      subtitle: s.t(
                        '优化 TCP 联机与串流，KCP 偏低延迟、QUIC 偏高带宽',
                        'Accelerates TCP over lossy links. KCP favors low latency; QUIC favors higher throughput',
                      ),
                      minInlineWidth: 420,
                      control: SingleChildScrollView(
                        scrollDirection: Axis.horizontal,
                        child: SegmentedButton<String>(
                          showSelectedIcon: false,
                          style: isCompact
                              ? ButtonStyle(
                                  padding: WidgetStateProperty.all(
                                    const EdgeInsets.symmetric(
                                      horizontal: 10,
                                      vertical: 0,
                                    ),
                                  ),
                                )
                              : null,
                          segments: [
                            ButtonSegment(
                              value: 'off',
                              label: Text(s.t('关闭', 'Off')),
                            ),
                            const ButtonSegment(
                              value: 'kcp',
                              label: Text('KCP'),
                            ),
                            const ButtonSegment(
                              value: 'quic',
                              label: Text('QUIC'),
                            ),
                          ],
                          selected: {
                            settings.enableQuicProxy
                                ? 'quic'
                                : (settings.enableKcp ? 'kcp' : 'off'),
                          },
                          onSelectionChanged: (v) {
                            final mode = v.first;
                            _applySettings(
                              settings.copyWith(
                                enableKcp: mode == 'kcp',
                                enableQuicProxy: mode == 'quic',
                              ),
                            );
                          },
                        ),
                      ),
                    ),
                    const Divider(height: 1),
                    _buildSettingSwitchRow(
                      context,
                      title: s.t(
                        '延迟优先路由',
                        'Latency-First Routing',
                      ),
                      subtitle: s.t(
                        '直连绕路或被限速时优先走低延迟中继',
                        'Allows faster relays to beat slow or throttled P2P links',
                      ),
                      value: settings.latencyFirst,
                      onChanged: (v) => _applySettings(
                        settings.copyWith(latencyFirst: v),
                      ),
                    ),
                    if (settings.proMode) ...[
                      const Divider(height: 1),
                      _buildSettingSwitchRow(
                        context,
                        title: s.t(
                          '用户态协议栈',
                          'User-Space Stack',
                        ),
                        subtitle: s.t(
                          '遇防火墙拦截转发时可手动开启',
                          'Auto-enabled for subnet sharing; toggle manually for strict firewalls',
                        ),
                        value: settings.useSmoltcp,
                        onChanged: (v) => _applySettings(
                          settings.copyWith(useSmoltcp: v),
                        ),
                      ),
                      const Divider(height: 1),
                      _buildSettingControlRow(
                        context,
                        label: s.t('隧道 MTU', 'Tunnel MTU'),
                        subtitle: s.t(
                          '遇校园网或拨号卡死可尝试调低',
                          'Lower if PPPoE or campus networks stall TCP',
                        ),
                        minInlineWidth: 420,
                        control: SingleChildScrollView(
                          scrollDirection: Axis.horizontal,
                          child: SegmentedButton<int>(
                            showSelectedIcon: false,
                            style: isCompact
                                ? ButtonStyle(
                                    padding: WidgetStateProperty.all(
                                      const EdgeInsets.symmetric(
                                        horizontal: 10,
                                        vertical: 0,
                                      ),
                                    ),
                                  )
                                : null,
                            segments: [
                              ButtonSegment(
                                value: 0,
                                label: Text(s.t('自动', 'Auto')),
                              ),
                              const ButtonSegment(
                                value: 1360,
                                label: Text('1360'),
                              ),
                              const ButtonSegment(
                                value: 1280,
                                label: Text('1280'),
                              ),
                            ],
                            selected: {
                              (settings.mtu == 1360 || settings.mtu == 1280)
                                  ? settings.mtu!
                                  : 0,
                            },
                            onSelectionChanged: (v) {
                              final nextMtu = v.first;
                              _applySettings(
                                nextMtu == 0
                                    ? settings.copyWith(clearMtu: true)
                                    : settings.copyWith(mtu: nextMtu),
                              );
                            },
                          ),
                        ),
                      ),
                      const Divider(height: 1),
                      Padding(
                        padding: const EdgeInsets.symmetric(vertical: 10),
                        child: Row(
                          children: [
                            Expanded(
                              child: TextField(
                                controller: _listenPortCtrl,
                                focusNode: _listenPortFocus,
                                keyboardType: TextInputType.number,
                                decoration: InputDecoration(
                                  labelText: s.t(
                                    '固定监听端口',
                                    'Listener Port',
                                  ),
                                  hintText: s.t(
                                    '留空自动分配 (1024-65535)',
                                    'Auto (1024-65535)',
                                  ),
                                  prefixIcon: const Icon(
                                    Icons.settings_ethernet_rounded,
                                    size: 19,
                                  ),
                                ),
                              ),
                            ),
                            const SizedBox(width: 8),
                            FilledButton.tonal(
                              style: FilledButton.styleFrom(
                                tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                                minimumSize: const Size(0, 42),
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 16,
                                ),
                              ),
                              onPressed: !controller.coreConnected
                                  ? null
                                  : () async {
                                      final raw = _listenPortCtrl.text.trim();
                                      if (raw.isEmpty) {
                                        await _applySettings(
                                          settings.copyWith(
                                            clearListenPort: true,
                                          ),
                                        );
                                        if (mounted) {
                                          context.showToast(
                                            s.t(
                                              '已恢复自动随机监听端口',
                                              'Restored random listener port',
                                            ),
                                          );
                                        }
                                        return;
                                      }
                                      final p = int.tryParse(raw);
                                      if (p == null || p < 1024 || p > 65535) {
                                        if (mounted) {
                                          context.showToast(
                                            s.t(
                                              '请输入 1024~65535 之间的有效端口',
                                              'Port must be 1024-65535',
                                            ),
                                          );
                                        }
                                        return;
                                      }
                                      await _applySettings(
                                        settings.copyWith(listenPort: p),
                                      );
                                      if (mounted) {
                                        context.showToast(
                                          s.t(
                                            '已保存固定监听端口 $p',
                                            'Saved listener port $p',
                                          ),
                                        );
                                      }
                                    },
                              child: Text(s.t('应用', 'Apply')),
                            ),
                          ],
                        ),
                      ),
                    ],
                    if (Platform.isWindows) ...[
                      const Divider(height: 1),
                      _buildSettingSwitchRow(
                        context,
                        title: s.t(
                          '联机时关闭窗口缩至托盘',
                          'Minimize to tray while connected',
                        ),
                        subtitle: s.t(
                          '联机中点 × 保持后台运行，未联机则直接退出',
                          'Stays connected in tray; idle close exits cleanly',
                        ),
                        value: settings.closeToTray,
                        onChanged: (v) => _applySettings(
                          settings.copyWith(closeToTray: v),
                        ),
                      ),
                    ],
                        ],
                      ),
                  ],
                ),
              ),
              if (Platform.isWindows) ...[
                const SizedBox(height: 14),
                CommonCard(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      CardHeader(
                        icon: Icons.power_settings_new_rounded,
                        title: s.t('开机自启与后台服务', 'Start on Boot & Service'),
                        trailing: svcStatus.isServiceActive
                            ? TonalBadge(
                                icon: Icons.dns_outlined,
                                backgroundColor: cs.primaryContainer,
                                foregroundColor: cs.onPrimaryContainer,
                                label: s.t('系统服务运行中', 'Service Running'),
                              )
                            : (svcStatus.isHeadlessMode
                                ? TonalBadge(
                                    icon: Icons.memory_rounded,
                                    backgroundColor: cs.primaryContainer,
                                    foregroundColor: cs.onPrimaryContainer,
                                    label: s.t('无头后台运行中', 'Headless Active'),
                                  )
                                : (autoStart.enabled
                                    ? TonalBadge(
                                        icon: autoStart.isTaskScheduler
                                            ? Icons.verified_user_outlined
                                            : Icons.check_circle_outline_rounded,
                                        backgroundColor: autoStart.isTaskScheduler
                                            ? cs.primaryContainer
                                            : cs.secondaryContainer,
                                        foregroundColor: autoStart.isTaskScheduler
                                            ? cs.onPrimaryContainer
                                            : cs.onSecondaryContainer,
                                        label: autoStart.headless
                                            ? s.t('无头自启', 'Headless Boot')
                                            : (autoStart.isTaskScheduler
                                                ? s.t('计划任务 · 免 UAC', 'Task · No UAC')
                                                : s.t('已开启', 'Enabled')),
                                      )
                                    : null)),
                      ),
                      const SizedBox(height: 6),
                      Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                            if (!svcStatus.installed) ...[
                              _buildSettingSwitchRow(
                                context,
                                title: s.t(
                                  '开机自启',
                                  'Launch at sign-in',
                                ),
                                subtitle: s.t(
                                  '登录系统后自动启动并连接所选房间',
                                  'Starts after sign-in and connects selected rooms',
                                ),
                                value: autoStart.enabled,
                                onChanged:
                                    (!controller.coreConnected || _updatingAutoStart)
                                        ? null
                                        : (v) {
                                            final existingValid = settings
                                                .autoStartRoomIds
                                                .where(
                                                  (id) => snap.rooms
                                                      .any((r) => r.id == id),
                                                )
                                                .toList();
                                            _applyAutoStart(
                                              enabled: v,
                                              silent: settings.autoStartSilent,
                                              headless: settings.autoStartHeadless,
                                              roomIds: existingValid,
                                              preferElevated: v &&
                                                  (autoStart.isTaskScheduler ||
                                                      diag.isElevatedAdmin),
                                            );
                                          },
                              ),
                              if (autoStart.enabled) ...[
                                const Divider(height: 1),
                                _buildSettingSwitchRow(
                                  context,
                                  title: s.t(
                                    '无头后台启动',
                                    'Headless Boot',
                                  ),
                                  subtitle: s.t(
                                    '仅启动核心服务，不打开主窗口，关闭界面不断连',
                                    'Starts only lanlink-core; closing the window keeps rooms online',
                                  ),
                                  value: autoStart.headless || settings.autoStartHeadless,
                                  onChanged: (!controller.coreConnected ||
                                          _updatingAutoStart)
                                      ? null
                                      : (v) => _applyAutoStart(
                                            enabled: true,
                                            silent: settings.autoStartSilent,
                                            headless: v,
                                            roomIds: settings.autoStartRoomIds,
                                            preferElevated:
                                                autoStart.isTaskScheduler ||
                                                    diag.isElevatedAdmin,
                                          ),
                                ),
                                if (!(autoStart.headless || settings.autoStartHeadless)) ...[
                                  const Divider(height: 1),
                                  _buildSettingSwitchRow(
                                    context,
                                    title: s.t(
                                      '启动到托盘',
                                      'Start in Tray',
                                    ),
                                    subtitle: s.t(
                                      '开机时不显示主窗口',
                                      'Keep the main window hidden on startup',
                                    ),
                                    value: settings.autoStartSilent,
                                    onChanged: (!controller.coreConnected ||
                                            _updatingAutoStart)
                                        ? null
                                        : (v) => _applyAutoStart(
                                              enabled: true,
                                              silent: v,
                                              headless: false,
                                              roomIds: settings.autoStartRoomIds,
                                              preferElevated:
                                                  autoStart.isTaskScheduler ||
                                                      diag.isElevatedAdmin,
                                            ),
                                  ),
                                ],
                              ],
                            ],
                            if (autoStart.enabled ||
                                svcStatus.installed ||
                                (Platform.isWindows && settings.proMode)) ...[
                              const Divider(height: 1),
                              Padding(
                                padding: const EdgeInsets.symmetric(vertical: 12),
                                child: Column(
                                  crossAxisAlignment: CrossAxisAlignment.start,
                                  children: [
                                    Row(
                                      children: [
                                        Expanded(
                                          child: Text(
                                            s.t(
                                              '开机自动连接的房间 · 最多 4 个',
                                              'Rooms to auto-connect (up to 4)',
                                            ),
                                            style: tt.bodyMedium?.copyWith(
                                              fontWeight: FontWeight.w500,
                                            ),
                                          ),
                                        ),
                                        if (settings.autoStartRoomIds.isNotEmpty)
                                          Text(
                                            s.t(
                                              '已选 ${settings.autoStartRoomIds.length} 个',
                                              '${settings.autoStartRoomIds.length} selected',
                                            ),
                                            style: tt.labelSmall?.copyWith(
                                              color: cs.primary,
                                              fontWeight: FontWeight.w600,
                                            ),
                                          ),
                                      ],
                                    ),
                                    const SizedBox(height: 8),
                                    if (snap.rooms.isEmpty)
                                      Text(
                                        s.t(
                                          '暂无已保存房间，开机将仅启动后台引擎待命。',
                                          'No saved rooms yet; daemon will stay idle on boot.',
                                        ),
                                        style: tt.bodySmall?.copyWith(
                                          color: cs.onSurfaceVariant,
                                        ),
                                      )
                                    else
                                      Wrap(
                                        spacing: 8,
                                        runSpacing: 8,
                                        children: snap.rooms.map((room) {
                                          final selected = settings
                                              .autoStartRoomIds
                                              .contains(room.id);
                                          final modeTag = room.mode == 'tun'
                                              ? 'TUN'
                                              : s.t('免权限', 'No-TUN');
                                          return FilterChip(
                                            selected: selected,
                                            visualDensity: VisualDensity.compact,
                                            label: Text(
                                              '${room.label} · $modeTag',
                                              overflow: TextOverflow.ellipsis,
                                            ),
                                            onSelected: (!controller.coreConnected ||
                                                    _updatingAutoStart)
                                                ? null
                                                : (nextSel) {
                                                    final nextIds = List<String>.from(
                                                      settings.autoStartRoomIds,
                                                    );
                                                    if (nextSel) {
                                                      if (!nextIds.contains(room.id)) {
                                                        if (nextIds.length >= 4) {
                                                          context.showToast(
                                                            s.t(
                                                              '最多选择 4 个开机自连房间',
                                                              'Up to 4 auto-connect rooms',
                                                            ),
                                                          );
                                                          return;
                                                        }
                                                        nextIds.add(room.id);
                                                      }
                                                    } else {
                                                      nextIds.remove(room.id);
                                                    }
                                                    _applyAutoStart(
                                                      enabled: true,
                                                      silent:
                                                          settings.autoStartSilent,
                                                      headless: autoStart.headless ||
                                                          settings.autoStartHeadless,
                                                      roomIds: nextIds,
                                                      preferElevated:
                                                          autoStart.isTaskScheduler ||
                                                              diag.isElevatedAdmin,
                                                    );
                                                  },
                                          );
                                        }).toList(),
                                      ),
                                  ],
                                ),
                              ),
                              if (!svcStatus.installed &&
                                  autoStart.needsElevationForTun) ...[
                                Container(
                                  width: double.infinity,
                                  margin: const EdgeInsets.only(bottom: 10),
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: 12,
                                    vertical: 10,
                                  ),
                                  decoration: BoxDecoration(
                                    color: cs.tertiaryContainer
                                        .withValues(alpha: 0.65),
                                    borderRadius: BorderRadius.circular(12),
                                  ),
                                  child: Row(
                                    children: [
                                      Icon(
                                        Icons.admin_panel_settings_outlined,
                                        size: 18,
                                        color: cs.onTertiaryContainer,
                                      ),
                                      const SizedBox(width: 10),
                                      Expanded(
                                        child: Text(
                                          s.t(
                                            '所选房间包含 TUN 模式，建议升级为计划任务，开机免 UAC 提示。',
                                            'Selected TUN rooms need Task Scheduler auto-start to avoid UAC prompts on boot.',
                                          ),
                                          style: tt.bodySmall?.copyWith(
                                            color: cs.onTertiaryContainer,
                                          ),
                                        ),
                                      ),
                                      const SizedBox(width: 8),
                                      FilledButton.tonal(
                                        style: FilledButton.styleFrom(
                                          minimumSize: const Size(0, 36),
                                          padding: const EdgeInsets.symmetric(
                                            horizontal: 12,
                                          ),
                                        ),
                                        onPressed: _updatingAutoStart
                                            ? null
                                            : () => _applyAutoStart(
                                                  enabled: true,
                                                  silent:
                                                      settings.autoStartSilent,
                                                  headless: autoStart.headless ||
                                                      settings.autoStartHeadless,
                                                  roomIds:
                                                      settings.autoStartRoomIds,
                                                  preferElevated: true,
                                                ),
                                        child: Text(
                                          s.t('升级计划任务', 'Upgrade'),
                                        ),
                                      ),
                                    ],
                                  ),
                                ),
                              ],
                              if (!svcStatus.installed &&
                                  autoStart.pathMismatch) ...[
                                Container(
                                  width: double.infinity,
                                  margin: const EdgeInsets.only(bottom: 10),
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: 12,
                                    vertical: 10,
                                  ),
                                  decoration: BoxDecoration(
                                    color: cs.errorContainer
                                        .withValues(alpha: 0.55),
                                    borderRadius: BorderRadius.circular(12),
                                  ),
                                  child: Row(
                                    children: [
                                      Icon(
                                        Icons.drive_file_move_outlined,
                                        size: 18,
                                        color: cs.onErrorContainer,
                                      ),
                                      const SizedBox(width: 10),
                                      Expanded(
                                        child: Text(
                                          s.t(
                                            '检测到程序路径已变动，点击立即同步最新的启动路径。',
                                            'Executable path changed; click to update the boot entry.',
                                          ),
                                          style: tt.bodySmall?.copyWith(
                                            color: cs.onErrorContainer,
                                          ),
                                        ),
                                      ),
                                      const SizedBox(width: 8),
                                      FilledButton.tonal(
                                        style: FilledButton.styleFrom(
                                          minimumSize: const Size(0, 36),
                                          padding: const EdgeInsets.symmetric(
                                            horizontal: 12,
                                          ),
                                        ),
                                        onPressed: _updatingAutoStart
                                            ? null
                                            : () => _applyAutoStart(
                                                  enabled: true,
                                                  silent:
                                                      settings.autoStartSilent,
                                                  headless: autoStart.headless ||
                                                      settings.autoStartHeadless,
                                                  roomIds:
                                                      settings.autoStartRoomIds,
                                                  preferElevated:
                                                      autoStart.isTaskScheduler,
                                                ),
                                        child: Text(s.t('修复路径', 'Fix Path')),
                                      ),
                                    ],
                                  ),
                                ),
                              ],
                            ],
                            // Optional Windows Service Mode (Pro mode, or always visible as escape hatch if already installed!)
                            if (settings.proMode || svcStatus.installed) ...[
                            const Divider(height: 1),
                            Builder(
                              builder: (ctx) {
                                if (svcStatus.installed != _lastSvcInstalledFlag) {
                                  _lastSvcInstalledFlag = svcStatus.installed;
                                  _scheduleLocalSvcRefresh();
                                }
                                final localSvcCheck = _localSvcCheck;
                                final allMissing = <String>{
                                  ...svcStatus.missingFiles,
                                  ...localSvcCheck.missingFiles,
                                }.toList();
                                final needsRepair = svcStatus.installed &&
                                    (svcStatus.needsRepair ||
                                        allMissing.isNotEmpty);
                                final needsUpgrade = svcStatus.installed &&
                                    (svcStatus.versionMismatch ||
                                        localSvcCheck.binaryOutdated);
                                final isInstallBusy = _updatingAutoStart &&
                                    _serviceActionKind == 'install';
                                final isUninstallBusy = _updatingAutoStart &&
                                    _serviceActionKind == 'uninstall';
                                return Padding(
                                  padding:
                                      const EdgeInsets.only(top: 12, bottom: 4),
                                  child: Container(
                                    width: double.infinity,
                                    padding: const EdgeInsets.all(12),
                                    decoration: BoxDecoration(
                                      color: needsRepair
                                          ? cs.errorContainer
                                              .withValues(alpha: 0.40)
                                          : (svcStatus.installed
                                              ? cs.primaryContainer
                                                  .withValues(alpha: 0.35)
                                              : cs.surfaceContainerHighest
                                                  .withValues(alpha: 0.45)),
                                      borderRadius: BorderRadius.circular(12),
                                    ),
                                    child: Column(
                                      crossAxisAlignment:
                                          CrossAxisAlignment.start,
                                      children: [
                                        Row(
                                          children: [
                                            Icon(
                                              needsRepair
                                                  ? Icons.warning_amber_rounded
                                                  : Icons.dns_outlined,
                                              size: 18,
                                              color: needsRepair
                                                  ? cs.error
                                                  : (svcStatus.installed
                                                      ? cs.primary
                                                      : cs.onSurfaceVariant),
                                            ),
                                            const SizedBox(width: 8),
                                            Expanded(
                                              child: Text(
                                                s.t(
                                                  'Windows 系统服务',
                                                  'Windows Service',
                                                ),
                                                style: tt.titleSmall?.copyWith(
                                                  fontSize: 14,
                                                  fontWeight: FontWeight.w600,
                                                ),
                                              ),
                                            ),
                                          ],
                                        ),
                                        const SizedBox(height: 6),
                                        Text(
                                          needsRepair
                                              ? s.t(
                                                  '检测到服务目录缺少 ${allMissing.join("、")}，请点击下方「修复系统服务」一键补齐',
                                                  'Missing ${allMissing.join(", ")} in service directory. Click Repair Service below.',
                                                )
                                              : (svcStatus.installed
                                                  ? s.t(
                                                      '已安装 LanLinkService${svcStatus.installedVersion != null ? " v${svcStatus.installedVersion}" : ""}，锁屏前自动连接${needsUpgrade ? "（检测到新版程序，可一键同步升级）" : ""}',
                                                      'LanLinkService is installed. Connects before sign-in and stays online when closed.',
                                                    )
                                                  : s.t(
                                                      '锁屏界面即可自动组网，适合远程桌面或无人值守主机',
                                                      'Connects at the Windows lock screen before sign-in. Ideal for unattended hosts.',
                                                    )),
                                          style: tt.bodySmall?.copyWith(
                                            fontSize: 12.5,
                                            color: needsRepair
                                                ? cs.onErrorContainer
                                                : cs.onSurfaceVariant,
                                            height: 1.4,
                                          ),
                                        ),
                                        const SizedBox(height: 10),
                                        Wrap(
                                          spacing: 8,
                                          runSpacing: 8,
                                          children: [
                                            if (!svcStatus.installed)
                                              FilledButton.tonalIcon(
                                                style: FilledButton.styleFrom(
                                                  minimumSize:
                                                      const Size(0, 38),
                                                  padding: const EdgeInsets
                                                      .symmetric(
                                                    horizontal: 14,
                                                  ),
                                                ),
                                                onPressed: (!controller
                                                            .coreConnected ||
                                                        _updatingAutoStart)
                                                    ? null
                                                    : _installOrUpgradeService,
                                                icon: _updatingAutoStart
                                                    ? const SizedBox(
                                                        width: 14,
                                                        height: 14,
                                                        child:
                                                            CircularProgressIndicator(
                                                          strokeWidth: 2,
                                                        ),
                                                      )
                                                    : const Icon(
                                                        Icons
                                                            .install_desktop_rounded,
                                                        size: 17,
                                                      ),
                                                label: Text(
                                                  _updatingAutoStart &&
                                                          _serviceActionStep !=
                                                              null
                                                      ? _serviceActionStep!
                                                      : s.t(
                                                          '安装为系统服务',
                                                          'Install Service',
                                                        ),
                                                ),
                                              )
                                            else ...[
                                              if (needsRepair || needsUpgrade)
                                                FilledButton.tonalIcon(
                                                  style: FilledButton.styleFrom(
                                                    minimumSize:
                                                        const Size(0, 38),
                                                    padding: const EdgeInsets
                                                        .symmetric(
                                                      horizontal: 14,
                                                    ),
                                                  ),
                                                  onPressed: _updatingAutoStart
                                                      ? null
                                                      : _installOrUpgradeService,
                                                  icon: isInstallBusy
                                                      ? const SizedBox(
                                                          width: 14,
                                                          height: 14,
                                                          child:
                                                              CircularProgressIndicator(
                                                            strokeWidth: 2,
                                                          ),
                                                        )
                                                      : Icon(
                                                          needsRepair
                                                              ? Icons
                                                                  .build_circle_outlined
                                                              : Icons
                                                                  .system_update_alt_rounded,
                                                          size: 17,
                                                        ),
                                                  label: Text(
                                                    isInstallBusy &&
                                                            _serviceActionStep !=
                                                                null
                                                        ? _serviceActionStep!
                                                        : (needsRepair
                                                            ? s.t(
                                                                '修复系统服务',
                                                                'Repair Service',
                                                              )
                                                            : s.t(
                                                                '同步升级服务至 v${snap.coreVersion}',
                                                                'Upgrade Service',
                                                              )),
                                                  ),
                                                ),
                                              OutlinedButton.icon(
                                                style: OutlinedButton.styleFrom(
                                                  minimumSize:
                                                      const Size(0, 38),
                                                  padding: const EdgeInsets
                                                      .symmetric(
                                                    horizontal: 14,
                                                  ),
                                                ),
                                                onPressed: _updatingAutoStart
                                                    ? null
                                                    : _uninstallService,
                                                icon: isUninstallBusy
                                                    ? const SizedBox(
                                                        width: 14,
                                                        height: 14,
                                                        child:
                                                            CircularProgressIndicator(
                                                          strokeWidth: 2,
                                                        ),
                                                      )
                                                    : const Icon(
                                                        Icons
                                                            .delete_outline_rounded,
                                                        size: 17,
                                                      ),
                                                label: Text(
                                                  isUninstallBusy &&
                                                          _serviceActionStep !=
                                                              null
                                                      ? _serviceActionStep!
                                                      : s.t(
                                                          '卸载服务',
                                                          'Uninstall Service',
                                                        ),
                                                ),
                                              ),
                                            ],
                                          ],
                                        ),
                                      ],
                                    ),
                                  ),
                                );
                              },
                            ),
                            ],
                          ],
                        ),
                    ],
                  ),
                ),
              ],
              const SizedBox(height: 14),

              // 3. Network & Environment Diagnostics
              CommonCard(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    CardHeader(
                      icon: Icons.health_and_safety_outlined,
                      title: s.t('网络与环境状态', 'Network & Environment'),
                      trailing: Wrap(
                        spacing: 8,
                        runSpacing: 6,
                        crossAxisAlignment: WrapCrossAlignment.center,
                        children: [
                          if (Platform.isWindows && !diag.isElevatedAdmin)
                            OutlinedButton.icon(
                              style: OutlinedButton.styleFrom(
                                tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                                minimumSize: const Size(0, 38),
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 14,
                                  vertical: 0,
                                ),
                              ),
                              onPressed: controller.busy
                                  ? null
                                  : () async {
                                      try {
                                        final ok = await controller
                                            .elevateCoreInPlaceWindows();
                                        if (context.mounted) {
                                          context.showToast(
                                            ok
                                                ? s.t(
                                                    '已获取 TUN 管理员权限',
                                                    'TUN elevated successfully',
                                                  )
                                                : s.t(
                                                    '未获取到管理员权限',
                                                    'Elevation cancelled or denied',
                                                  ),
                                          );
                                        }
                                      } catch (e) {
                                        if (context.mounted) {
                                          context.showToast(e.toString());
                                        }
                                      }
                                    },
                              icon: const Icon(Icons.shield_outlined, size: 17),
                              label: Text(s.t('授权 TUN', 'Authorize TUN')),
                            ),
                          if (Platform.isWindows && diag.isElevatedAdmin)
                            OutlinedButton.icon(
                              style: OutlinedButton.styleFrom(
                                tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                                minimumSize: const Size(0, 38),
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 14,
                                  vertical: 0,
                                ),
                              ),
                              onPressed: (_fixingFirewall || controller.busy)
                                  ? null
                                  : () async {
                                      setState(() => _fixingFirewall = true);
                                      try {
                                        final msg = await controller
                                            .fixWindowsFirewall();
                                        if (context.mounted) {
                                          context.showToast(msg);
                                        }
                                      } catch (e) {
                                        if (context.mounted) {
                                          context.showToast(e.toString());
                                        }
                                      } finally {
                                        if (mounted) {
                                          setState(
                                            () => _fixingFirewall = false,
                                          );
                                        }
                                      }
                                    },
                              icon: _fixingFirewall
                                  ? const SizedBox(
                                      width: 15,
                                      height: 15,
                                      child: CircularProgressIndicator(
                                        strokeWidth: 2,
                                      ),
                                    )
                                  : const Icon(
                                      Icons.security_rounded,
                                      size: 17,
                                    ),
                              label: Text(s.t('修复防火墙', 'Fix Firewall')),
                            ),
                          FilledButton.tonalIcon(
                            style: FilledButton.styleFrom(
                              tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                              minimumSize: const Size(0, 38),
                              padding: const EdgeInsets.symmetric(
                                horizontal: 14,
                                vertical: 0,
                              ),
                            ),
                            onPressed: controller.busy
                                ? null
                                : () => controller.runDiagnostics(),
                            icon: const Icon(Icons.refresh_rounded, size: 17),
                            label: Text(
                              s.t('重新检测', 'Re-check'),
                              maxLines: 1,
                              softWrap: false,
                            ),
                          ),
                        ],
                      ),
                    ),
                    const SizedBox(height: 10),
                    _diagRow(
                      context,
                      Platform.isAndroid
                          ? s.t('EasyTier 引擎', 'EasyTier Engine')
                          : s.t('EasyTier 核心文件', 'EasyTier Binary'),
                      Platform.isAndroid
                          ? ''
                          : diag.easytierFound
                              ? (diag.easytierPath ?? 'OK')
                              : s.t('未找到 easytier-core.exe', 'Missing easytier-core'),
                      ok: Platform.isAndroid || diag.easytierFound,
                      indent: subIndent,
                      titleBadge: Platform.isAndroid
                          ? TonalBadge(
                              backgroundColor: cs.primaryContainer,
                              foregroundColor: cs.onPrimaryContainer,
                              label: s.t('已内置', 'Bundled'),
                            )
                          : null,
                    ),
                    if (!Platform.isAndroid) ...[
                      const Divider(),
                      _diagRow(
                        context,
                        s.t('TUN 授权状态', 'TUN Authorization'),
                        diag.isElevatedAdmin
                            ? s.t('已授权', 'Authorized')
                            : s.t('标准权限', 'Standard'),
                        ok: diag.isElevatedAdmin,
                        indent: subIndent,
                      ),
                    ],
                    const Divider(),
                    _diagRow(
                      context,
                      s.t('公网 IPv6', 'Public IPv6'),
                      diag.hasPublicIpv6 && diag.localIpv6s.isNotEmpty
                          ? diag.localIpv6s.first
                          : s.t('未检测到，使用 IPv4', 'Not detected, using IPv4'),
                      ok: diag.hasPublicIpv6,
                      indent: subIndent,
                      titleBadge: diag.hasPublicIpv6
                          ? TonalBadge(
                              backgroundColor: cs.primaryContainer,
                              foregroundColor: cs.onPrimaryContainer,
                              label: diag.localIpv6s.length > 1
                                  ? s.t(
                                      '可用 (+${diag.localIpv6s.length - 1})',
                                      'Available (+${diag.localIpv6s.length - 1})',
                                    )
                                  : s.t('可用', 'Available'),
                            )
                          : null,
                    ),
                    const Divider(),
                    _diagRow(
                      context,
                      s.t('公网出口 / NAT', 'Public Endpoint / NAT'),
                      diag.stunPublicAddr != null
                          ? '${diag.stunPublicAddr}  ·  ${diag.natHint}'
                          : (diag.natHint.isEmpty ? '-' : diag.natHint),
                      ok: diag.stunPublicAddr != null,
                      indent: subIndent,
                    ),
                    if (!Platform.isAndroid ||
                        diag.occupiedSubnets.contains('10.144.144.0/24')) ...[
                      const Divider(),
                      _diagRow(
                        context,
                        Platform.isAndroid
                            ? s.t('虚拟网段检测', 'Subnet Check')
                            : s.t('代理 TUN 与网段检测', 'Proxy TUN & Subnets'),
                        diag.proxyTunDetected && !Platform.isAndroid
                            ? s.t(
                                '检测到代理 TUN，规则模式下通常可直接联机',
                                'Proxy TUN detected — usually works in Rule mode',
                              )
                            : diag.routerFakeIpDetected
                                ? s.t(
                                    '检测到路由器 Fake-IP，已启用直连解析绕过',
                                    'Router Fake-IP detected — direct DNS bypass active',
                                  )
                                : diag.occupiedSubnets.contains('10.144.144.0/24')
                                    ? s.t(
                                        '10.144.144.0/24 已被占用，将自动避让',
                                        '10.144.144.0/24 in use — auto-avoid enabled',
                                      )
                                    : s.t(
                                        '未检测到冲突',
                                        'No conflicts detected',
                                      ),
                        ok: !(diag.proxyTunDetected && !Platform.isAndroid),
                        indent: subIndent,
                        trailing: (diag.proxyTunDetected && !Platform.isAndroid)
                            ? TextButton.icon(
                                style: TextButton.styleFrom(
                                  visualDensity: VisualDensity.compact,
                                  tapTargetSize:
                                      MaterialTapTargetSize.shrinkWrap,
                                ),
                                onPressed: () =>
                                    showProxyTunGuideDialog(context, controller),
                                icon: const Icon(
                                  Icons.alt_route_rounded,
                                  size: 16,
                                ),
                                label: Text(s.t('共存指南', 'Guide')),
                              )
                            : null,
                      ),
                    ],
                  ],
                ),
              ),
              const SizedBox(height: 14),

              // 4. Software Update (Domestic Mirror Accelerated)
              _buildUpdateCard(context, snap, subIndent: subIndent),
              const SizedBox(height: 14),

              // 5. Live Core Logs with Filter, Sanitized Copy & .txt Diagnostic Report Export
              Builder(
                builder: (context) {
                  final allLogs = controller.logs;
                  final errorCount = allLogs
                      .where((l) => l.level == 'error' || l.level == 'warn')
                      .length;
                  final filteredLogs = switch (_logFilter) {
                    _LogFilterMode.all => allLogs,
                    _LogFilterMode.errors => allLogs
                        .where((l) => l.level == 'error' || l.level == 'warn')
                        .toList(),
                    _LogFilterMode.coreOnly => allLogs
                        .where((l) => l.source != 'easytier')
                        .toList(),
                  };

                  final copyLogsBtn = OutlinedButton.icon(
                    style: OutlinedButton.styleFrom(
                      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                      minimumSize: const Size(0, 38),
                      padding: const EdgeInsets.symmetric(horizontal: 12),
                    ),
                    onPressed: () async {
                      final report = controller.buildSanitizedDiagnosticLog(
                        errorsOnly: _logFilter == _LogFilterMode.errors,
                      );
                      await Clipboard.setData(
                        ClipboardData(text: report),
                      );
                      if (context.mounted) {
                        context.showToast(
                          _logFilter == _LogFilterMode.errors
                              ? s.t(
                                  '已复制脱敏错误报告',
                                  'Sanitized error report copied',
                                )
                              : s.t(
                                  '已复制脱敏诊断日志',
                                  'Sanitized logs copied',
                                ),
                        );
                      }
                    },
                    icon: const Icon(Icons.copy_rounded, size: 16),
                    label: Text(s.t('复制日志', 'Copy Logs')),
                  );

                  final exportLogsBtn = OutlinedButton.icon(
                    style: OutlinedButton.styleFrom(
                      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                      minimumSize: const Size(0, 38),
                      padding: const EdgeInsets.symmetric(horizontal: 12),
                    ),
                    onPressed: _exportingLog
                        ? null
                        : () async {
                            setState(() => _exportingLog = true);
                            try {
                              final savedPath = await controller
                                  .exportSanitizedDiagnosticReport();
                              if (context.mounted) {
                                final fileName = savedPath
                                    .split(Platform.pathSeparator)
                                    .last;
                                context.showToast(
                                  s.t(
                                    '已导出脱敏诊断报告：$fileName',
                                    'Exported report: $fileName',
                                  ),
                                );
                              }
                            } catch (e) {
                              if (context.mounted) {
                                context.showToast(
                                  s.t('导出失败: $e', 'Export failed: $e'),
                                );
                              }
                            } finally {
                              if (mounted) {
                                setState(() => _exportingLog = false);
                              }
                            }
                          },
                    icon: _exportingLog
                        ? const SizedBox(
                            width: 14,
                            height: 14,
                            child: CircularProgressIndicator(
                              strokeWidth: 2,
                            ),
                          )
                        : const Icon(
                            Icons.download_rounded,
                            size: 16,
                          ),
                    label: Text(s.t('导出报告', 'Export .txt')),
                  );

                  return CommonCard(
                    child: LayoutBuilder(
                      builder: (ctx, logBox) {
                        final isNarrowLog = logBox.maxWidth < 500;
                        final filterChips = Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            ChoiceChip(
                              visualDensity: VisualDensity.compact,
                              labelPadding: isNarrowLog
                                  ? const EdgeInsets.symmetric(horizontal: 6)
                                  : null,
                              showCheckmark: false,
                              label: Text(
                                s.t(
                                  '全部 (${allLogs.length})',
                                  'All (${allLogs.length})',
                                ),
                              ),
                              selected: _logFilter == _LogFilterMode.all,
                              onSelected: (_) => setState(
                                () => _logFilter = _LogFilterMode.all,
                              ),
                            ),
                            const SizedBox(width: 6),
                            ChoiceChip(
                              visualDensity: VisualDensity.compact,
                              labelPadding: isNarrowLog
                                  ? const EdgeInsets.symmetric(horizontal: 6)
                                  : null,
                              showCheckmark: false,
                              label: Text(
                                isNarrowLog
                                    ? s.t('异常 ($errorCount)', 'Warn ($errorCount)')
                                    : s.t(
                                        '仅错误与警告 ($errorCount)',
                                        'Errors & Warnings ($errorCount)',
                                      ),
                              ),
                              selected: _logFilter == _LogFilterMode.errors,
                              onSelected: (_) => setState(
                                () => _logFilter = _LogFilterMode.errors,
                              ),
                            ),
                            const SizedBox(width: 6),
                            ChoiceChip(
                              visualDensity: VisualDensity.compact,
                              labelPadding: isNarrowLog
                                  ? const EdgeInsets.symmetric(horizontal: 6)
                                  : null,
                              showCheckmark: false,
                              label: Text(
                                isNarrowLog
                                    ? s.t('核心', 'Core')
                                    : s.t('仅核心事件', 'Events Only'),
                              ),
                              selected: _logFilter == _LogFilterMode.coreOnly,
                              onSelected: (_) => setState(
                                () => _logFilter = _LogFilterMode.coreOnly,
                              ),
                            ),
                          ],
                        );

                        return Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            CardHeader(
                              icon: Icons.receipt_long_outlined,
                              title: s.t('实时运行日志', 'Live Logs'),
                              trailing: isNarrowLog
                                  ? TonalBadge(
                                      label: 'Core v${snap.coreVersion}',
                                    )
                                  : Wrap(
                                      spacing: 8,
                                      runSpacing: 6,
                                      crossAxisAlignment:
                                          WrapCrossAlignment.center,
                                      children: [
                                        TonalBadge(
                                          label: 'Core v${snap.coreVersion}',
                                        ),
                                        if (!Platform.isAndroid &&
                                            diag.logFilePath != null)
                                          OutlinedButton.icon(
                                            style: OutlinedButton.styleFrom(
                                              tapTargetSize:
                                                  MaterialTapTargetSize
                                                      .shrinkWrap,
                                              minimumSize: const Size(0, 38),
                                              padding:
                                                  const EdgeInsets.symmetric(
                                                horizontal: 12,
                                              ),
                                            ),
                                            onPressed: () =>
                                                controller.openLogsDirectory(),
                                            icon: const Icon(
                                              Icons.folder_open_rounded,
                                              size: 16,
                                            ),
                                            label: Text(
                                              s.t('日志目录', 'Log Folder'),
                                            ),
                                          ),
                                        copyLogsBtn,
                                        exportLogsBtn,
                                      ],
                                    ),
                            ),
                            if (isNarrowLog) ...[
                              const SizedBox(height: 10),
                              Row(
                                children: [
                                  Expanded(child: copyLogsBtn),
                                  const SizedBox(width: 8),
                                  Expanded(child: exportLogsBtn),
                                ],
                              ),
                            ],
                            const SizedBox(height: 10),
                            if (isNarrowLog)
                              Row(
                                children: [
                                  Expanded(
                                    child: SingleChildScrollView(
                                      scrollDirection: Axis.horizontal,
                                      child: filterChips,
                                    ),
                                  ),
                                  const SizedBox(width: 4),
                                  IconButton(
                                    tooltip: s.t('清空日志', 'Clear Logs'),
                                    visualDensity: VisualDensity.compact,
                                    onPressed: allLogs.isEmpty
                                        ? null
                                        : () => controller.clearLogs(),
                                    icon: Icon(
                                      Icons.delete_outline_rounded,
                                      size: 19,
                                      color: cs.onSurfaceVariant,
                                    ),
                                  ),
                                ],
                              )
                            else
                              SizedBox(
                                width: double.infinity,
                                child: Wrap(
                                  spacing: 8,
                                  runSpacing: 6,
                                  alignment: WrapAlignment.spaceBetween,
                                  crossAxisAlignment: WrapCrossAlignment.center,
                                  children: [
                                    filterChips,
                                    TextButton.icon(
                                      style: TextButton.styleFrom(
                                        visualDensity: VisualDensity.compact,
                                        foregroundColor: cs.onSurfaceVariant,
                                        padding: const EdgeInsets.symmetric(
                                          horizontal: 10,
                                          vertical: 4,
                                        ),
                                      ),
                                      onPressed: allLogs.isEmpty
                                          ? null
                                          : () => controller.clearLogs(),
                                      icon: const Icon(
                                        Icons.delete_outline_rounded,
                                        size: 16,
                                      ),
                                      label: Text(s.t('清空日志', 'Clear')),
                                    ),
                                  ],
                                ),
                              ),
                        const SizedBox(height: 10),
                        Container(
                          height: 210,
                          width: double.infinity,
                          padding: const EdgeInsets.fromLTRB(12, 12, 6, 12),
                          decoration: BoxDecoration(
                            color: cs.surfaceContainerLow,
                            borderRadius: BorderRadius.circular(12),
                          ),
                          child: filteredLogs.isEmpty
                              ? Center(
                                  child: Text(
                                    _logFilter == _LogFilterMode.errors
                                        ? s.t(
                                            '当前无错误或警告记录',
                                            'No errors or warnings recorded',
                                          )
                                        : s.t('暂无日志输出', 'No log entries yet'),
                                    style: tt.bodySmall
                                        ?.copyWith(color: cs.onSurfaceVariant),
                                  ),
                                )
                              : RepaintBoundary(
                                  child: SingleChildScrollView(
                                    padding: const EdgeInsets.only(right: 10),
                                    reverse: true,
                                    child: SelectionArea(
                                      child: Column(
                                        crossAxisAlignment:
                                            CrossAxisAlignment.stretch,
                                        children: filteredLogs.map((log) {
                                          final ts = AppController.formatLogTime(
                                            log.timestamp,
                                          );
                                          final repeatTag = log.repeatCount > 1
                                              ? '  (×${log.repeatCount})'
                                              : '';
                                          final Color lineColor =
                                              switch (log.level) {
                                            'error' => cs.error,
                                            'warn' => cs.tertiary,
                                            'ok' => cs.primary,
                                            _ => cs.onSurface,
                                          };
                                          return Padding(
                                            padding:
                                                const EdgeInsets.only(bottom: 4),
                                            child: Text(
                                              '$ts [${log.level.toUpperCase()}][${log.source}] ${log.message}$repeatTag',
                                              style: TextStyle(
                                                fontFamily:
                                                    kLanLinkMonoFontFamily,
                                                fontFamilyFallback:
                                                    kLanLinkMonoFontFallback,
                                                fontSize: 12,
                                                height: 1.45,
                                                color: lineColor,
                                              ),
                                            ),
                                          );
                                        }).toList(),
                                      ),
                                    ),
                                  ),
                                ),
                        ),
                          ],
                        );
                      },
                    ),
                  );
                },
              ),
              const SizedBox(height: 14),

              // 5b. Encrypted Backup & Cross-Device Migration
              _buildBackupCard(context, subIndent),
              const SizedBox(height: 14),

              // 6. About LanLink
              _buildAboutCard(context, snap),
            ],
          ),
        ),
      ),
        );
      },
    );
  }

  Widget _buildBackupCard(BuildContext context, double subIndent) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;

    return CommonCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          CardHeader(
            icon: Icons.enhanced_encryption_outlined,
            title: s.t('配置备份与跨设备迁移', 'Encrypted Backup & Migration'),
            trailing: Wrap(
              spacing: 8,
              runSpacing: 6,
              children: [
                OutlinedButton.icon(
                  style: OutlinedButton.styleFrom(
                    tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                    minimumSize: const Size(0, 38),
                    padding: const EdgeInsets.symmetric(horizontal: 14),
                  ),
                  onPressed: !c.coreConnected
                      ? null
                      : () => showBackupImportDialog(context, c),
                  icon: const Icon(Icons.restore_rounded, size: 17),
                  label: Text(s.t('导入恢复', 'Import')),
                ),
                FilledButton.tonalIcon(
                  style: FilledButton.styleFrom(
                    tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                    minimumSize: const Size(0, 38),
                    padding: const EdgeInsets.symmetric(horizontal: 14),
                  ),
                  onPressed: !c.coreConnected
                      ? null
                      : () => showBackupExportDialog(context, c),
                  icon: const Icon(Icons.lock_outline_rounded, size: 17),
                  label: Text(s.t('导出加密备份', 'Export Backup')),
                ),
              ],
            ),
          ),
          const SizedBox(height: 8),
          Padding(
            padding: EdgeInsets.only(left: subIndent, right: 2),
            child: Text(
              s.t(
                '用口令加密导出房间、节点与规则，便于跨设备迁移。',
                'Encrypt rooms, secrets, custom relays, and port rules with a passphrase for cross-device migration.',
              ),
              style: tt.bodySmall?.copyWith(
                fontSize: 12.5,
                color: cs.onSurfaceVariant,
                height: 1.4,
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildAboutCard(BuildContext context, AppSnapshot snap) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;

    return CommonCard(
      child: LayoutBuilder(
        builder: (ctx, aboutBox) {
          final isNarrow = aboutBox.maxWidth < 460;
          final compactStyle = OutlinedButton.styleFrom(
            visualDensity: VisualDensity.compact,
            padding: isNarrow
                ? const EdgeInsets.symmetric(horizontal: 8, vertical: 8)
                : null,
          );
          final githubBtn = OutlinedButton.icon(
            style: compactStyle,
            onPressed: () =>
                c.openExternalUrl('https://github.com/x1BF52/LanLink'),
            icon: const Icon(Icons.code_rounded, size: 15),
            label: Text(
              isNarrow ? 'GitHub' : s.t('GitHub 项目主页', 'GitHub Repo'),
              maxLines: 1,
              softWrap: false,
              overflow: TextOverflow.ellipsis,
            ),
          );
          final releaseBtn = OutlinedButton.icon(
            style: compactStyle,
            onPressed: () => c.openExternalUrl(
              'https://github.com/x1BF52/LanLink/releases',
            ),
            icon: const Icon(Icons.new_releases_outlined, size: 15),
            label: Text(
              isNarrow ? s.t('版本页', 'Releases') : s.t('版本发布页', 'Releases'),
              maxLines: 1,
              softWrap: false,
              overflow: TextOverflow.ellipsis,
            ),
          );
          final easytierBtn = OutlinedButton.icon(
            style: compactStyle,
            onPressed: () =>
                c.openExternalUrl('https://github.com/EasyTier/EasyTier'),
            icon: const Icon(Icons.hub_outlined, size: 15),
            label: Text(
              isNarrow ? s.t('核心', 'Core') : s.t('EasyTier 引擎', 'EasyTier'),
              maxLines: 1,
              softWrap: false,
              overflow: TextOverflow.ellipsis,
            ),
          );

          return Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  const LanLinkLogo(size: 40),
                  const SizedBox(width: 12),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Wrap(
                          spacing: 8,
                          runSpacing: 4,
                          crossAxisAlignment: WrapCrossAlignment.center,
                          children: [
                            Text(
                              'LanLink',
                              style: tt.titleMedium?.copyWith(
                                fontWeight: FontWeight.w800,
                              ),
                            ),
                            TonalBadge(label: 'v${snap.coreVersion}'),
                            const TonalBadge(label: 'MIT'),
                          ],
                        ),
                        const SizedBox(height: 3),
                        Text(
                          isNarrow
                              ? s.t(
                                  '开源局域网联机工具\n基于 EasyTier',
                                  'Open-source LAN networking\nPowered by EasyTier',
                                )
                              : s.t(
                                  '开源局域网联机工具 · 基于 EasyTier',
                                  'Open-source LAN networking · Powered by EasyTier',
                                ),
                          style: tt.bodySmall?.copyWith(
                            color: cs.onSurfaceVariant,
                            height: 1.4,
                          ),
                        ),
                      ],
                    ),
                  ),
                ],
              ),
              const SizedBox(height: 12),
              if (isNarrow)
                Row(
                  children: [
                    Expanded(child: githubBtn),
                    const SizedBox(width: 6),
                    Expanded(child: releaseBtn),
                    const SizedBox(width: 6),
                    Expanded(child: easytierBtn),
                  ],
                )
              else
                Wrap(
                  spacing: 8,
                  runSpacing: 8,
                  children: [githubBtn, releaseBtn, easytierBtn],
                ),
            ],
          );
        },
      ),
    );
  }

  Widget _buildUpdateCard(
    BuildContext context,
    AppSnapshot snap, {
    double subIndent = 10.0,
  }) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final info = snap.updateInfo;
    final hasUpdate = info != null && info.hasUpdate;

    final isMobileCompact = Platform.isAndroid;
    final statusDesc = info == null
        ? s.t('当前版本 v${snap.coreVersion}', 'Current v${snap.coreVersion}')
        : hasUpdate
            ? (isMobileCompact
                ? s.t(
                    '发现新版本 v${info.latestVersion}',
                    'Update available: v${info.latestVersion}',
                  )
                : s.t(
                    '发现新版本 v${info.latestVersion} · 当前 v${info.currentVersion}',
                    'Update available: v${info.latestVersion} (current v${info.currentVersion})',
                  ))
            : s.t(
                '已是最新版本 v${info.currentVersion}',
                'Up to date: v${info.currentVersion}',
              );

    return CommonCard(
      selected: hasUpdate,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          CardHeader(
            icon: hasUpdate
                ? Icons.arrow_circle_up_rounded
                : Icons.verified_outlined,
            title: s.t('版本与更新', 'Version & Updates'),
            trailing: Wrap(
              spacing: 8,
              runSpacing: 6,
              children: [
                OutlinedButton.icon(
                  style: OutlinedButton.styleFrom(
                    tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                    minimumSize: const Size(0, 38),
                    padding: const EdgeInsets.symmetric(
                      horizontal: 14,
                      vertical: 0,
                    ),
                  ),
                  onPressed: (!c.coreConnected || c.checkingUpdate)
                      ? null
                      : () async {
                          try {
                            final latest = await c.checkUpdate();
                            if (!context.mounted) return;
                            if (latest.hasUpdate) {
                              await showUpdateDialog(
                                context,
                                c,
                                onExitForUpdate: widget.onExitForUpdate,
                              );
                            } else {
                              context.showToast(
                                s.t(
                                  '当前已是最新版本 v${latest.currentVersion}',
                                  'Already on latest v${latest.currentVersion}',
                                ),
                              );
                            }
                          } catch (e) {
                            if (context.mounted) {
                              context.showToast(e.toString());
                            }
                          }
                        },
                  icon: c.checkingUpdate
                      ? const SizedBox(
                          width: 15,
                          height: 15,
                          child: CircularProgressIndicator(strokeWidth: 2),
                        )
                      : const Icon(Icons.refresh_rounded, size: 17),
                  label: Text(
                    c.checkingUpdate
                        ? s.t('检查中...', 'Checking...')
                        : s.t('检查更新', 'Check Update'),
                    maxLines: 1,
                    softWrap: false,
                  ),
                ),
                if (info != null && info.hasUpdate)
                  FilledButton.icon(
                    style: FilledButton.styleFrom(
                      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                      minimumSize: const Size(0, 38),
                      padding: const EdgeInsets.symmetric(
                        horizontal: 14,
                        vertical: 0,
                      ),
                    ),
                    onPressed: () => showUpdateDialog(
                      context,
                      c,
                      onExitForUpdate: widget.onExitForUpdate,
                    ),
                    icon: const Icon(Icons.arrow_circle_up_rounded, size: 18),
                    label: Text(
                      s.t(
                        '立即升级 v${info.latestVersion}',
                        'Update v${info.latestVersion}',
                      ),
                      maxLines: 1,
                      softWrap: false,
                    ),
                  ),
              ],
            ),
          ),
          const SizedBox(height: 8),
          Padding(
            padding: EdgeInsets.only(left: subIndent, right: 2),
            child: Text(
              statusDesc,
              style: tt.bodySmall?.copyWith(
                fontSize: 12.5,
                height: 1.4,
                color: hasUpdate ? cs.primary : cs.onSurfaceVariant,
                fontWeight: hasUpdate ? FontWeight.w600 : FontWeight.w400,
              ),
            ),
          ),
        ],
      ),
    );
  }

  /// Balanced setting row: keeps title (+ optional subtitle) + control optically centered
  /// with uniform 38px minimum height and identical typography to `_buildSettingSwitchRow`.
  Widget _buildSettingControlRow(
    BuildContext context, {
    required String label,
    String? subtitle,
    required Widget control,
    double minInlineWidth = 340,
  }) {
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final labelStyle = tt.bodyMedium?.copyWith(
      fontSize: 14.5,
      height: 1.25,
      fontWeight: FontWeight.w600,
    );
    final subtitleStyle = tt.bodySmall?.copyWith(
      fontSize: 12.5,
      height: 1.4,
      color: cs.onSurfaceVariant,
    );
    final textBlock = Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(label, style: labelStyle),
        if (subtitle != null && subtitle.isNotEmpty) ...[
          const SizedBox(height: 3),
          Text(subtitle, style: subtitleStyle),
        ],
      ],
    );
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 10),
      child: LayoutBuilder(
        builder: (ctx, box) {
          if (box.maxWidth < minInlineWidth) {
            return Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                textBlock,
                const SizedBox(height: 8),
                Align(
                  alignment: Alignment.centerRight,
                  child: control,
                ),
              ],
            );
          }
          return ConstrainedBox(
            constraints: const BoxConstraints(minHeight: 38),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.center,
              children: [
                if (subtitle != null && subtitle.isNotEmpty) ...[
                  Expanded(child: textBlock),
                  const SizedBox(width: 16),
                  control,
                ] else ...[
                  Text(label, style: labelStyle),
                  const SizedBox(width: 12),
                  Expanded(
                    child: Row(
                      mainAxisAlignment: MainAxisAlignment.end,
                      crossAxisAlignment: CrossAxisAlignment.center,
                      children: [
                        Flexible(child: control),
                      ],
                    ),
                  ),
                ],
              ],
            ),
          );
        },
      ),
    );
  }

  /// Symmetrically centered two-line switch setting row aligned flush with `_buildSettingControlRow`.
  Widget _buildSettingSwitchRow(
    BuildContext context, {
    required String title,
    required String subtitle,
    required bool value,
    required ValueChanged<bool>? onChanged,
  }) {
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 3),
      child: Material(
        color: Colors.transparent,
        borderRadius: BorderRadius.circular(10),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: onChanged == null ? null : () => onChanged(!value),
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 9),
            child: Row(
            crossAxisAlignment: CrossAxisAlignment.center,
            children: [
              Expanded(
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      title,
                      style: tt.bodyMedium?.copyWith(
                        fontSize: 14.5,
                        height: 1.25,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                    const SizedBox(height: 3),
                    Text(
                      subtitle,
                      style: tt.bodySmall?.copyWith(
                        fontSize: 12.5,
                        height: 1.4,
                        color: cs.onSurfaceVariant,
                      ),
                    ),
                  ],
                ),
              ),
              const SizedBox(width: 16),
              Switch(
                materialTapTargetSize: MaterialTapTargetSize.shrinkWrap,
                value: value,
                onChanged: onChanged,
              ),
            ],
          ),
        ),
      ),
      ),
    );
  }

  Widget _diagRow(
    BuildContext context,
    String title,
    String value, {
    required bool ok,
    double indent = 10.0,
    Widget? titleBadge,
    Widget? trailing,
  }) {
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final titleStyle = tt.bodySmall?.copyWith(
      fontSize: 13,
      height: 1.3,
      fontWeight: FontWeight.w600,
    );
    final valueStyle = tt.bodySmall?.copyWith(
      fontSize: 13,
      height: 1.35,
      color: cs.onSurfaceVariant,
      fontFeatures: kTabularFigures,
    );
    return Padding(
      padding: EdgeInsets.fromLTRB(indent, 8, 2, 8),
      child: LayoutBuilder(
        builder: (ctx, box) {
          final isNarrow = box.maxWidth < 440;
          if (isNarrow) {
            return Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  children: [
                    Icon(
                      ok ? Icons.check_circle_rounded : Icons.info_outline_rounded,
                      size: 17,
                      color: ok ? cs.primary : cs.onSurfaceVariant,
                    ),
                    const SizedBox(width: 8),
                    Flexible(
                      child: Text(
                        title,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: titleStyle,
                      ),
                    ),
                    if (titleBadge != null) ...[
                      const SizedBox(width: 8),
                      titleBadge,
                    ],
                    if (trailing != null) ...[
                      const Spacer(),
                      const SizedBox(width: 6),
                      trailing,
                    ],
                  ],
                ),
                if (value.isNotEmpty)
                  Padding(
                    padding: const EdgeInsets.only(left: 25, top: 3),
                    child: Text(value, style: valueStyle),
                  ),
              ],
            );
          }
          return Row(
            children: [
              Icon(
                ok ? Icons.check_circle_rounded : Icons.info_outline_rounded,
                size: 17,
                color: ok ? cs.primary : cs.onSurfaceVariant,
              ),
              const SizedBox(width: 10),
              SizedBox(
                width: 162,
                child: Row(
                  children: [
                    Flexible(
                      child: Text(
                        title,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: titleStyle,
                      ),
                    ),
                    if (titleBadge != null) ...[
                      const SizedBox(width: 6),
                      titleBadge,
                    ],
                  ],
                ),
              ),
              Expanded(
                child: Text(value, style: valueStyle),
              ),
              if (trailing != null) ...[
                const SizedBox(width: 8),
                trailing,
              ],
            ],
          );
        },
      ),
    );
  }
}
