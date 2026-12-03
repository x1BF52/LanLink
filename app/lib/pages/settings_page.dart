import 'package:flutter/material.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';
import '../theme/md3_theme.dart';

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
      padding: const EdgeInsets.all(24),
      child: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 1040),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              // 1. Appearance & MD3 Dynamic Color
              Card(
                child: Padding(
                  padding: const EdgeInsets.all(24),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Row(
                        children: [
                          Icon(Icons.palette_outlined, color: cs.primary),
                          const SizedBox(width: 10),
                          Text(
                            s.t('Material Design 3 外观与语言', 'MD3 Appearance & Language'),
                            style: tt.titleMedium
                                ?.copyWith(fontWeight: FontWeight.w600),
                          ),
                        ],
                      ),
                      const SizedBox(height: 18),
                      Text(s.t('主题种子色 (Material You)', 'Theme Seed Color'),
                          style: tt.labelLarge),
                      const SizedBox(height: 10),
                      Wrap(
                        spacing: 10,
                        runSpacing: 10,
                        children: kSeedColorPresets.map((preset) {
                          final selected = settings.seedColorHex
                                  .toUpperCase() ==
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
                      const SizedBox(height: 20),
                      Wrap(
                        spacing: 24,
                        runSpacing: 16,
                        children: [
                          Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text(s.t('明暗主题', 'Theme Mode'),
                                  style: tt.labelLarge),
                              const SizedBox(height: 8),
                              SegmentedButton<String>(
                                segments: [
                                  ButtonSegment(
                                    value: 'system',
                                    icon: const Icon(Icons.brightness_auto_rounded),
                                    label: Text(s.t('跟随系统', 'System')),
                                  ),
                                  ButtonSegment(
                                    value: 'light',
                                    icon: const Icon(Icons.light_mode_outlined),
                                    label: Text(s.t('浅色', 'Light')),
                                  ),
                                  ButtonSegment(
                                    value: 'dark',
                                    icon: const Icon(Icons.dark_mode_outlined),
                                    label: Text(s.t('深色', 'Dark')),
                                  ),
                                ],
                                selected: {settings.themeMode},
                                onSelectionChanged: (v) {
                                  controller.updateSettings(
                                    settings.copyWith(themeMode: v.first),
                                  );
                                },
                              ),
                            ],
                          ),
                          Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text(s.t('界面语言', 'Language'),
                                  style: tt.labelLarge),
                              const SizedBox(height: 8),
                              SegmentedButton<String>(
                                segments: const [
                                  ButtonSegment(value: 'zh', label: Text('简体中文')),
                                  ButtonSegment(value: 'en', label: Text('English')),
                                ],
                                selected: {settings.language},
                                onSelectionChanged: (v) {
                                  controller.updateSettings(
                                    settings.copyWith(language: v.first),
                                  );
                                },
                              ),
                            ],
                          ),
                        ],
                      ),
                    ],
                  ),
                ),
              ),
              const SizedBox(height: 20),

              // 2. Engine preferences
              Card(
                child: Padding(
                  padding: const EdgeInsets.all(24),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Row(
                        children: [
                          Icon(Icons.tune_rounded, color: cs.primary),
                          const SizedBox(width: 10),
                          Text(
                            s.t('EasyTier 引擎参数', 'EasyTier Engine Options'),
                            style: tt.titleMedium
                                ?.copyWith(fontWeight: FontWeight.w600),
                          ),
                        ],
                      ),
                      const SizedBox(height: 12),
                      SwitchListTile(
                        contentPadding: EdgeInsets.zero,
                        value: settings.enableKcp,
                        onChanged: (v) {
                          controller.updateSettings(
                            settings.copyWith(enableKcp: v),
                          );
                        },
                        title: Text(
                          s.t('开启 KCP 弱网加速代理', 'Enable KCP Proxy for Lossy Networks'),
                        ),
                        subtitle: Text(
                          s.t(
                            '在高丢包网络下显著减少卡顿与文明 6 / 策略游戏同步异常（推荐开启）',
                            'Significantly reduces lag and desync on unstable networks (Recommended)',
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              ),
              const SizedBox(height: 20),

              // 3. Network & Environment Diagnostics
              Card(
                child: Padding(
                  padding: const EdgeInsets.all(24),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Row(
                        mainAxisAlignment: MainAxisAlignment.spaceBetween,
                        children: [
                          Row(
                            children: [
                              Icon(Icons.health_and_safety_outlined,
                                  color: cs.primary),
                              const SizedBox(width: 10),
                              Text(
                                s.t('网络与运行环境体检', 'Network & Environment Diagnostics'),
                                style: tt.titleMedium
                                    ?.copyWith(fontWeight: FontWeight.w600),
                              ),
                            ],
                          ),
                          FilledButton.tonalIcon(
                            onPressed: controller.busy || !controller.coreConnected
                                ? null
                                : () => controller.runDiagnostics(),
                            icon: const Icon(Icons.refresh_rounded, size: 18),
                            label: Text(s.t('重新检测', 'Run Check')),
                          ),
                        ],
                      ),
                      const SizedBox(height: 16),
                      _diagRow(
                        context,
                        s.t('EasyTier 引擎', 'EasyTier Core'),
                        diag.easytierFound
                            ? (diag.easytierPath ?? 'Ready')
                            : s.t('未找到（请运行 scripts/download-easytier.ps1）', 'Not found'),
                        ok: diag.easytierFound,
                      ),
                      const Divider(),
                      _diagRow(
                        context,
                        s.t('EasyTier CLI (RPC 监控)', 'EasyTier CLI (RPC)'),
                        diag.easytierCliFound
                            ? s.t('已就绪', 'Available')
                            : s.t('未找到（将无法展示实时延迟列表）', 'Missing'),
                        ok: diag.easytierCliFound,
                      ),
                      const Divider(),
                      _diagRow(
                        context,
                        s.t('管理员权限 (TUN 模式)', 'Administrator Privileges'),
                        diag.isElevatedAdmin
                            ? s.t('已提权（支持虚拟局域网 TUN）', 'Elevated (TUN ready)')
                            : s.t('普通权限（推荐用免权限模式或右键管理员启动）', 'Standard user'),
                        ok: diag.isElevatedAdmin,
                      ),
                      const Divider(),
                      _diagRow(
                        context,
                        s.t('公网 IPv6', 'Public IPv6'),
                        diag.hasPublicIpv6
                            ? diag.localIpv6s.join(', ')
                            : s.t('未检测到公网 IPv6', 'Not detected'),
                        ok: diag.hasPublicIpv6,
                      ),
                      const Divider(),
                      _diagRow(
                        context,
                        s.t('STUN 公网映射 / NAT', 'STUN / NAT Type'),
                        diag.stunPublicAddr != null
                            ? '${diag.stunPublicAddr} (${diag.natHint})'
                            : (diag.natHint.isEmpty ? '-' : diag.natHint),
                        ok: diag.stunPublicAddr != null,
                      ),
                      if (diag.notes.isNotEmpty) ...[
                        const SizedBox(height: 12),
                        Container(
                          width: double.infinity,
                          padding: const EdgeInsets.all(14),
                          decoration: BoxDecoration(
                            color: cs.surfaceContainer,
                            borderRadius: BorderRadius.circular(12),
                          ),
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: diag.notes
                                .map(
                                  (n) => Padding(
                                    padding: const EdgeInsets.only(bottom: 4),
                                    child: Text('• $n', style: tt.bodySmall),
                                  ),
                                )
                                .toList(),
                          ),
                        ),
                      ],
                    ],
                  ),
                ),
              ),
              const SizedBox(height: 20),

              // 4. Live Engine Logs
              Card(
                child: Padding(
                  padding: const EdgeInsets.all(24),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Row(
                        mainAxisAlignment: MainAxisAlignment.spaceBetween,
                        children: [
                          Row(
                            children: [
                              Icon(Icons.article_outlined, color: cs.primary),
                              const SizedBox(width: 10),
                              Text(
                                s.t('实时运行日志', 'Live Core Logs'),
                                style: tt.titleMedium
                                    ?.copyWith(fontWeight: FontWeight.w600),
                              ),
                            ],
                          ),
                          Text(
                            'Core v${snap.coreVersion}',
                            style:
                                tt.labelMedium?.copyWith(color: cs.onSurfaceVariant),
                          ),
                        ],
                      ),
                      const SizedBox(height: 12),
                      Container(
                        height: 220,
                        width: double.infinity,
                        padding: const EdgeInsets.all(12),
                        decoration: BoxDecoration(
                          color: cs.surfaceContainerHighest,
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
      padding: const EdgeInsets.symmetric(vertical: 8),
      child: Row(
        children: [
          Icon(
            ok ? Icons.check_circle_rounded : Icons.info_outline_rounded,
            size: 18,
            color: ok ? cs.primary : cs.onSurfaceVariant,
          ),
          const SizedBox(width: 10),
          SizedBox(
            width: 190,
            child: Text(
              title,
              style: Theme.of(context)
                  .textTheme
                  .bodyMedium
                  ?.copyWith(fontWeight: FontWeight.w500),
            ),
          ),
          Expanded(
            child: Text(
              value,
              style: Theme.of(context)
                  .textTheme
                  .bodySmall
                  ?.copyWith(color: cs.onSurfaceVariant),
            ),
          ),
        ],
      ),
    );
  }
}
