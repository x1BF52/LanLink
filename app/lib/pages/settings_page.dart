import 'dart:io';

import 'package:flutter/material.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';
import '../theme/md3_theme.dart';
import '../widgets/common_card.dart';

class SettingsPage extends StatelessWidget {
  const SettingsPage({super.key, required this.controller});

  final AppController controller;

  @override
  Widget build(BuildContext context) {
    final s = controller.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final snap = controller.snapshot;
    final settings = snap.settings;
    final diag = snap.diagnostics;

    return SingleChildScrollView(
      padding: const EdgeInsets.fromLTRB(14, 4, 14, 36),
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
                      title: s.t('Material Design 3 外观与语言', 'MD3 Appearance & Language'),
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
                            controller.updateSettings(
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
                            SegmentedButton<String>(
                              segments: [
                                ButtonSegment(
                                  value: 'system',
                                  icon: const Icon(Icons.brightness_auto_rounded, size: 17),
                                  label: Text(s.t('自动', 'Auto')),
                                ),
                                ButtonSegment(
                                  value: 'light',
                                  icon: const Icon(Icons.light_mode_outlined, size: 17),
                                  label: Text(s.t('浅色', 'Light')),
                                ),
                                ButtonSegment(
                                  value: 'dark',
                                  icon: const Icon(Icons.dark_mode_outlined, size: 17),
                                  label: Text(s.t('深色', 'Dark')),
                                ),
                              ],
                              selected: {settings.themeMode},
                              onSelectionChanged: (v) => controller.updateSettings(
                                settings.copyWith(themeMode: v.first),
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
                            SegmentedButton<String>(
                              segments: const [
                                ButtonSegment(value: 'zh', label: Text('简体中文')),
                                ButtonSegment(value: 'en', label: Text('English')),
                              ],
                              selected: {settings.language},
                              onSelectionChanged: (v) => controller.updateSettings(
                                settings.copyWith(language: v.first),
                              ),
                            ),
                          ],
                        ),
                      ],
                    ),
                  ],
                ),
              ),
              const SizedBox(height: 14),

              // 2. Engine Preferences
              CommonCard(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    CardHeader(
                      icon: Icons.tune_rounded,
                      title: s.t('联机引擎偏好', 'Engine Preferences'),
                    ),
                    const SizedBox(height: 8),
                    SwitchListTile(
                      contentPadding: EdgeInsets.zero,
                      value: settings.enableKcp,
                      onChanged: (v) => controller.updateSettings(
                        settings.copyWith(enableKcp: v),
                      ),
                      title: Text(
                        s.t('开启 KCP 弱网加速代理（推荐）', 'Enable KCP Low-Latency Proxy'),
                      ),
                      subtitle: Text(
                        s.t(
                          '在跨运营商丢包环境下自动加速 TCP 流量，减少文明 6、策略/沙盒游戏掉线与卡顿',
                          'Accelerates TCP over lossy networks to reduce game desyncs',
                        ),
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
                      title: s.t('网络与运行环境体检', 'Network & Environment Check'),
                      trailing: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          if (Platform.isWindows && !diag.isElevatedAdmin) ...[
                            OutlinedButton.icon(
                              style: OutlinedButton.styleFrom(
                                visualDensity: VisualDensity.compact,
                              ),
                              onPressed: () =>
                                  controller.elevateAndRestartWindows(),
                              icon: const Icon(Icons.shield_outlined, size: 16),
                              label: Text(s.t('管理员重启', 'Run as Admin')),
                            ),
                            const SizedBox(width: 8),
                          ],
                          FilledButton.tonalIcon(
                            style: FilledButton.styleFrom(
                              visualDensity: VisualDensity.compact,
                            ),
                            onPressed: controller.busy
                                ? null
                                : () => controller.runDiagnostics(),
                            icon: const Icon(Icons.refresh_rounded, size: 16),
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
                      s.t('管理员权限 (TUN 所需)', 'Administrator Rights'),
                      diag.isElevatedAdmin
                          ? s.t('已提权（支持虚拟局域网 TUN 与免权限双模式）', 'Elevated (TUN + No-TUN ready)')
                          : s.t('标准权限（免权限模式可直接用；TUN 请点上方管理员重启）', 'Standard (No-TUN ready)'),
                      ok: diag.isElevatedAdmin,
                    ),
                    const Divider(),
                    _diagRow(
                      context,
                      s.t('公网 IPv6 状态', 'Public IPv6'),
                      diag.hasPublicIpv6
                          ? '${s.t('可用', 'Available')} (${diag.localIpv6s.take(2).join(', ')})'
                          : s.t('未检测到公网 IPv6（将走 IPv4 打洞或公益/VPS 中继）', 'Not detected'),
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
                  ],
                ),
              ),
              const SizedBox(height: 14),

              // 4. Live Core Logs
              CommonCard(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    CardHeader(
                      icon: Icons.receipt_long_outlined,
                      title: s.t('实时引擎日志', 'Live Core Logs'),
                      trailing: TonalBadge(label: 'Core v${snap.coreVersion}'),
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
            ],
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
  }) {
    final cs = Theme.of(context).colorScheme;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 7),
      child: Row(
        children: [
          Icon(
            ok ? Icons.check_circle_rounded : Icons.info_outline_rounded,
            size: 17,
            color: ok ? cs.primary : cs.onSurfaceVariant,
          ),
          const SizedBox(width: 10),
          SizedBox(
            width: 175,
            child: Text(
              title,
              style: Theme.of(context)
                  .textTheme
                  .bodySmall
                  ?.copyWith(fontWeight: FontWeight.w600),
            ),
          ),
          Expanded(
            child: Text(
              value,
              style: Theme.of(context).textTheme.bodySmall?.copyWith(
                    color: cs.onSurfaceVariant,
                    fontFeatures: kTabularFigures,
                  ),
            ),
          ),
        ],
      ),
    );
  }
}
