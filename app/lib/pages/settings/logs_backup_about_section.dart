part of '../settings_page.dart';

extension _SettingsLogsBackupAboutSection on _SettingsPageState {
  Widget _buildLogsCard(BuildContext context) {
    final controller = widget.controller;
    final s = controller.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final snap = controller.snapshot;
    final diag = snap.diagnostics;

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
        padding: lanLinkButtonPadding(horizontal: 12, hasIcon: true),
      ),
      onPressed: () async {
        try {
          final report = controller.buildSanitizedDiagnosticLog(
            errorsOnly: _logFilter == _LogFilterMode.errors,
            coreOnly: _logFilter == _LogFilterMode.coreOnly,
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
        } catch (e) {
          if (context.mounted) {
            context.showToast(
              s.t('复制日志失败：$e', 'Copy logs failed: $e'),
            );
          }
        }
      },
      icon: const Icon(Icons.copy_rounded, size: 16),
      label: Text(s.t('复制日志', 'Copy Logs')),
    );

    final exportLogsBtn = OutlinedButton.icon(
      style: OutlinedButton.styleFrom(
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
        minimumSize: const Size(0, 38),
        padding: lanLinkButtonPadding(horizontal: 12, hasIcon: true),
      ),
      onPressed: _exportingLog
          ? null
          : () async {
              _updateState(() => _exportingLog = true);
              try {
                final savedPath =
                    await controller.exportSanitizedDiagnosticReport();
                if (context.mounted) {
                  final fileName =
                      savedPath.split(Platform.pathSeparator).last;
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
                    s.t('导出失败：$e', 'Export failed: $e'),
                  );
                }
              } finally {
                if (mounted) {
                  _updateState(() => _exportingLog = false);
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
                onSelected: (_) => _updateState(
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
                onSelected: (_) => _updateState(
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
                onSelected: (_) => _updateState(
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
                    ? Row(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          if (!Platform.isAndroid && diag.logFilePath != null)
                            IconButton(
                              tooltip: s.t('日志目录', 'Log Folder'),
                              visualDensity: VisualDensity.compact,
                              onPressed: () => controller.openLogsDirectory(),
                              icon: const Icon(
                                Icons.folder_open_rounded,
                                size: 19,
                              ),
                            ),
                          TonalBadge(
                            label: 'Core v${snap.coreVersion}',
                          ),
                        ],
                      )
                    : Wrap(
                        spacing: 8,
                        runSpacing: 6,
                        crossAxisAlignment: WrapCrossAlignment.center,
                        children: [
                          TonalBadge(
                            label: 'Core v${snap.coreVersion}',
                          ),
                          if (!Platform.isAndroid && diag.logFilePath != null)
                            OutlinedButton.icon(
                              style: OutlinedButton.styleFrom(
                                tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                                minimumSize: const Size(0, 38),
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 12,
                                ),
                              ),
                              onPressed: () => controller.openLogsDirectory(),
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
                if (logBox.maxWidth < 320)
                  Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      copyLogsBtn,
                      const SizedBox(height: 8),
                      exportLogsBtn,
                    ],
                  )
                else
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
                          : () async {
                              try {
                                await controller.clearLogs();
                              } catch (e) {
                                if (context.mounted) {
                                  context.showToast(
                                    s.t('清空日志失败：$e', 'Clear logs failed: $e'),
                                  );
                                }
                              }
                            },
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
                            : () async {
                                try {
                                  await controller.clearLogs();
                                } catch (e) {
                                  if (context.mounted) {
                                    context.showToast(
                                      s.t('清空日志失败：$e', 'Clear logs failed: $e'),
                                    );
                                  }
                                }
                              },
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
                        child: Column(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Icon(
                              _logFilter == _LogFilterMode.errors
                                  ? Icons.check_circle_outline_rounded
                                  : Icons.receipt_long_outlined,
                              size: 24,
                              color: cs.onSurfaceVariant.withValues(alpha: 0.7),
                            ),
                            const SizedBox(height: 8),
                            Text(
                              _logFilter == _LogFilterMode.errors
                                  ? s.t(
                                      '当前无错误或警告记录',
                                      'No errors or warnings recorded',
                                    )
                                  : s.t('暂无日志输出', 'No log entries yet'),
                              style: tt.bodySmall?.copyWith(
                                color: cs.onSurfaceVariant,
                              ),
                            ),
                            const SizedBox(height: 2),
                            Text(
                              _logFilter == _LogFilterMode.errors
                                  ? s.t(
                                      '运行中出现的异常会显示在这里',
                                      'Issues will appear here as they occur',
                                    )
                                  : s.t(
                                      '核心运行后日志会显示在这里',
                                      'Logs will appear here once the core starts',
                                    ),
                              style: tt.labelSmall?.copyWith(
                                color: cs.onSurfaceVariant
                                    .withValues(alpha: 0.75),
                              ),
                            ),
                          ],
                        ),
                      )
                    : RepaintBoundary(
                        child: SingleChildScrollView(
                          padding: const EdgeInsets.only(right: 10),
                          reverse: true,
                          child: SelectionArea(
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.stretch,
                              children: filteredLogs.map((log) {
                                final ts = AppController.formatLogTime(
                                  log.timestamp,
                                );
                                final repeatTag = log.repeatCount > 1
                                    ? '  (×${log.repeatCount})'
                                    : '';
                                final Color levelColor = switch (log.level) {
                                  'error' => cs.error,
                                  'warn' => cs.tertiary,
                                  'ok' => cs.primary,
                                  _ => cs.onSurfaceVariant,
                                };
                                return Padding(
                                  padding: const EdgeInsets.only(bottom: 4),
                                  child: Text.rich(
                                    TextSpan(
                                      style: TextStyle(
                                        fontFamily: kLanLinkMonoFontFamily,
                                        fontFamilyFallback:
                                            kLanLinkMonoFontFallback,
                                        fontSize: 12,
                                        height: 1.45,
                                        color: cs.onSurface,
                                      ),
                                      children: [
                                        TextSpan(
                                          text: '$ts ',
                                          style: TextStyle(
                                            color: cs.onSurfaceVariant,
                                          ),
                                        ),
                                        TextSpan(
                                          text: '[${log.level.toUpperCase()}]',
                                          style: TextStyle(
                                            color: levelColor,
                                            fontWeight: FontWeight.w700,
                                          ),
                                        ),
                                        TextSpan(
                                          text: '[${log.source}]',
                                          style: TextStyle(
                                            color: levelColor,
                                            fontWeight: FontWeight.w600,
                                          ),
                                        ),
                                        TextSpan(
                                          text: ' ${log.message}$repeatTag',
                                          style: TextStyle(
                                            color: cs.onSurface,
                                          ),
                                        ),
                                      ],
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
  }

  Widget _buildBackupCard(BuildContext context) {
    final c = widget.controller;
    final s = c.strings;

    return CommonCard(
      child: CardHeader(
        icon: Icons.enhanced_encryption_outlined,
        title: s.t('配置备份与跨设备迁移', 'Encrypted Backup & Migration'),
        subtitle: s.t(
          '用口令加密导出房间、节点与规则',
          'Encrypt rooms, secrets, custom relays, and port rules with a passphrase',
        ),
        trailing: Wrap(
          spacing: 8,
          runSpacing: 6,
          children: [
            OutlinedButton.icon(
              style: OutlinedButton.styleFrom(
                tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                minimumSize: const Size(0, 38),
                padding: lanLinkButtonPadding(horizontal: 15, hasIcon: true),
              ),
              onPressed: !c.coreConnected
                  ? null
                  : () => showBackupImportDialog(context, c),
              icon: const Icon(Icons.restore_rounded, size: 17),
              label: Text(s.t('导入备份', 'Import')),
            ),
            FilledButton.tonalIcon(
              style: FilledButton.styleFrom(
                tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                minimumSize: const Size(0, 38),
                padding: lanLinkButtonPadding(horizontal: 15, hasIcon: true),
              ),
              onPressed: !c.coreConnected
                  ? null
                  : () => showBackupExportDialog(context, c),
              icon: const Icon(Icons.lock_outline_rounded, size: 17),
              label: Text(s.t('导出加密备份', 'Export Encrypted Backup')),
            ),
          ],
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
      child: LayoutBuilder(
        builder: (ctx, aboutBox) {
          final isNarrow =
              AppBreakpoints.isCompactToolbar(aboutBox.maxWidth);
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
    AppSnapshot snap,
  ) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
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
                    '发现新版本 v${info.latestVersion}（当前 v${info.currentVersion}）',
                    'Update available: v${info.latestVersion} (current v${info.currentVersion})',
                  ))
            : s.t(
                '已是最新版本 v${info.currentVersion}',
                'Up to date: v${info.currentVersion}',
              );

    return CommonCard(
      selected: hasUpdate,
      child: CardHeader(
        icon: hasUpdate
            ? Icons.arrow_circle_up_rounded
            : Icons.verified_outlined,
        title: s.t('版本与更新', 'Version & Updates'),
        subtitle: statusDesc,
        subtitleColor: hasUpdate ? cs.primary : cs.onSurfaceVariant,
        subtitleWeight: hasUpdate ? FontWeight.w600 : FontWeight.w400,
        trailing: Wrap(
          spacing: 8,
          runSpacing: 6,
          children: [
            OutlinedButton.icon(
              style: OutlinedButton.styleFrom(
                tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                minimumSize: const Size(0, 38),
                padding: lanLinkButtonPadding(horizontal: 15, hasIcon: true),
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
                    ? s.t('检查中…', 'Checking…')
                    : s.t('检查更新', 'Check Update'),
                maxLines: 1,
                softWrap: false,
                overflow: TextOverflow.ellipsis,
              ),
            ),
            if (info != null && info.hasUpdate)
              FilledButton.icon(
                style: FilledButton.styleFrom(
                  tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                  minimumSize: const Size(0, 38),
                  padding: lanLinkButtonPadding(horizontal: 15, hasIcon: true),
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
                  overflow: TextOverflow.ellipsis,
                ),
              ),
          ],
        ),
      ),
    );
  }

  /// Balanced setting row: title (+ optional subtitle) and control are optically centered
  /// in a row with a 38px minimum height (10px vertical padding), matching `_buildSettingSwitchRow` typography.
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
          const SizedBox(height: 4),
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

  /// Two-line switch setting row with 10px horizontal / 9px vertical padding, matching
  /// `_buildSettingControlRow`'s horizontal inset and typography.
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
                      const SizedBox(height: 4),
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
    bool warning = false,
    bool copyable = false,
    double indent = 10.0,
    Widget? titleBadge,
    Widget? trailing,
  }) {
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final s = widget.controller.strings;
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
    final statusIcon = warning
        ? Icons.warning_amber_rounded
        : (ok ? Icons.check_circle_rounded : Icons.info_outline_rounded);
    final statusColor = warning
        ? cs.tertiary
        : (ok ? cs.primary : cs.onSurfaceVariant);

    Widget buildValue() {
      final text = Text(value, style: valueStyle);
      if (!copyable || value.isEmpty) return text;
      return Tooltip(
        message: s.t('点击复制', 'Click to copy'),
        child: InkWell(
          borderRadius: BorderRadius.circular(6),
          onTap: () async {
            try {
              final sanitized = AppController.sanitizeDiagnosticText(value);
              await Clipboard.setData(ClipboardData(text: sanitized));
              if (context.mounted) {
                context.showToast(
                  s.t('已复制到剪贴板', 'Copied to clipboard'),
                );
              }
            } catch (e) {
              if (context.mounted) {
                context.showToast(
                  s.t('复制失败：$e', 'Copy failed: $e'),
                );
              }
            }
          },
          child: Padding(
            padding: const EdgeInsets.symmetric(vertical: 2),
            child: text,
          ),
        ),
      );
    }

    return Padding(
      padding: EdgeInsets.symmetric(horizontal: indent, vertical: 8),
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
                      statusIcon,
                      size: 17,
                      color: statusColor,
                    ),
                    const SizedBox(width: 8),
                    Flexible(
                      child: Tooltip(
                        message: title,
                        child: Text(
                          title,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: titleStyle,
                        ),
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
                    child: buildValue(),
                  ),
              ],
            );
          }
          return Row(
            children: [
              Icon(
                statusIcon,
                size: 17,
                color: statusColor,
              ),
              const SizedBox(width: 10),
              SizedBox(
                width: 162,
                child: Row(
                  children: [
                    Flexible(
                      child: Tooltip(
                        message: title,
                        child: Text(
                          title,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: titleStyle,
                        ),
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
                child: buildValue(),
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
