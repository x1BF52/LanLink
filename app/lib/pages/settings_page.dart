import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../models/app_models.dart';
import '../services/desktop_window_service.dart';
import '../state/app_controller.dart';
import '../theme/md3_theme.dart';
import '../utils/ui_helpers.dart';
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

class _SettingsPageState extends State<SettingsPage> {
  late final TextEditingController _nicknameCtrl;
  late final TextEditingController _feedUrlCtrl;
  late final FocusNode _nickFocus;
  late final FocusNode _feedFocus;
  String _syncedNickname = '';
  String _syncedFeedValue = '';
  bool _fixingFirewall = false;

  @override
  void initState() {
    super.initState();
    _syncedNickname = widget.controller.settings.nickname;
    _syncedFeedValue = widget.controller.settings.relayFeedUrl;
    _nicknameCtrl = TextEditingController(text: _syncedNickname);
    _feedUrlCtrl = TextEditingController(text: _syncedFeedValue);
    _nickFocus = FocusNode();
    _feedFocus = FocusNode();
  }

  Future<void> _applySettings(UserSettings next) async {
    try {
      await widget.controller.updateSettings(next);
    } catch (e) {
      if (mounted) context.showToast(e.toString());
    }
  }

  @override
  void dispose() {
    _nicknameCtrl.dispose();
    _feedUrlCtrl.dispose();
    _nickFocus.dispose();
    _feedFocus.dispose();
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

    if (settings.nickname != _syncedNickname && !_nickFocus.hasFocus) {
      _syncedNickname = settings.nickname;
      _nicknameCtrl.text = _syncedNickname;
    }
    if (settings.relayFeedUrl != _syncedFeedValue && !_feedFocus.hasFocus) {
      _syncedFeedValue = settings.relayFeedUrl;
      _feedUrlCtrl.text = _syncedFeedValue;
    }

    return SingleChildScrollView(
      padding: const EdgeInsets.fromLTRB(18, 6, 18, 40),
      child: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 1020),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              // 1. MD3 Appearance & Dynamic Seed Color
              CommonCard(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    CardHeader(
                      icon: Icons.palette_outlined,
                      title: s.t('外观与语言 (Material Design 3)', 'Appearance & Language'),
                    ),
                    const SizedBox(height: 16),
                    Text(
                      s.t('主题种子色 (Material You)', 'Theme Seed Color'),
                      style: tt.labelLarge,
                    ),
                    const SizedBox(height: 10),
                    Wrap(
                      spacing: 8,
                      runSpacing: 8,
                      children: kSeedColorPresets.map((preset) {
                        final selected = settings.seedColorHex.toUpperCase() ==
                            preset.hex.toUpperCase();
                        return ChoiceChip(
                          selected: selected,
                          avatar: CircleAvatar(
                            backgroundColor: preset.color,
                            radius: 8,
                          ),
                          label: Text(s.isZh ? preset.nameZh : preset.nameEn),
                          onSelected: (_) {
                            _applySettings(
                              settings.copyWith(seedColorHex: preset.hex),
                            );
                          },
                        );
                      }).toList(),
                    ),
                    const SizedBox(height: 18),
                    Wrap(
                      spacing: 20,
                      runSpacing: 14,
                      children: [
                        Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              s.t('明暗主题', 'Theme Mode'),
                              style: tt.labelLarge,
                            ),
                            const SizedBox(height: 8),
                            SingleChildScrollView(
                              scrollDirection: Axis.horizontal,
                              child: SegmentedButton<String>(
                                showSelectedIcon: false,
                                segments: [
                                  ButtonSegment(
                                    value: 'system',
                                    icon: const Icon(
                                      Icons.brightness_auto_rounded,
                                      size: 16,
                                    ),
                                    label: Text(s.t('自动', 'Auto')),
                                  ),
                                  ButtonSegment(
                                    value: 'light',
                                    icon: const Icon(
                                      Icons.light_mode_outlined,
                                      size: 16,
                                    ),
                                    label: Text(s.t('浅色', 'Light')),
                                  ),
                                  ButtonSegment(
                                    value: 'dark',
                                    icon: const Icon(
                                      Icons.dark_mode_outlined,
                                      size: 16,
                                    ),
                                    label: Text(s.t('深色', 'Dark')),
                                  ),
                                ],
                                selected: {settings.themeMode},
                                onSelectionChanged: (v) => _applySettings(
                                  settings.copyWith(themeMode: v.first),
                                ),
                              ),
                            ),
                          ],
                        ),
                        Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              s.t('界面语言', 'Language'),
                              style: tt.labelLarge,
                            ),
                            const SizedBox(height: 8),
                            SingleChildScrollView(
                              scrollDirection: Axis.horizontal,
                              child: SegmentedButton<String>(
                                showSelectedIcon: false,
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
                          ],
                        ),
                        Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              s.t('界面缩放', 'UI Scale'),
                              style: tt.labelLarge,
                            ),
                            const SizedBox(height: 8),
                            Wrap(
                              spacing: 8,
                              runSpacing: 8,
                              crossAxisAlignment: WrapCrossAlignment.center,
                              children: [
                                SingleChildScrollView(
                                  scrollDirection: Axis.horizontal,
                                  child: SegmentedButton<double>(
                                    showSelectedIcon: false,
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
                                if (Platform.isWindows)
                                  OutlinedButton.icon(
                                    style: OutlinedButton.styleFrom(
                                      visualDensity: VisualDensity.compact,
                                    ),
                                    onPressed: () async {
                                      final sz = await DesktopWindowService
                                          .instance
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
                                      size: 16,
                                    ),
                                    label: Text(
                                      s.t('重置窗口大小', 'Reset Window'),
                                    ),
                                  ),
                              ],
                            ),
                          ],
                        ),
                      ],
                    ),
                  ],
                ),
              ),
              const SizedBox(height: 14),

              // 2. Profile, Engine & Node Feed Preferences
              CommonCard(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    CardHeader(
                      icon: Icons.tune_rounded,
                      title: s.t('联机昵称与引擎偏好', 'Nickname & Engine'),
                    ),
                    const SizedBox(height: 12),
                    Row(
                      children: [
                        Expanded(
                          child: TextField(
                            controller: _nicknameCtrl,
                            focusNode: _nickFocus,
                            maxLength: 24,
                            decoration: InputDecoration(
                              labelText: s.t(
                                '房间内显示的联机昵称（好友看到的名称）',
                                'Display Nickname in Rooms',
                              ),
                              hintText: s.t('例如：小明 / 老王', 'e.g. Alex'),
                              prefixIcon: const Icon(
                                Icons.badge_outlined,
                                size: 18,
                              ),
                              counterText: '',
                            ),
                          ),
                        ),
                        const SizedBox(width: 8),
                        IconButton.filledTonal(
                          tooltip: s.t('随机昵称', 'Random'),
                          onPressed: () {
                            _nicknameCtrl.text =
                                pickRandomFriendlyNickname(s.isZh);
                          },
                          icon: const Icon(Icons.casino_outlined, size: 18),
                        ),
                        const SizedBox(width: 8),
                        FilledButton.tonal(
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
                                                '昵称已保存为「$name」（下次重连生效）',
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
                    const SizedBox(height: 10),
                    const Divider(),
                    const SizedBox(height: 4),
                    SwitchListTile(
                      shape: RoundedRectangleBorder(
                        borderRadius: BorderRadius.circular(12),
                      ),
                      contentPadding: const EdgeInsets.symmetric(
                        horizontal: 10,
                        vertical: 2,
                      ),
                      value: settings.enableKcp,
                      onChanged: (v) => _applySettings(
                        settings.copyWith(enableKcp: v),
                      ),
                      title: Text(
                        s.t('KCP 弱网加速（推荐）', 'KCP Low-Latency Proxy'),
                      ),
                      subtitle: Text(
                        s.t(
                          '跨运营商丢包时自动加速 TCP，减少掉线卡顿',
                          'Accelerates TCP over lossy links',
                        ),
                      ),
                    ),
                    if (Platform.isWindows) ...[
                      const Divider(),
                      SwitchListTile(
                        shape: RoundedRectangleBorder(
                          borderRadius: BorderRadius.circular(12),
                        ),
                        contentPadding: const EdgeInsets.symmetric(
                          horizontal: 10,
                          vertical: 2,
                        ),
                        value: settings.closeToTray,
                        onChanged: (v) => _applySettings(
                          settings.copyWith(closeToTray: v),
                        ),
                        title: Text(
                          s.t(
                            '联机中关闭窗口最小化到托盘',
                            'Minimize to tray while connected',
                          ),
                        ),
                        subtitle: Text(
                          s.t(
                            '联机时点 × 后台不断线，未联机直接彻底退出',
                            'Stays connected in tray; idle close exits cleanly',
                          ),
                        ),
                      ),
                    ],
                    const Divider(),
                    const SizedBox(height: 12),
                    Row(
                      children: [
                        Expanded(
                          child: TextField(
                            controller: _feedUrlCtrl,
                            focusNode: _feedFocus,
                            decoration: InputDecoration(
                              labelText: s.t(
                                '自定义公共节点订阅源 URL（可选，留空使用内置社区源）',
                                'Custom Node Feed URL (Optional)',
                              ),
                              hintText: 'https://your-api.example.com/nodes.json',
                              prefixIcon:
                                  const Icon(Icons.rss_feed_rounded, size: 18),
                            ),
                          ),
                        ),
                        const SizedBox(width: 10),
                        FilledButton.tonal(
                          onPressed: !controller.coreConnected
                              ? null
                              : () async {
                                  final url = _feedUrlCtrl.text.trim();
                                  try {
                                    await controller.updateSettings(
                                      settings.copyWith(relayFeedUrl: url),
                                    );
                                    _syncedFeedValue = url;
                                    if (context.mounted) {
                                      context.showToast(
                                        url.isEmpty
                                            ? s.t('已恢复内置社区节点源', 'Reset to built-in feed')
                                            : s.t('已保存自定义节点订阅源', 'Saved custom node feed'),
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
                  ],
                ),
              ),
              const SizedBox(height: 14),

              // 3. Network & Environment Diagnostics
              CommonCard(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    CardHeader(
                      icon: Icons.health_and_safety_outlined,
                      title: s.t('网络与运行环境体检', 'Network & Environment Check'),
                      trailing: Wrap(
                        spacing: 8,
                        runSpacing: 6,
                        crossAxisAlignment: WrapCrossAlignment.center,
                        children: [
                          if (Platform.isWindows && !diag.isElevatedAdmin)
                            OutlinedButton.icon(
                              onPressed: controller.busy
                                  ? null
                                  : () =>
                                      controller.elevateCoreInPlaceWindows(),
                              icon: const Icon(Icons.shield_outlined, size: 17),
                              label: Text(s.t('授权 TUN 权限', 'Authorize TUN')),
                            ),
                          if (Platform.isWindows && diag.isElevatedAdmin)
                            OutlinedButton.icon(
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
                              label: Text(s.t('一键修复防火墙', 'Fix Firewall')),
                            ),
                          FilledButton.tonalIcon(
                            onPressed: controller.busy
                                ? null
                                : () => controller.runDiagnostics(),
                            icon: const Icon(Icons.refresh_rounded, size: 17),
                            label: Text(s.t('重新体检', 'Run Check')),
                          ),
                        ],
                      ),
                    ),
                    const SizedBox(height: 10),
                    _diagRow(
                      context,
                      s.t('EasyTier 核心文件', 'EasyTier Binary'),
                      diag.easytierFound
                          ? (diag.easytierPath ?? 'OK')
                          : s.t('未找到 easytier-core.exe', 'Missing easytier-core'),
                      ok: diag.easytierFound,
                    ),
                    const Divider(),
                    _diagRow(
                      context,
                      s.t('TUN 授权状态', 'TUN Authorization'),
                      diag.isElevatedAdmin
                          ? s.t('已授权（支持 TUN 虚拟网卡与免权限双模式）', 'Authorized (TUN + No-TUN ready)')
                          : s.t('标准权限（在联机页点 TUN 开关可一键授权）', 'Standard (toggle TUN to authorize)'),
                      ok: diag.isElevatedAdmin,
                    ),
                    const Divider(),
                    _diagRow(
                      context,
                      s.t('公网 IPv6 状态', 'Public IPv6'),
                      diag.hasPublicIpv6
                          ? '${s.t('可用', 'Available')} (${diag.localIpv6s.take(2).join(', ')})'
                          : s.t('未检测到公网 IPv6（将走 IPv4 打洞或节点中继）', 'Not detected'),
                      ok: diag.hasPublicIpv6,
                    ),
                    const Divider(),
                    _diagRow(
                      context,
                      s.t('STUN 公网地址 / NAT', 'STUN Public / NAT'),
                      diag.stunPublicAddr != null
                          ? '${diag.stunPublicAddr}  ·  ${diag.natHint}'
                          : (diag.natHint.isEmpty ? '-' : diag.natHint),
                      ok: diag.stunPublicAddr != null,
                    ),
                    const Divider(),
                    _diagRow(
                      context,
                      s.t('代理 TUN / 网段冲突检测', 'Proxy TUN & Subnets'),
                      diag.proxyTunDetected
                          ? s.t(
                              '检测到代理 TUN（规则模式下通常可直接联机，无需改订阅文件；若持续中继可点右侧看建议）',
                              'Proxy TUN detected (usually works in Rule mode without editing subscription YAML)',
                            )
                          : diag.occupiedSubnets.contains('10.144.144.0/24')
                              ? s.t(
                                  '10.144.144.0/24 已被占用，开房时将自动避让至空闲网段',
                                  '10.144.144.0/24 in use — will auto-avoid on start',
                                )
                              : s.t(
                                  '未检测到代理 TUN 或网段冲突（共 ${diag.occupiedSubnets.length} 个本地网段）',
                                  'No proxy TUN or subnet conflicts detected',
                                ),
                      ok: !diag.proxyTunDetected,
                      trailing: diag.proxyTunDetected
                          ? TextButton.icon(
                              style: TextButton.styleFrom(
                                visualDensity: VisualDensity.compact,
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
                ),
              ),
              const SizedBox(height: 14),

              // 4. Software Update (Domestic Mirror Accelerated)
              _buildUpdateCard(context, snap),
              const SizedBox(height: 14),

              // 5. Live Core Logs with 1-click Copy Sanitized Diagnostics
              CommonCard(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    CardHeader(
                      icon: Icons.receipt_long_outlined,
                      title: s.t('实时引擎日志', 'Live Core Logs'),
                      trailing: Wrap(
                        spacing: 8,
                        runSpacing: 6,
                        crossAxisAlignment: WrapCrossAlignment.center,
                        children: [
                          TonalBadge(label: 'Core v${snap.coreVersion}'),
                          if (diag.logFilePath != null)
                            OutlinedButton.icon(
                              onPressed: () => controller.openLogsDirectory(),
                              icon: const Icon(
                                Icons.folder_open_rounded,
                                size: 16,
                              ),
                              label: Text(s.t('日志目录', 'Log Folder')),
                            ),
                          OutlinedButton.icon(
                            onPressed: () async {
                              final report =
                                  controller.buildSanitizedDiagnosticLog();
                              await Clipboard.setData(
                                ClipboardData(text: report),
                              );
                              if (context.mounted) {
                                context.showToast(
                                  s.t('已复制脱敏诊断日志', 'Sanitized logs copied'),
                                );
                              }
                            },
                            icon: const Icon(Icons.copy_rounded, size: 16),
                            label: Text(s.t('复制日志', 'Copy Logs')),
                          ),
                        ],
                      ),
                    ),
                    const SizedBox(height: 10),
                    Container(
                      height: 210,
                      width: double.infinity,
                      padding: const EdgeInsets.all(12),
                      decoration: BoxDecoration(
                        color: cs.surfaceContainerLow,
                        borderRadius: BorderRadius.circular(12),
                      ),
                      child: controller.logs.isEmpty
                          ? Center(
                              child: Text(
                                s.t('暂无日志输出', 'No log entries yet'),
                                style: tt.bodySmall
                                    ?.copyWith(color: cs.onSurfaceVariant),
                              ),
                            )
                          : ListView.builder(
                              reverse: true,
                              itemCount: controller.logs.length,
                              itemBuilder: (ctx, idx) {
                                final LogEntry log = controller
                                    .logs[controller.logs.length - 1 - idx];
                                return Padding(
                                  padding: const EdgeInsets.only(bottom: 4),
                                  child: SelectableText(
                                    '[${log.level.toUpperCase()}][${log.source}] ${log.message}',
                                    style: TextStyle(
                                      fontFamily: 'monospace',
                                      fontSize: 12,
                                      color: log.level == 'error'
                                          ? cs.error
                                          : cs.onSurface,
                                    ),
                                  ),
                                );
                              },
                            ),
                    ),
                  ],
                ),
              ),
              const SizedBox(height: 14),

              // 6. About LanLink
              _buildAboutCard(context, snap),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildAboutCard(BuildContext context, AppSnapshot snap) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;

    return CommonCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Container(
                width: 40,
                height: 40,
                decoration: BoxDecoration(
                  color: cs.primaryContainer,
                  borderRadius: BorderRadius.circular(12),
                ),
                child: Icon(
                  Icons.lan_rounded,
                  size: 22,
                  color: cs.onPrimaryContainer,
                ),
              ),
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
                    const SizedBox(height: 2),
                    Text(
                      s.t(
                        '开源免费的通用局域网游戏联机工具 · 基于 EasyTier 引擎',
                        'Open-source universal LAN multiplayer tool powered by EasyTier',
                      ),
                      style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                    ),
                  ],
                ),
              ),
            ],
          ),
          const SizedBox(height: 12),
          Wrap(
            spacing: 8,
            runSpacing: 8,
            children: [
              OutlinedButton.icon(
                style: OutlinedButton.styleFrom(
                  visualDensity: VisualDensity.compact,
                ),
                onPressed: () =>
                    c.openExternalUrl('https://github.com/x1BF52/LanLink'),
                icon: const Icon(Icons.code_rounded, size: 16),
                label: Text(s.t('GitHub 项目主页', 'GitHub Repo')),
              ),
              OutlinedButton.icon(
                style: OutlinedButton.styleFrom(
                  visualDensity: VisualDensity.compact,
                ),
                onPressed: () => c.openExternalUrl(
                  'https://github.com/x1BF52/LanLink/releases',
                ),
                icon: const Icon(Icons.new_releases_outlined, size: 16),
                label: Text(s.t('版本发布页', 'Releases')),
              ),
              OutlinedButton.icon(
                style: OutlinedButton.styleFrom(
                  visualDensity: VisualDensity.compact,
                ),
                onPressed: () =>
                    c.openExternalUrl('https://github.com/EasyTier/EasyTier'),
                icon: const Icon(Icons.hub_outlined, size: 16),
                label: Text(s.t('EasyTier 引擎', 'EasyTier')),
              ),
            ],
          ),
        ],
      ),
    );
  }

  Widget _buildUpdateCard(BuildContext context, AppSnapshot snap) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final info = snap.updateInfo;
    final hasUpdate = info != null && info.hasUpdate;

    final statusDesc = info == null
        ? s.t(
            '当前版本 v${snap.coreVersion}（支持国内加速镜像一键更新，无需梯子）',
            'Current v${snap.coreVersion} (supports 1-click mirror-accelerated updates)',
          )
        : hasUpdate
            ? s.t(
                '发现新版本 v${info.latestVersion}（当前 v${info.currentVersion}，检测源：${info.checkedVia}）',
                'Update available: v${info.latestVersion} (current v${info.currentVersion}, via ${info.checkedVia})',
              )
            : s.t(
                '已是最新版本 v${info.currentVersion}（检测源：${info.checkedVia}）',
                'Up to date: v${info.currentVersion} (via ${info.checkedVia})',
              );

    return CommonCard(
      selected: hasUpdate,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          CardHeader(
            icon: hasUpdate
                ? Icons.system_update_alt_rounded
                : Icons.verified_outlined,
            title: s.t('软件更新与版本', 'App Updates'),
            trailing: Wrap(
              spacing: 8,
              runSpacing: 6,
              children: [
                OutlinedButton.icon(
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
                          width: 14,
                          height: 14,
                          child: CircularProgressIndicator(strokeWidth: 2),
                        )
                      : const Icon(Icons.refresh_rounded, size: 16),
                  label: Text(
                    c.checkingUpdate
                        ? s.t('检查中...', 'Checking...')
                        : s.t('检查更新', 'Check Update'),
                  ),
                ),
                if (info != null && info.hasUpdate)
                  FilledButton.icon(
                    onPressed: () => showUpdateDialog(
                      context,
                      c,
                      onExitForUpdate: widget.onExitForUpdate,
                    ),
                    icon: const Icon(Icons.download_rounded, size: 17),
                    label: Text(
                      s.t(
                        '一键加速更新 v${info.latestVersion}',
                        'Update to v${info.latestVersion}',
                      ),
                    ),
                  ),
              ],
            ),
          ),
          const SizedBox(height: 8),
          Text(
            statusDesc,
            style: tt.bodySmall?.copyWith(
              color: hasUpdate ? cs.primary : cs.onSurfaceVariant,
              fontWeight: hasUpdate ? FontWeight.w600 : FontWeight.w400,
            ),
          ),
        ],
      ),
    );
  }

  Widget _diagRow(
    BuildContext context,
    String title,
    String value, {
    required bool ok,
    Widget? trailing,
  }) {
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 7),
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
                    Expanded(
                      child: Text(
                        title,
                        style: tt.bodySmall?.copyWith(fontWeight: FontWeight.w600),
                      ),
                    ),
                    if (trailing != null) ...[
                      const SizedBox(width: 6),
                      trailing,
                    ],
                  ],
                ),
                Padding(
                  padding: const EdgeInsets.only(left: 25, top: 3),
                  child: Text(
                    value,
                    style: tt.bodySmall?.copyWith(
                      color: cs.onSurfaceVariant,
                      fontFeatures: kTabularFigures,
                    ),
                  ),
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
                width: 155,
                child: Text(
                  title,
                  style: tt.bodySmall?.copyWith(fontWeight: FontWeight.w600),
                ),
              ),
              Expanded(
                child: Text(
                  value,
                  style: tt.bodySmall?.copyWith(
                    color: cs.onSurfaceVariant,
                    fontFeatures: kTabularFigures,
                  ),
                ),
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
