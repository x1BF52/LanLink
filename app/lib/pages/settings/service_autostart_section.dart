part of '../settings_page.dart';

extension _SettingsServiceAutostartSection on _SettingsPageState {
  Widget _buildServiceAutostartCard(BuildContext context) {
    final controller = widget.controller;
    final s = controller.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final snap = controller.snapshot;
    final settings = snap.settings;
    final diag = snap.diagnostics;
    final autoStart = snap.autoStart;
    final svcStatus = snap.serviceStatus;

    return CommonCard(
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
                                ? s.t('无头启动', 'Headless Start')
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
                              final existingValid = settings.autoStartRoomIds
                                  .where(
                                    (id) =>
                                        snap.rooms.any((r) => r.id == id),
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
                      '无头启动',
                      'Headless Start',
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
                            final selected =
                                settings.autoStartRoomIds.contains(room.id);
                            final modeTag = room.mode == 'tun'
                                ? 'TUN'
                                : s.t('免权限', 'No-TUN');
                            return FilterChip(
                              selected: selected,
                              showCheckmark: false,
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
                                      if (autoStart.enabled) {
                                        _applyAutoStart(
                                          enabled: autoStart.enabled,
                                          silent: settings.autoStartSilent,
                                          headless: autoStart.headless ||
                                              settings.autoStartHeadless,
                                          roomIds: nextIds,
                                          preferElevated:
                                              autoStart.isTaskScheduler ||
                                                  diag.isElevatedAdmin,
                                        );
                                      } else {
                                        // Preserve disabled auto-start toggle when user merely pre-selects rooms.
                                        controller
                                            .updateSettings(
                                              settings.copyWith(
                                                autoStartRoomIds: nextIds,
                                              ),
                                            )
                                            .catchError((e) {
                                          if (context.mounted) {
                                            context.showToast(e.toString());
                                          }
                                        });
                                      }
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
                      color: cs.tertiaryContainer.withValues(alpha: 0.60),
                      borderRadius: BorderRadius.circular(12),
                    ),
                    child: LayoutBuilder(
                      builder: (_, calloutBox) {
                        final actionBtn = FilledButton.tonal(
                          style: FilledButton.styleFrom(
                            tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                            minimumSize: const Size(0, 38),
                            padding: lanLinkButtonPadding(horizontal: 12),
                          ),
                          onPressed: (!controller.coreConnected ||
                                  _updatingAutoStart)
                              ? null
                              : () => _applyAutoStart(
                                    enabled: true,
                                    silent: settings.autoStartSilent,
                                    headless: autoStart.headless ||
                                        settings.autoStartHeadless,
                                    roomIds: settings.autoStartRoomIds,
                                    preferElevated: true,
                                  ),
                          child: Text(
                            s.t('升级计划任务', 'Upgrade to Scheduled Task'),
                          ),
                        );
                        final infoRow = Row(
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
                          ],
                        );
                        if (calloutBox.maxWidth < 360) {
                          return Column(
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            children: [
                              infoRow,
                              const SizedBox(height: 8),
                              actionBtn,
                            ],
                          );
                        }
                        return Row(
                          children: [
                            Expanded(child: infoRow),
                            const SizedBox(width: 8),
                            actionBtn,
                          ],
                        );
                      },
                    ),
                  ),
                ],
                if (!svcStatus.installed && autoStart.pathMismatch) ...[
                  Container(
                    width: double.infinity,
                    margin: const EdgeInsets.only(bottom: 10),
                    padding: const EdgeInsets.symmetric(
                      horizontal: 12,
                      vertical: 10,
                    ),
                    decoration: BoxDecoration(
                      color: cs.errorContainer.withValues(alpha: 0.50),
                      borderRadius: BorderRadius.circular(12),
                    ),
                    child: LayoutBuilder(
                      builder: (_, calloutBox) {
                        final actionBtn = FilledButton.tonal(
                          style: FilledButton.styleFrom(
                            tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                            minimumSize: const Size(0, 38),
                            padding: lanLinkButtonPadding(horizontal: 12),
                          ),
                          onPressed: (!controller.coreConnected ||
                                  _updatingAutoStart)
                              ? null
                              : () => _applyAutoStart(
                                    enabled: autoStart.enabled,
                                    silent: settings.autoStartSilent,
                                    headless: autoStart.headless ||
                                        settings.autoStartHeadless,
                                    roomIds: settings.autoStartRoomIds
                                        .where(
                                          (id) => snap.rooms.any(
                                            (r) => r.id == id,
                                          ),
                                        )
                                        .toList(),
                                    preferElevated:
                                        autoStart.isTaskScheduler,
                                  ),
                          child: Text(s.t('修复路径', 'Fix Path')),
                        );
                        final infoRow = Row(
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
                          ],
                        );
                        if (calloutBox.maxWidth < 360) {
                          return Column(
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            children: [
                              infoRow,
                              const SizedBox(height: 8),
                              actionBtn,
                            ],
                          );
                        }
                        return Row(
                          children: [
                            Expanded(child: infoRow),
                            const SizedBox(width: 8),
                            actionBtn,
                          ],
                        );
                      },
                    ),
                  ),
                ],
              ],
              // Optional Windows Service mode (Pro, or always shown once installed).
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
                        (svcStatus.needsRepair || allMissing.isNotEmpty);
                    final needsUpgrade = svcStatus.installed &&
                        (svcStatus.versionMismatch ||
                            localSvcCheck.binaryOutdated);
                    final isInstallBusy =
                        _updatingAutoStart && _serviceActionKind == 'install';
                    final isUninstallBusy = _updatingAutoStart &&
                        _serviceActionKind == 'uninstall';
                    final svcVer = svcStatus.installedVersion != null
                        ? ' v${svcStatus.installedVersion}'
                        : '';
                    return Padding(
                      padding: const EdgeInsets.only(top: 12, bottom: 4),
                      child: Container(
                        width: double.infinity,
                        padding: const EdgeInsets.all(12),
                        decoration: BoxDecoration(
                          color: needsRepair
                              ? cs.errorContainer.withValues(alpha: 0.42)
                              : (svcStatus.installed
                                  ? cs.primaryContainer.withValues(alpha: 0.35)
                                  : cs.surfaceContainerHighest
                                      .withValues(alpha: 0.45)),
                          borderRadius: BorderRadius.circular(12),
                        ),
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Row(
                              children: [
                                Icon(
                                  needsRepair
                                      ? Icons.warning_amber_rounded
                                      : Icons.dns_outlined,
                                  size: 18,
                                  color: needsRepair
                                      ? cs.onErrorContainer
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
                                      color: needsRepair
                                          ? cs.onErrorContainer
                                          : cs.onSurface,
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
                                          '已安装 LanLinkService$svcVer，锁屏前自动连接${needsUpgrade ? '，可同步升级到新版' : ''}',
                                          'LanLinkService$svcVer is installed. Connects before sign-in${needsUpgrade ? '; update available' : ''}.',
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
                                      minimumSize: const Size(0, 38),
                                      padding: const EdgeInsets.symmetric(
                                        horizontal: 14,
                                      ),
                                    ),
                                    onPressed: (!controller.coreConnected ||
                                            _updatingAutoStart)
                                        ? null
                                        : _installOrUpgradeService,
                                    icon: isInstallBusy
                                        ? const SizedBox(
                                            width: 14,
                                            height: 14,
                                            child: CircularProgressIndicator(
                                              strokeWidth: 2,
                                            ),
                                          )
                                        : const Icon(
                                            Icons.install_desktop_rounded,
                                            size: 17,
                                          ),
                                    label: Text(
                                      isInstallBusy &&
                                              _serviceActionStep != null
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
                                        minimumSize: const Size(0, 38),
                                        padding: const EdgeInsets.symmetric(
                                          horizontal: 14,
                                        ),
                                      ),
                                      onPressed: (!controller.coreConnected ||
                                              _updatingAutoStart)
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
                                                  ? Icons.build_circle_outlined
                                                  : Icons
                                                      .system_update_alt_rounded,
                                              size: 17,
                                            ),
                                      label: Text(
                                        isInstallBusy &&
                                                _serviceActionStep != null
                                            ? _serviceActionStep!
                                            : (needsRepair
                                                ? s.t(
                                                    '修复系统服务',
                                                    'Repair Service',
                                                  )
                                                : s.t(
                                                    '同步升级服务至 v${snap.coreVersion}',
                                                    'Upgrade Service to v${snap.coreVersion}',
                                                  )),
                                      ),
                                    ),
                                  OutlinedButton.icon(
                                    style: OutlinedButton.styleFrom(
                                      minimumSize: const Size(0, 38),
                                      padding: const EdgeInsets.symmetric(
                                        horizontal: 14,
                                      ),
                                    ),
                                    onPressed: (!controller.coreConnected ||
                                            _updatingAutoStart)
                                        ? null
                                        : () async {
                                            final confirmed =
                                                await showMd3ConfirmDeleteDialog(
                                              context: context,
                                              icon: Icons
                                                  .miscellaneous_services_rounded,
                                              title: s.t(
                                                '卸载系统服务？',
                                                'Uninstall Windows Service?',
                                              ),
                                              message: s.t(
                                                '卸载后开机自启与锁屏自动连接将停止工作，需重新安装才能恢复。',
                                                'Auto-start and pre-sign-in connectivity will stop working until the service is reinstalled.',
                                              ),
                                              confirmLabel: s.t('卸载', 'Uninstall'),
                                              cancelLabel: s.t('取消', 'Cancel'),
                                            );
                                            if (!confirmed || !context.mounted) {
                                              return;
                                            }
                                            await _uninstallService();
                                          },
                                    icon: isUninstallBusy
                                        ? const SizedBox(
                                            width: 14,
                                            height: 14,
                                            child: CircularProgressIndicator(
                                              strokeWidth: 2,
                                            ),
                                          )
                                        : const Icon(
                                            Icons.delete_outline_rounded,
                                            size: 17,
                                          ),
                                    label: Text(
                                      isUninstallBusy &&
                                              _serviceActionStep != null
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
    );
  }
}
