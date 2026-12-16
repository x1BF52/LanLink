part of '../settings_page.dart';

extension _SettingsAppearanceSection on _SettingsPageState {
  Widget _buildAppearanceCard(BuildContext context, {required bool isCompact}) {
    final controller = widget.controller;
    final s = controller.strings;
    final cs = Theme.of(context).colorScheme;
    final settings = controller.snapshot.settings;

    return CommonCard(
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
                    final label = s.isZh ? preset.nameZh : preset.nameEn;
                    final checkColor =
                        ThemeData.estimateBrightnessForColor(preset.color) ==
                                Brightness.dark
                            ? Colors.white
                            : Colors.black;
                    return Semantics(
                      button: true,
                      selected: selected,
                      label: label,
                      child: Tooltip(
                        message: label,
                        child: InkWell(
                          borderRadius: BorderRadius.circular(999),
                          onTap: () => _applySettings(
                            controller.settings.copyWith(
                              seedColorHex: preset.hex,
                            ),
                          ),
                          child: SizedBox(
                            width: 36,
                            height: 36,
                            child: Center(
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
                                      ? Icon(
                                          Icons.check_rounded,
                                          size: 14,
                                          color: checkColor,
                                        )
                                      : null,
                                ),
                              ),
                            ),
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
                      controller.settings.copyWith(themeMode: v.first),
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
                      controller.settings.copyWith(language: v.first),
                    ),
                  ),
                ),
              ),
              if (Platform.isWindows || Platform.isLinux) ...[
                const Divider(height: 1),
                _buildSettingControlRow(
                  context,
                  label: s.t('窗口大小', 'Window Size'),
                  minInlineWidth: 260,
                  control: OutlinedButton.icon(
                    style: OutlinedButton.styleFrom(
                      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                      minimumSize: const Size(0, 38),
                      padding: EdgeInsets.fromLTRB(
                        13,
                        0,
                        15,
                        Platform.isWindows ? 1.5 : 0,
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
                            '已还原默认窗口大小（$w×$h）',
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
                      controller.settings.copyWith(uiScale: v.first),
                    ),
                  ),
                ),
              ),
            ],
          ),
        ],
      ),
    );
  }

  Widget _buildAppModeCard(BuildContext context, {required bool isCompact}) {
    final controller = widget.controller;
    final s = controller.strings;
    final settings = controller.snapshot.settings;

    return CommonCard(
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
                        '显示子网路由、远程唤醒、系统服务与传输调优等高级选项',
                        'Unlocks subnet routing, Wake-on-LAN, system service, and transport tuning',
                      )
                    : s.t(
                        '隐藏高级选项，已保存的配置会保留',
                        'Hides advanced options while preserving saved Pro configs',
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
                      final ok = await _applySettings(
                        controller.settings.copyWith(proMode: nextPro),
                      );
                      if (!ok || !context.mounted) return;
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
                    },
                  ),
                ),
              ),
            ],
          ),
        ],
      ),
    );
  }
}
