import 'package:flutter/material.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';
import '../theme/breakpoints.dart';
import '../theme/md3_theme.dart';
import '../utils/ui_helpers.dart';
import 'md3_motion.dart';

/// Clean MD3 dialog for signed Wake-on-LAN (WoL) remote wake-up inside an active room.
/// Supports 1-click waking of saved devices (persisted on the current saved room)
/// as well as ad-hoc MAC wake-up via any online relay peer (router / NAS / home PC).
Future<void> showWolWakeDialog(
  BuildContext context,
  AppController controller,
) async {
  final s = controller.strings;
  final initialSnap = controller.snapshot;

  final nameCtrl = TextEditingController();
  final macCtrl = TextEditingController();
  final relayIpCtrl = TextEditingController(
    text: initialSnap.session.hostVirtualIp.isNotEmpty
        ? initialSnap.session.hostVirtualIp
        : '',
  );

  final pinnedRoomId = initialSnap.runningSavedRoom?.id;
  final pinnedSessionId = initialSnap.session.sessionId;
  var devices = List<WolDevice>.from(
    initialSnap.runningSavedRoom?.wolDevices ?? const [],
  );
  final arpNeighborsFuture = controller.coreConnected
      ? controller.fetchArpNeighbors()
      : Future<List<ArpNeighbor>>.value(const []);
  String? wakingKey;
  String? statusMsg;
  var statusIsError = false;
  var savingDevice = false;

  await showMd3Dialog<void>(
    context: context,
    builder: (ctx) => DialogControllerScope(
      notifiers: [nameCtrl, macCtrl, relayIpCtrl],
      child: AnimatedBuilder(
        animation: controller,
        builder: (ctx, _) => StatefulBuilder(
          builder: (ctx, setState) {
            final cs = Theme.of(ctx).colorScheme;
            final tt = Theme.of(ctx).textTheme;
            final liveSnap = controller.snapshot;
            final session = liveSnap.session;
            final savedRoom = liveSnap.runningSavedRoom;
            final livePeers = liveSnap.playerPeers
                .where((p) => p.virtualIp.trim().isNotEmpty)
                .toList();
            final roomChanged =
                pinnedRoomId != null && savedRoom?.id != pinnedRoomId;
            final sessionChanged = pinnedSessionId.isNotEmpty
                ? session.sessionId != pinnedSessionId
                : (session.isActive || session.sessionId.isNotEmpty);
            final targetChanged = roomChanged || sessionChanged;

            Future<void> triggerWake({
              required String mac,
              String? relayIp,
              required String key,
            }) async {
              setState(() {
                wakingKey = key;
                statusMsg = null;
                statusIsError = false;
              });
              try {
                final curSnap = controller.snapshot;
                final curSessionId = curSnap.session.sessionId;
                final curRoomId = curSnap.runningSavedRoom?.id;
                final curRoomChanged = pinnedRoomId != null &&
                    curRoomId != pinnedRoomId;
                final curSessionChanged = pinnedSessionId.isNotEmpty
                    ? curSessionId != pinnedSessionId
                    : (curSnap.session.isActive || curSessionId.isNotEmpty);
                if (curRoomChanged || curSessionChanged) {
                  if (ctx.mounted) {
                    setState(() {
                      wakingKey = null;
                      statusMsg = s.t(
                        '当前焦点房间已切换或断开，请重新打开远程唤醒弹窗',
                        'Focused room changed or disconnected — please reopen this dialog',
                      );
                      statusIsError = true;
                    });
                  }
                  return;
                }
                final msg = await controller.wakeWolDevice(
                  mac: mac,
                  relayIp: relayIp,
                  sessionId: pinnedSessionId.isNotEmpty
                      ? pinnedSessionId
                      : (curSessionId.isNotEmpty ? curSessionId : null),
                );
                if (ctx.mounted) {
                  setState(() {
                    wakingKey = null;
                    statusMsg = msg;
                    statusIsError = false;
                  });
                }
              } catch (e) {
                if (ctx.mounted) {
                  setState(() {
                    wakingKey = null;
                    statusMsg = e.toString();
                    statusIsError = true;
                  });
                }
              }
            }

            Future<bool> persistDevices(List<WolDevice> next) async {
              final curRoom = controller.snapshot.runningSavedRoom;
              final curSessionId = controller.snapshot.session.sessionId;
              final curSessionChanged = pinnedSessionId.isNotEmpty
                  ? curSessionId != pinnedSessionId
                  : (controller.snapshot.session.isActive ||
                      curSessionId.isNotEmpty);
              if (curRoom == null ||
                  pinnedRoomId == null ||
                  curRoom.id != pinnedRoomId ||
                  curSessionChanged) {
                if (ctx.mounted) {
                  setState(() {
                    statusMsg = s.t(
                      '当前房间已切换或断开，已阻止跨房间写入白名单，请重新打开弹窗',
                      'Active room changed or disconnected — blocked cross-room save',
                    );
                    statusIsError = true;
                  });
                }
                return false;
              }
              setState(() => savingDevice = true);
              try {
                final updated = await controller.updateRoomWolDevices(
                  id: curRoom.id,
                  wolDevices: next,
                );
                if (ctx.mounted) {
                  setState(() {
                    devices = List<WolDevice>.from(updated.wolDevices);
                    savingDevice = false;
                    statusIsError = false;
                  });
                }
                return true;
              } catch (e) {
                if (ctx.mounted) {
                  setState(() {
                    savingDevice = false;
                    statusMsg = e.toString();
                    statusIsError = true;
                  });
                }
                return false;
              }
            }

          final isCompactDialog =
              AppBreakpoints.isMobileWidth(MediaQuery.sizeOf(ctx).width);
          return AlertDialog(
            insetPadding: EdgeInsets.symmetric(
              horizontal: isCompactDialog ? 14 : 20,
              vertical: isCompactDialog ? 20 : 24,
            ),
            icon: const Icon(Icons.power_settings_new_rounded),
            title: Text(s.t('远程唤醒 WoL', 'Wake-on-LAN')),
            content: SizedBox(
              width: responsiveDialogWidth(ctx, 500),
              child: SingleChildScrollView(
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    Text(
                      s.t(
                        '通过房内常驻设备唤醒目标局域网主机。',
                        'Sends an HMAC-SHA256 signed wake request to an always-on peer (router/NAS/PC) with WoL relay enabled.',
                      ),
                      style: tt.bodySmall?.copyWith(
                        color: cs.onSurfaceVariant,
                        height: 1.45,
                      ),
                    ),
                    if (targetChanged) ...[
                      const SizedBox(height: 12),
                      Container(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 12,
                          vertical: 10,
                        ),
                        decoration: BoxDecoration(
                          color: cs.errorContainer,
                          borderRadius: BorderRadius.circular(12),
                        ),
                        child: Text(
                          roomChanged
                              ? s.t(
                                  '当前房间已切换或断开，请重新打开远程唤醒弹窗',
                                  'Active room changed or disconnected — please reopen this dialog',
                                )
                              : s.t(
                                  '当前联机会话已变化，请重新打开远程唤醒弹窗',
                                  'Active session changed — please reopen this dialog',
                                ),
                          style: tt.bodySmall?.copyWith(
                            color: cs.onErrorContainer,
                            height: 1.4,
                          ),
                        ),
                      ),
                    ],
                    if (devices.isNotEmpty) ...[
                      const SizedBox(height: 14),
                      Text(
                        s.t('常用唤醒设备', 'Saved Devices'),
                        style: tt.titleSmall?.copyWith(
                          fontWeight: FontWeight.w700,
                        ),
                      ),
                      const SizedBox(height: 8),
                      for (final dev in devices)
                        Padding(
                          padding: const EdgeInsets.only(bottom: 8),
                          child: Container(
                            padding: const EdgeInsets.symmetric(
                              horizontal: 12,
                              vertical: 10,
                            ),
                            decoration: BoxDecoration(
                              color: cs.surfaceContainerLow,
                              borderRadius: BorderRadius.circular(14),
                              border: Border.all(
                                color: cs.outlineVariant.withValues(alpha: 0.7),
                              ),
                            ),
                            child: LayoutBuilder(
                              builder: (ctx, devBox) {
                                final stackActions = devBox.maxWidth < 330;
                                final devWakeKey = 'dev-${dev.mac}';
                                final infoCol = Column(
                                  crossAxisAlignment: CrossAxisAlignment.start,
                                  children: [
                                    Text(
                                      dev.name,
                                      style: tt.titleSmall?.copyWith(
                                        fontWeight: FontWeight.w600,
                                      ),
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                    ),
                                    const SizedBox(height: 2),
                                    Text(
                                      '${dev.mac} · ${s.t('代发', 'Via')} ${dev.relayIp ?? session.hostVirtualIp}',
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: tt.bodySmall?.copyWith(
                                        color: cs.onSurfaceVariant,
                                        fontFamily: kLanLinkMonoFontFamily,
                                        fontFamilyFallback:
                                            kLanLinkMonoFontFallback,
                                        fontSize: 11.5,
                                      ),
                                    ),
                                  ],
                                );
                                final wakeBtn = FilledButton.tonalIcon(
                                  style: FilledButton.styleFrom(
                                    tapTargetSize:
                                        MaterialTapTargetSize.shrinkWrap,
                                    minimumSize: const Size(0, 34),
                                    padding: const EdgeInsets.symmetric(
                                      horizontal: 12,
                                    ),
                                  ),
                                  onPressed: (wakingKey != null || targetChanged)
                                      ? null
                                      : () => triggerWake(
                                            mac: dev.mac,
                                            relayIp: dev.relayIp,
                                            key: devWakeKey,
                                          ),
                                  icon: wakingKey == devWakeKey
                                      ? const SizedBox(
                                          width: 14,
                                          height: 14,
                                          child: CircularProgressIndicator(
                                            strokeWidth: 2,
                                          ),
                                        )
                                      : const Icon(
                                          Icons.bolt_rounded,
                                          size: 16,
                                        ),
                                  label: Text(s.t('唤醒', 'Wake')),
                                );
                                final deleteBtn = savedRoom != null
                                    ? IconButton(
                                        tooltip: s.t('删除', 'Remove'),
                                        visualDensity: VisualDensity.compact,
                                        onPressed: (savingDevice ||
                                                targetChanged)
                                            ? null
                                            : () {
                                                final next =
                                                    List<WolDevice>.from(
                                                        devices);
                                                final idx = next.indexOf(dev);
                                                if (idx < 0) return;
                                                next.removeAt(idx);
                                                persistDevices(next);
                                              },
                                        icon: Icon(
                                          Icons.delete_outline_rounded,
                                          size: 18,
                                          color: cs.onSurfaceVariant,
                                        ),
                                      )
                                    : null;
                                if (stackActions) {
                                  return Column(
                                    crossAxisAlignment:
                                        CrossAxisAlignment.stretch,
                                    children: [
                                      infoCol,
                                      const SizedBox(height: 8),
                                      Row(
                                        mainAxisAlignment:
                                            MainAxisAlignment.end,
                                        children: [
                                          if (deleteBtn != null) ...[
                                            deleteBtn,
                                            const SizedBox(width: 4),
                                          ],
                                          wakeBtn,
                                        ],
                                      ),
                                    ],
                                  );
                                }
                                return Row(
                                  children: [
                                    Expanded(child: infoCol),
                                    const SizedBox(width: 8),
                                    wakeBtn,
                                    if (deleteBtn != null) deleteBtn,
                                  ],
                                );
                              },
                            ),
                          ),
                        ),
                    ],
                    const SizedBox(height: 12),
                    Text(
                      s.t('立即唤醒 / 添加设备', 'Wake Now / Add Device'),
                      style: tt.titleSmall?.copyWith(
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                    const SizedBox(height: 8),
                    TextField(
                      controller: macCtrl,
                      onChanged: (_) => setState(() {}),
                      decoration: InputDecoration(
                        labelText: s.t('目标设备 MAC 地址', 'Target MAC Address'),
                        hintText: 'AA:BB:CC:DD:EE:FF',
                        prefixIcon: const Icon(Icons.memory_rounded, size: 19),
                      ),
                    ),
                    FutureBuilder<List<ArpNeighbor>>(
                      future: arpNeighborsFuture,
                      builder: (ctx, snap) {
                        final neighbors = snap.data ?? const [];
                        if (neighbors.isEmpty) return const SizedBox.shrink();
                        return Padding(
                          padding: const EdgeInsets.only(top: 6),
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text(
                                s.t('局域网设备', 'LAN Devices'),
                                style: tt.labelSmall?.copyWith(
                                  color: cs.onSurfaceVariant,
                                ),
                              ),
                              const SizedBox(height: 4),
                              Wrap(
                                spacing: 6,
                                runSpacing: 6,
                                children: neighbors.take(6).map((n) {
                                  return ActionChip(
                                    visualDensity: VisualDensity.compact,
                                    avatar: const Icon(
                                      Icons.lan_outlined,
                                      size: 14,
                                    ),
                                    label: Text(
                                      '${n.ip} · ${n.mac.length >= 5 ? n.mac.substring(n.mac.length - 5) : n.mac}',
                                      style: const TextStyle(fontSize: 11.5),
                                    ),
                                    onPressed: () {
                                      setState(() {
                                        macCtrl.text = n.mac;
                                        if (nameCtrl.text.trim().isEmpty) {
                                          nameCtrl.text = n.ip;
                                        }
                                      });
                                    },
                                  );
                                }).toList(),
                              ),
                            ],
                          ),
                        );
                      },
                    ),
                    const SizedBox(height: 8),
                    TextField(
                      controller: relayIpCtrl,
                      onChanged: (_) => setState(() {}),
                      decoration: InputDecoration(
                        labelText: s.t(
                          '代发节点虚拟 IP',
                          'Relay Peer IP',
                        ),
                        hintText: session.hostVirtualIp.isNotEmpty
                            ? s.t(
                                '留空使用房主 IP ${session.hostVirtualIp}',
                                'Blank = host ${session.hostVirtualIp}',
                              )
                            : s.t(
                                '留空使用房主 IP 10.144.144.1',
                                'Blank = host 10.144.144.1',
                              ),
                        prefixIcon: const Icon(Icons.router_outlined, size: 19),
                      ),
                    ),
                    if (livePeers.isNotEmpty) ...[
                      const SizedBox(height: 8),
                      Text(
                        s.t('房间在线成员', 'Online Members'),
                        style: tt.labelSmall?.copyWith(
                          color: cs.onSurfaceVariant,
                        ),
                      ),
                      const SizedBox(height: 4),
                      Wrap(
                        spacing: 6,
                        runSpacing: 6,
                        children: livePeers.take(6).map((p) {
                          final selected =
                              relayIpCtrl.text.trim() == p.virtualIp;
                          final label = p.isSelf
                              ? '${s.t('本机', 'Self')} · ${p.virtualIp}'
                              : '${p.hostname.isNotEmpty ? p.hostname : p.virtualIp} · ${p.virtualIp}';
                          return ChoiceChip(
                            showCheckmark: false,
                            visualDensity: VisualDensity.compact,
                            selected: selected,
                            label: Text(
                              label,
                              style: const TextStyle(fontSize: 12),
                            ),
                            onSelected: (_) =>
                                setState(() => relayIpCtrl.text = p.virtualIp),
                          );
                        }).toList(),
                      ),
                    ],
                    if (savedRoom != null) ...[
                      const SizedBox(height: 8),
                      TextField(
                        controller: nameCtrl,
                        decoration: InputDecoration(
                          labelText: s.t(
                            '设备备注名（可选）',
                            'Device Name (optional)',
                          ),
                          hintText: s.t('例如：书房台式机 / 家里 NAS', 'e.g. Home PC'),
                          prefixIcon: const Icon(
                            Icons.computer_rounded,
                            size: 19,
                          ),
                        ),
                      ),
                    ],
                    if (statusMsg != null) ...[
                      const SizedBox(height: 12),
                      Container(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 12,
                          vertical: 10,
                        ),
                        decoration: BoxDecoration(
                          color: statusIsError
                              ? cs.errorContainer
                              : cs.primaryContainer,
                          borderRadius: BorderRadius.circular(12),
                        ),
                        child: Text(
                          statusMsg!,
                          style: tt.bodySmall?.copyWith(
                            color: statusIsError
                                ? cs.onErrorContainer
                                : cs.onPrimaryContainer,
                            height: 1.4,
                          ),
                        ),
                      ),
                    ],
                  ],
                ),
              ),
            ),
            actions: [
              TextButton(
                onPressed: () => Navigator.pop(ctx),
                child: Text(s.t('关闭', 'Close')),
              ),
              if (savedRoom != null)
                OutlinedButton.icon(
                  onPressed: savingDevice ||
                          targetChanged ||
                          macCtrl.text.trim().isEmpty
                      ? null
                      : () async {
                          final mac = macCtrl.text.trim();
                          final name = nameCtrl.text.trim().isNotEmpty
                              ? nameCtrl.text.trim()
                              : s.t('待唤醒主机', 'WoL Host');
                          final relay = relayIpCtrl.text.trim().isEmpty
                              ? null
                              : relayIpCtrl.text.trim();
                          final next = [
                            ...devices,
                            WolDevice(name: name, mac: mac, relayIp: relay),
                          ];
                          final ok = await persistDevices(next);
                          if (ctx.mounted && ok) {
                            nameCtrl.clear();
                          }
                        },
                  icon: const Icon(Icons.bookmark_add_outlined, size: 17),
                  label: Text(s.t('保存设备', 'Save')),
                ),
              FilledButton.icon(
                onPressed: wakingKey != null ||
                        targetChanged ||
                        macCtrl.text.trim().isEmpty
                    ? null
                    : () => triggerWake(
                          mac: macCtrl.text.trim(),
                          relayIp: relayIpCtrl.text.trim().isEmpty
                              ? null
                              : relayIpCtrl.text.trim(),
                          key: 'adhoc',
                        ),
                icon: wakingKey == 'adhoc'
                    ? SizedBox(
                        width: 14,
                        height: 14,
                        child: CircularProgressIndicator(
                          strokeWidth: 2,
                          color: cs.onPrimary,
                        ),
                      )
                    : const Icon(Icons.bolt_rounded, size: 17),
                label: Text(s.t('发送唤醒', 'Wake Now')),
              ),
            ],
          );
          },
        ),
      ),
    ),
  );
}
