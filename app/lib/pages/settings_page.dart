import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../models/app_models.dart';
import '../services/desktop_window_service.dart';
import '../state/app_controller.dart';
import '../theme/md3_theme.dart';
import '../utils/ui_helpers.dart';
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
  late final TextEditingController _feedUrlCtrl;
  late final FocusNode _nickFocus;
  late final FocusNode _feedFocus;
  String _syncedNickname = '';
  String _syncedFeedValue = '';
  bool _fixingFirewall = false;
  bool _exportingLog = false;
  _LogFilterMode _logFilter = _LogFilterMode.all;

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
                        const SizedBox(height: 14),
                        Padding(
                          padding: EdgeInsets.only(left: subIndent, right: 2),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            s.t('主题色', 'Theme Color'),
                            style: tt.bodyMedium?.copyWith(
                              fontSize: 15.5,
                              fontWeight: FontWeight.w600,
                            ),
                          ),
                          const SizedBox(height: 10),
                          LayoutBuilder(
                            builder: (ctx, chipBox) {
                              final isNarrowChips = chipBox.maxWidth < 460;
                              Widget buildPresetChip(
                                SeedColorPreset preset, {
                                bool expanded = false,
                              }) {
                                final selected =
                                    settings.seedColorHex.toUpperCase() ==
                                        preset.hex.toUpperCase();
                                final chip = ChoiceChip(
                                  selected: selected,
                                  showCheckmark: false,
                                  visualDensity: isNarrowChips
                                      ? VisualDensity.compact
                                      : VisualDensity.standard,
                                  materialTapTargetSize:
                                      MaterialTapTargetSize.shrinkWrap,
                                  labelPadding: isNarrowChips
                                      ? const EdgeInsets.only(left: 2, right: 4)
                                      : null,
                                  padding: isNarrowChips
                                      ? const EdgeInsets.symmetric(
                                          horizontal: 6,
                                          vertical: 4,
                                        )
                                      : null,
                                  selectedColor: cs.secondaryContainer,
                                  side: selected
                                      ? BorderSide(
                                          color: cs.primary,
                                          width: 1.2,
                                        )
                                      : BorderSide(
                                          color: cs.outlineVariant
                                              .withValues(alpha: 0.7),
                                        ),
                                  avatar: CircleAvatar(
                                    backgroundColor: preset.color,
                                    radius: isNarrowChips ? 7 : 8,
                                  ),
                                  label: Text(
                                    s.isZh ? preset.nameZh : preset.nameEn,
                                    maxLines: 1,
                                    softWrap: false,
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(
                                      fontSize: isNarrowChips ? 13 : null,
                                      fontWeight: selected
                                          ? FontWeight.w700
                                          : FontWeight.w500,
                                      color: selected
                                          ? cs.onSecondaryContainer
                                          : cs.onSurface,
                                    ),
                                  ),
                                  onSelected: (_) {
                                    _applySettings(
                                      settings.copyWith(
                                        seedColorHex: preset.hex,
                                      ),
                                    );
                                  },
                                );
                                if (!expanded) return chip;
                                return SizedBox(
                                  width: double.infinity,
                                  child: chip,
                                );
                              }

                              if (isNarrowChips) {
                                final cols = chipBox.maxWidth < 310 ? 2 : 3;
                                final rows = <Widget>[];
                                for (var i = 0;
                                    i < kSeedColorPresets.length;
                                    i += cols) {
                                  if (i > 0) {
                                    rows.add(const SizedBox(height: 8));
                                  }
                                  final slice = kSeedColorPresets
                                      .skip(i)
                                      .take(cols)
                                      .toList();
                                  rows.add(
                                    Row(
                                      children: [
                                        for (var j = 0; j < cols; j++) ...[
                                          if (j > 0) const SizedBox(width: 8),
                                          Expanded(
                                            child: j < slice.length
                                                ? buildPresetChip(
                                                    slice[j],
                                                    expanded: true,
                                                  )
                                                : const SizedBox.shrink(),
                                          ),
                                        ],
                                      ],
                                    ),
                                  );
                                }
                                return Column(children: rows);
                              }

                              return Wrap(
                                spacing: 8,
                                runSpacing: 8,
                                children: kSeedColorPresets
                                    .map((p) => buildPresetChip(p))
                                    .toList(),
                              );
                            },
                          ),
                    const SizedBox(height: 14),
                    const Divider(),
                    const SizedBox(height: 4),
                    _buildSettingControlRow(
                      context,
                      label: s.t('明暗主题', 'Theme Mode'),
                      control: SingleChildScrollView(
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
                    ),
                    const Divider(),
                    _buildSettingControlRow(
                      context,
                      label: s.t('界面语言', 'Language'),
                      control: SingleChildScrollView(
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
                    ),
                    const Divider(),
                    _buildSettingControlRow(
                      context,
                      label: s.t('界面缩放', 'UI Scale'),
                      control: Wrap(
                        spacing: 8,
                        runSpacing: 8,
                        alignment: WrapAlignment.end,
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
                                minimumSize: const Size(0, 40),
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 14,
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
                                size: 16,
                              ),
                              label: Text(
                                s.t('重置窗口大小', 'Reset Window'),
                              ),
                            ),
                        ],
                      ),
                    ),
                        ],
                      ),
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
                      title: s.t('昵称与联机偏好', 'Profile & Network'),
                    ),
                    const SizedBox(height: 12),
                    Padding(
                      padding: EdgeInsets.only(left: subIndent, right: 2),
                      child: Column(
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
                              hintText: s.t('输入你在房间内显示的昵称', 'Enter your nickname'),
                              prefixIcon: const Icon(
                                Icons.badge_outlined,
                                size: 20,
                              ),
                              counterText: '',
                            ),
                          ),
                        ),
                        const SizedBox(width: 8),
                        IconButton.filledTonal(
                          tooltip: s.t('随机昵称', 'Random'),
                          onPressed: () {
                            _nicknameCtrl.text = pickRandomFriendlyNickname(
                              s.isZh,
                              avoid: _nicknameCtrl.text,
                            );
                          },
                          icon: const Icon(Icons.auto_awesome_outlined, size: 18),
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
                    const SizedBox(height: 12),
                    const Divider(),
                    const SizedBox(height: 4),
                    SwitchListTile(
                      shape: RoundedRectangleBorder(
                        borderRadius: BorderRadius.circular(12),
                      ),
                      contentPadding: const EdgeInsets.symmetric(
                        horizontal: 2,
                        vertical: 2,
                      ),
                      value: settings.enableKcp,
                      onChanged: (v) => _applySettings(
                        settings.copyWith(enableKcp: v),
                      ),
                      title: Text(
                        s.t('KCP 弱网加速（推荐）', 'KCP Low-Latency Proxy'),
                        style: tt.bodyMedium?.copyWith(
                          fontSize: 15.5,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                      subtitle: Text(
                        s.t(
                          '弱网或跨运营商丢包时自动加速，减少卡顿掉线',
                          'Accelerates TCP over lossy links',
                        ),
                        style: tt.bodySmall?.copyWith(
                          fontSize: 13,
                          color: cs.onSurfaceVariant,
                        ),
                      ),
                    ),
                    if (Platform.isWindows) ...[
                      const SizedBox(height: 4),
                      const Divider(),
                      const SizedBox(height: 4),
                      SwitchListTile(
                        shape: RoundedRectangleBorder(
                          borderRadius: BorderRadius.circular(12),
                        ),
                        contentPadding: const EdgeInsets.symmetric(
                          horizontal: 2,
                          vertical: 2,
                        ),
                        value: settings.closeToTray,
                        onChanged: (v) => _applySettings(
                          settings.copyWith(closeToTray: v),
                        ),
                        title: Text(
                          s.t(
                            '联机时关闭窗口缩至托盘',
                            'Minimize to tray while connected',
                          ),
                          style: tt.bodyMedium?.copyWith(
                            fontSize: 15.5,
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                        subtitle: Text(
                          s.t(
                            '联机中点 × 保持后台运行，未联机则直接退出',
                            'Stays connected in tray; idle close exits cleanly',
                          ),
                          style: tt.bodySmall?.copyWith(
                            fontSize: 13,
                            color: cs.onSurfaceVariant,
                          ),
                        ),
                      ),
                    ],
                    const SizedBox(height: 4),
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
                                '自定义节点订阅源',
                                'Custom Node Feed URL',
                              ),
                              hintText: s.t(
                                '留空使用内置社区节点',
                                'Leave blank for built-in nodes',
                              ),
                              prefixIcon:
                                  const Icon(Icons.rss_feed_rounded, size: 20),
                            ),
                          ),
                        ),
                        const SizedBox(width: 8),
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
                      title: s.t('网络与环境状态', 'Network & Environment'),
                      trailing: Wrap(
                        spacing: 8,
                        runSpacing: 6,
                        crossAxisAlignment: WrapCrossAlignment.center,
                        children: [
                          if (Platform.isWindows && !diag.isElevatedAdmin)
                            OutlinedButton.icon(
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
                                                    '未获取到管理员权限（已取消或被拦截）',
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
                            style: FilledButton.styleFrom(
                              visualDensity: VisualDensity.compact,
                              tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                              minimumSize: const Size(0, 34),
                            ),
                            onPressed: controller.busy
                                ? null
                                : () => controller.runDiagnostics(),
                            icon: const Icon(Icons.refresh_rounded, size: 16),
                            label: Text(
                              s.t('重新体检', 'Run Check'),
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
                            ? s.t('已授权（TUN 与免权限双模式可用）', 'Authorized (TUN + No-TUN ready)')
                            : s.t('标准权限（开启 TUN 时可一键授权）', 'Standard (toggle TUN to authorize)'),
                        ok: diag.isElevatedAdmin,
                        indent: subIndent,
                      ),
                    ],
                    const Divider(),
                    _diagRow(
                      context,
                      s.t('公网 IPv6', 'Public IPv6'),
                      diag.hasPublicIpv6
                          ? diag.localIpv6s.take(2).join('\n')
                          : s.t('未检测到（自动走 IPv4 联机）', 'Not detected (using IPv4)'),
                      ok: diag.hasPublicIpv6,
                      indent: subIndent,
                      titleBadge: diag.hasPublicIpv6
                          ? TonalBadge(
                              backgroundColor: cs.primaryContainer,
                              foregroundColor: cs.onPrimaryContainer,
                              label: s.t('可用', 'Available'),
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
                                '检测到代理 TUN（规则模式下通常可直接联机，若持续中继可看建议）',
                                'Proxy TUN detected (usually works in Rule mode)',
                              )
                            : diag.occupiedSubnets.contains('10.144.144.0/24')
                                ? s.t(
                                    '10.144.144.0/24 已被占用，开房时自动避让',
                                    '10.144.144.0/24 in use — will auto-avoid',
                                  )
                                : s.t(
                                    '未检测到代理 TUN 或网段冲突',
                                    'No proxy TUN or subnet conflicts detected',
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
                      visualDensity: VisualDensity.compact,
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
                      visualDensity: VisualDensity.compact,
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
                                              visualDensity:
                                                  VisualDensity.compact,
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
                    const SizedBox(height: 2),
                    Text(
                      s.t(
                        '开源免费的通用局域网联机工具 · 基于 EasyTier',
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
          LayoutBuilder(
            builder: (ctx, aboutBox) {
              final isNarrow = aboutBox.maxWidth < 460;
              final compactStyle = OutlinedButton.styleFrom(
                visualDensity: VisualDensity.compact,
                padding: isNarrow
                    ? const EdgeInsets.symmetric(horizontal: 10, vertical: 8)
                    : null,
              );
              final githubBtn = OutlinedButton.icon(
                style: compactStyle,
                onPressed: () =>
                    c.openExternalUrl('https://github.com/x1BF52/LanLink'),
                icon: const Icon(Icons.code_rounded, size: 15),
                label: Text(
                  isNarrow
                      ? 'GitHub'
                      : s.t('GitHub 项目主页', 'GitHub Repo'),
                  maxLines: 1,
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
                  isNarrow
                      ? s.t('版本页', 'Releases')
                      : s.t('版本发布页', 'Releases'),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              );
              final easytierBtn = OutlinedButton.icon(
                style: compactStyle,
                onPressed: () =>
                    c.openExternalUrl('https://github.com/EasyTier/EasyTier'),
                icon: const Icon(Icons.hub_outlined, size: 15),
                label: Text(
                  isNarrow
                      ? 'EasyTier'
                      : s.t('EasyTier 引擎', 'EasyTier'),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              );

              if (isNarrow) {
                return Row(
                  children: [
                    Expanded(child: githubBtn),
                    const SizedBox(width: 6),
                    Expanded(child: releaseBtn),
                    const SizedBox(width: 6),
                    Expanded(child: easytierBtn),
                  ],
                );
              }
              return Wrap(
                spacing: 8,
                runSpacing: 8,
                children: [githubBtn, releaseBtn, easytierBtn],
              );
            },
          ),
        ],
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

    final statusDesc = info == null
        ? s.t(
            '当前版本 v${snap.coreVersion}（支持国内加速镜像更新）',
            'Current v${snap.coreVersion} (mirror-accelerated updates)',
          )
        : hasUpdate
            ? s.t(
                '发现新版本 v${info.latestVersion}（当前 v${info.currentVersion}，源：${info.checkedVia}）',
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
                ? Icons.arrow_circle_up_rounded
                : Icons.verified_outlined,
            title: s.t('版本与更新', 'Version & Updates'),
            trailing: Wrap(
              spacing: 8,
              runSpacing: 6,
              children: [
                OutlinedButton.icon(
                  style: OutlinedButton.styleFrom(
                    visualDensity: VisualDensity.compact,
                    tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                    minimumSize: const Size(0, 34),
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
                          width: 14,
                          height: 14,
                          child: CircularProgressIndicator(strokeWidth: 2),
                        )
                      : const Icon(Icons.refresh_rounded, size: 16),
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
                      visualDensity: VisualDensity.compact,
                      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                      minimumSize: const Size(0, 34),
                    ),
                    onPressed: () => showUpdateDialog(
                      context,
                      c,
                      onExitForUpdate: widget.onExitForUpdate,
                    ),
                    icon: const Icon(Icons.arrow_circle_up_rounded, size: 17),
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
                color: hasUpdate ? cs.primary : cs.onSurfaceVariant,
                fontWeight: hasUpdate ? FontWeight.w600 : FontWeight.w400,
              ),
            ),
          ),
        ],
      ),
    );
  }

  /// Balanced desktop setting row: left label + right control on wide screens,
  /// cleanly stacked on narrow (< 460px) viewports so 320px/125%-scale never overflows.
  Widget _buildSettingControlRow(
    BuildContext context, {
    required String label,
    required Widget control,
  }) {
    final tt = Theme.of(context).textTheme;
    final labelStyle = tt.bodyMedium?.copyWith(
      fontSize: 15.5,
      fontWeight: FontWeight.w600,
    );
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 11),
      child: LayoutBuilder(
        builder: (ctx, box) {
          if (box.maxWidth < 460) {
            return Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(label, style: labelStyle),
                const SizedBox(height: 8),
                control,
              ],
            );
          }
          return Row(
            children: [
              Text(label, style: labelStyle),
              const SizedBox(width: 16),
              Expanded(
                child: Row(
                  mainAxisAlignment: MainAxisAlignment.end,
                  children: [
                    Flexible(child: control),
                  ],
                ),
              ),
            ],
          );
        },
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
    return Padding(
      padding: EdgeInsets.fromLTRB(indent, 7, 2, 7),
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
                        style: tt.bodySmall?.copyWith(fontWeight: FontWeight.w600),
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
                child: Row(
                  children: [
                    Flexible(
                      child: Text(
                        title,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: tt.bodySmall?.copyWith(fontWeight: FontWeight.w600),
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
