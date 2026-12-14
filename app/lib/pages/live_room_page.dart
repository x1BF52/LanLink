import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';
import '../theme/md3_theme.dart';
import '../utils/ui_helpers.dart';
import '../widgets/common_card.dart';
import '../widgets/md3_motion.dart';
import '../widgets/port_test_dialog.dart';
import '../widgets/room_dialogs.dart';
import '../widgets/tun_helper.dart';
import '../widgets/update_dialog.dart';
import '../widgets/wol_dialog.dart';

/// Dedicated full-viewport Live Room page — appears dynamically in the nav bar ONLY while connected.
/// Keeps a compact top session bar pinned while giving ~80% of the screen to a searchable,
/// filterable, responsive squad member grid that handles both 2 friends and 50+ players effortlessly.
class LiveRoomPage extends StatefulWidget {
  const LiveRoomPage({super.key, required this.controller});

  final AppController controller;

  @override
  State<LiveRoomPage> createState() => _LiveRoomPageState();
}

class _LiveRoomPageState extends State<LiveRoomPage> {
  final TextEditingController _searchCtrl = TextEditingController();
  String _searchQuery = '';
  String _routeFilter = 'all'; // 'all' | 'p2p' | 'relay'
  String? _runningActionKey;

  // Hidden peer-poke tap burst state (zero visible text hints — discovered organically).
  final Map<String, List<DateTime>> _peerTapBursts = <String, List<DateTime>>{};
  final Map<String, DateTime> _peerPokeCooldownUntil = <String, DateTime>{};
  String? _bouncingPeerIp;
  Timer? _bounceResetTimer;

  @override
  void dispose() {
    _bounceResetTimer?.cancel();
    _peerTapBursts.clear();
    _peerPokeCooldownUntil.clear();
    _searchCtrl.dispose();
    super.dispose();
  }

  void _triggerAvatarBounce(String ip) {
    _bounceResetTimer?.cancel();
    if (mounted) {
      setState(() => _bouncingPeerIp = ip);
    }
    _bounceResetTimer = Timer(const Duration(milliseconds: 140), () {
      if (mounted && _bouncingPeerIp == ip) {
        setState(() => _bouncingPeerIp = null);
      }
    });
  }

  Future<void> _handleHiddenPeerTap(PeerInfo p) async {
    if (p.isSelf || p.virtualIp.isEmpty) return;
    final c = widget.controller;
    final snap = c.snapshot;
    if (!snap.session.isConnected || snap.session.mode != 'tun') return;

    final now = DateTime.now();
    _triggerAvatarBounce(p.virtualIp);

    // Opportunistically prune expired bursts / cooldowns so maps never grow unbounded.
    if (_peerTapBursts.length > 32) {
      _peerTapBursts.removeWhere(
        (ip, list) =>
            ip != p.virtualIp &&
            (list.isEmpty || now.difference(list.last).inSeconds > 10),
      );
    }
    if (_peerPokeCooldownUntil.length > 32) {
      _peerPokeCooldownUntil.removeWhere((_, until) => !until.isAfter(now));
    }

    final cooldownEnd = _peerPokeCooldownUntil[p.virtualIp];
    if (cooldownEnd != null && now.isBefore(cooldownEnd)) {
      return;
    }

    final bucket = _peerTapBursts.putIfAbsent(p.virtualIp, () => <DateTime>[]);
    bucket.removeWhere((t) => now.difference(t).inMilliseconds > 2200);
    bucket.add(now);

    if (bucket.length < 5) {
      return;
    }
    bucket.clear();
    _peerPokeCooldownUntil[p.virtualIp] = now.add(const Duration(seconds: 5));
    unawaited(HapticFeedback.mediumImpact());

    try {
      await c.pokePeer(
        targetIp: p.virtualIp,
        sessionId:
            snap.session.sessionId.isNotEmpty ? snap.session.sessionId : null,
      );
      if (mounted) {
        final rawName =
            p.hostname.trim().isNotEmpty ? p.hostname.trim() : p.virtualIp;
        final safeName = rawName.length > 18
            ? '${rawName.substring(0, 18)}…'
            : rawName;
        context.showToast(
          c.strings.t('👆 戳了「$safeName」一下', '👆 Nudged "$safeName"'),
        );
      }
    } catch (_) {
      // Keep the easter egg silent & non-intrusive on transient errors.
    }
  }

  List<PeerInfo> _filteredAndSortedPeers(
    List<PeerInfo> raw,
    String hostVirtualIp,
  ) {
    final effectiveFilter = raw.length >= 4 ? _routeFilter : 'all';
    final q = _searchQuery.trim().toLowerCase();
    final filtered = raw.where((p) {
      if (effectiveFilter == 'p2p' && !p.isSelf && p.routeType != 'p2p') {
        return false;
      }
      if (effectiveFilter == 'relay' && !p.isSelf && p.routeType == 'p2p') {
        return false;
      }
      if (q.isNotEmpty) {
        final matchName = p.hostname.toLowerCase().contains(q);
        final matchIp = p.virtualIp.toLowerCase().contains(q);
        if (!matchName && !matchIp) return false;
      }
      return true;
    }).toList();

    filtered.sort((a, b) {
      final aHost = hostVirtualIp.isNotEmpty && a.virtualIp == hostVirtualIp;
      final bHost = hostVirtualIp.isNotEmpty && b.virtualIp == hostVirtualIp;
      // Host always appears first; self appears immediately second when joining as a client.
      if (aHost != bHost) return aHost ? -1 : 1;
      if (a.isSelf != b.isSelf) return a.isSelf ? -1 : 1;
      final la = a.latencyMs ?? 9999.0;
      final lb = b.latencyMs ?? 9999.0;
      final latCmp = la.compareTo(lb);
      if (latCmp != 0) return latCmp;
      final nameCmp =
          a.hostname.toLowerCase().compareTo(b.hostname.toLowerCase());
      if (nameCmp != 0) return nameCmp;
      return a.virtualIp.compareTo(b.virtualIp);
    });
    return filtered;
  }

  @override
  Widget build(BuildContext context) {
    final c = widget.controller;
    final snap = c.snapshot;
    final session = snap.session;
    final allPlayers = snap.playerPeers;
    final visiblePlayers =
        _filteredAndSortedPeers(allPlayers, session.hostVirtualIp);

    return LayoutBuilder(
      builder: (outerCtx, outerBox) {
        final isCompact = outerBox.maxWidth < 600;
        final hPad = isCompact ? 14.0 : 24.0;
        return Padding(
          padding: EdgeInsets.fromLTRB(hPad, 8, hPad, isCompact ? 8 : 12),
          child: Center(
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 980),
              child: LayoutBuilder(
                builder: (ctx, box) {
              // On very short viewports (e.g. 560x420 min window), allow whole-page vertical scroll
              // instead of squeezing the members panel below 0px and triggering overflow stripes.
              final compactHeight = box.maxHeight < 420;
              final headerItems = <Widget>[
                if (snap.sessions.length >= 2) ...[
                  _buildMultiSessionBar(context, snap),
                  const SizedBox(height: 10),
                ],
                _buildCompactSessionBar(context, snap),
                Md3FadeSlideReveal(
                  visible: session.ipConflictWarning != null,
                  child: Padding(
                    padding: const EdgeInsets.only(top: 10),
                    child: _buildIpConflictBar(
                      context,
                      session.ipConflictWarning ?? '',
                      isHost: session.role == 'host',
                    ),
                  ),
                ),
                Md3FadeSlideReveal(
                  visible: session.configDirtyReason != null,
                  child: Padding(
                    padding: const EdgeInsets.only(top: 10),
                    child: _buildConfigDirtyBar(
                      context,
                      session.configDirtyReason ?? '',
                    ),
                  ),
                ),
                Md3FadeSlideReveal(
                  visible: snap.diagnostics.proxyTunDetected &&
                      !session.forceRelay &&
                      allPlayers.any((p) => !p.isSelf && p.routeType != 'p2p'),
                  child: Padding(
                    padding: const EdgeInsets.only(top: 10),
                    child: _buildProxyTunRelayTip(context),
                  ),
                ),
                Builder(
                  builder: (ctx) {
                    PeerInfo? worstLossyUdp;
                    for (final p in allPlayers) {
                      if (p.isSelf || p.routeType != 'p2p') continue;
                      final proto = p.tunnelProto.toLowerCase();
                      final isUdp = proto.contains('udp') ||
                          proto.contains('wg') ||
                          proto.contains('quic');
                      final lr = p.lossRate ?? 0.0;
                      if (isUdp && lr >= 5.0) {
                        if (worstLossyUdp == null ||
                            lr > (worstLossyUdp.lossRate ?? 0.0)) {
                          worstLossyUdp = p;
                        }
                      }
                    }
                    final showRelayBar =
                        session.forceRelay || worstLossyUdp != null;
                    return Md3FadeSlideReveal(
                      visible: showRelayBar,
                      child: Padding(
                        padding: const EdgeInsets.only(top: 10),
                        child: _buildUdpRelayFallbackBar(
                          ctx,
                          session,
                          worstLossyUdp,
                        ),
                      ),
                    );
                  },
                ),
                Md3FadeSlideReveal(
                  visible: (snap.broadcastRelay.enabled &&
                          (snap.broadcastRelay.ownerSessionId == null ||
                              snap.broadcastRelay.ownerSessionId ==
                                  session.sessionId)) ||
                      snap.adapters.any(
                        (a) =>
                            a.enabled &&
                            (a.ownerSessionId == null ||
                                a.ownerSessionId == session.sessionId),
                      ),
                  child: Padding(
                    padding: const EdgeInsets.only(top: 10),
                    child: _buildActiveAddonStrip(context, snap),
                  ),
                ),
                const SizedBox(height: 12),
              ];

              if (compactHeight) {
                return SingleChildScrollView(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      ...headerItems,
                      SizedBox(
                        height: 280,
                        child: _buildMembersPanel(
                          context,
                          snap,
                          allPlayers: allPlayers,
                          visiblePlayers: visiblePlayers,
                        ),
                      ),
                    ],
                  ),
                );
              }

              return Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  ...headerItems,
                  Expanded(
                    child: _buildMembersPanel(
                      context,
                      snap,
                      allPlayers: allPlayers,
                      visiblePlayers: visiblePlayers,
                    ),
                  ),
                ],
              );
            },
          ),
        ),
      ),
        );
      },
    );
  }

  Widget _buildIpConflictBar(
    BuildContext context,
    String warning, {
    required bool isHost,
  }) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    return CommonCard(
      color: cs.errorContainer,
      borderColor: cs.error.withValues(alpha: 0.5),
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
      child: LayoutBuilder(
        builder: (ctx, box) {
          final isCompact = box.maxWidth < 380;
          final switchBtn = isHost
              ? FilledButton.tonalIcon(
                  style: FilledButton.styleFrom(
                    visualDensity: VisualDensity.compact,
                  ),
                  onPressed: c.busy
                      ? null
                      : () async {
                          try {
                            await c.switchActiveRoleToClient();
                            if (context.mounted) {
                              context.showToast(
                                s.t(
                                  '已切为加入者并重新分配虚拟 IP',
                                  'Switched to Client & reconnected',
                                ),
                              );
                            }
                          } catch (e) {
                            if (context.mounted) {
                              context.showToast(e.toString());
                            }
                          }
                        },
                  icon: const Icon(Icons.person_add_alt_1_rounded, size: 16),
                  label: Text(s.t('切为加入者重连', 'Switch to Client')),
                )
              : null;
          final infoRow = Row(
            children: [
              Icon(
                Icons.warning_amber_rounded,
                size: 20,
                color: cs.onErrorContainer,
              ),
              const SizedBox(width: 10),
              Expanded(
                child: Text(
                  warning,
                  style: tt.bodySmall?.copyWith(
                    color: cs.onErrorContainer,
                    fontWeight: FontWeight.w600,
                  ),
                ),
              ),
            ],
          );
          if (isCompact && switchBtn != null) {
            return Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                infoRow,
                const SizedBox(height: 8),
                Align(alignment: Alignment.centerRight, child: switchBtn),
              ],
            );
          }
          return Row(
            children: [
              Expanded(child: infoRow),
              if (switchBtn != null) ...[
                const SizedBox(width: 10),
                switchBtn,
              ],
            ],
          );
        },
      ),
    );
  }

  Widget _buildConfigDirtyBar(BuildContext context, String reason) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    return CommonCard(
      color: cs.secondaryContainer.withValues(alpha: 0.65),
      borderColor: cs.primary.withValues(alpha: 0.4),
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
      child: LayoutBuilder(
        builder: (ctx, box) {
          final isCompact = box.maxWidth < 380;
          final reconnectBtn = FilledButton.tonalIcon(
            style: FilledButton.styleFrom(visualDensity: VisualDensity.compact),
            onPressed: c.busy
                ? null
                : () async {
                    try {
                      if (c.snapshot.isRunningTemporaryRoom) {
                        await c.switchNetworkMode(c.snapshot.session.mode);
                      } else {
                        await c.startActiveRoom();
                      }
                      if (context.mounted) {
                        context.showToast(
                          s.t('已重连并应用最新配置', 'Reconnected with updated settings'),
                        );
                      }
                    } catch (e) {
                      if (context.mounted) context.showToast(e.toString());
                    }
                  },
            icon: const Icon(Icons.refresh_rounded, size: 16),
            label: Text(s.t('立即重连生效', 'Reconnect')),
          );
          final infoRow = Row(
            children: [
              Icon(Icons.sync_problem_rounded, size: 18, color: cs.primary),
              const SizedBox(width: 8),
              Expanded(
                child: Text(
                  s.t(
                    '$reason，需要重连一次才能生效。',
                    '$reason — reconnect to apply changes.',
                  ),
                  style: tt.bodySmall?.copyWith(
                    color: cs.onSecondaryContainer,
                    fontWeight: FontWeight.w500,
                  ),
                ),
              ),
            ],
          );
          if (isCompact) {
            return Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                infoRow,
                const SizedBox(height: 8),
                Align(alignment: Alignment.centerRight, child: reconnectBtn),
              ],
            );
          }
          return Row(
            children: [
              Expanded(child: infoRow),
              const SizedBox(width: 8),
              reconnectBtn,
            ],
          );
        },
      ),
    );
  }

  Future<void> _showAddConcurrentRoomDialog(BuildContext context) {
    return showAddConcurrentRoomDialog(context, widget.controller);
  }

  /// Compact multi-room switcher strip — appears when >= 2 rooms are connected concurrently
  /// on Desktop. Uses concise room chips inside a wrapping layout so up to 4 rooms never
  /// clip or get stuck behind an unscrollable horizontal bar.
  Widget _buildMultiSessionBar(BuildContext context, AppSnapshot snap) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final focusedId = snap.focusedSessionId ?? snap.session.sessionId;

    return CommonCard(
      color: cs.surfaceContainerLow,
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
      radius: 14,
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.center,
        children: [
          Icon(Icons.hub_outlined, size: 17, color: cs.primary),
          const SizedBox(width: 8),
          Expanded(
            child: Wrap(
              spacing: 8,
              runSpacing: 6,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                for (final entry in snap.sessions)
                  Builder(
                    builder: (ctx) {
                      final isFocused = entry.sessionId == focusedId;
                      final label = entry.label.isNotEmpty
                          ? entry.label
                          : entry.session.roomName;
                      final vip = entry.session.virtualIp;
                      final tip = vip.isNotEmpty ? '$label ($vip)' : label;
                      return Tooltip(
                        message: tip,
                        child: Material(
                          color: isFocused
                              ? cs.primaryContainer
                              : cs.surfaceContainerHigh,
                          shape: RoundedRectangleBorder(
                            borderRadius: BorderRadius.circular(20),
                            side: BorderSide(
                              color: isFocused
                                  ? cs.primary.withValues(alpha: 0.45)
                                  : cs.outlineVariant.withValues(alpha: 0.4),
                            ),
                          ),
                          child: InkWell(
                            borderRadius: BorderRadius.circular(20),
                            onTap: isFocused
                                ? null
                                : () async {
                                    try {
                                      await c.focusSession(entry.sessionId);
                                    } catch (e) {
                                      if (context.mounted) {
                                        context.showToast(e.toString());
                                      }
                                    }
                                  },
                            child: Padding(
                              padding: const EdgeInsets.fromLTRB(10, 5, 6, 5),
                              child: Row(
                                mainAxisSize: MainAxisSize.min,
                                children: [
                                  Container(
                                    width: 7,
                                    height: 7,
                                    decoration: BoxDecoration(
                                      shape: BoxShape.circle,
                                      color: entry.session.isConnected
                                          ? (Theme.of(context).brightness ==
                                                  Brightness.dark
                                              ? const Color(0xFF3FB978)
                                              : const Color(0xFF22C55E))
                                          : cs.tertiary,
                                    ),
                                  ),
                                  const SizedBox(width: 6),
                                  ConstrainedBox(
                                    constraints: BoxConstraints(
                                      maxWidth:
                                          MediaQuery.sizeOf(ctx).width < 460
                                              ? 112
                                              : 168,
                                    ),
                                    child: Text(
                                      label,
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: tt.labelMedium?.copyWith(
                                        fontWeight: isFocused
                                            ? FontWeight.w700
                                            : FontWeight.w600,
                                        color: isFocused
                                            ? cs.onPrimaryContainer
                                            : cs.onSurface,
                                      ),
                                    ),
                                  ),
                                  const SizedBox(width: 4),
                                  InkWell(
                                    borderRadius: BorderRadius.circular(12),
                                    onTap: c.busy
                                        ? null
                                        : () async {
                                            try {
                                              await c.stopSession(
                                                sessionId: entry.sessionId,
                                              );
                                            } catch (e) {
                                              if (context.mounted) {
                                                context.showToast(e.toString());
                                              }
                                            }
                                          },
                                    child: Padding(
                                      padding: const EdgeInsets.all(2),
                                      child: Icon(
                                        Icons.close_rounded,
                                        size: 14,
                                        color: isFocused
                                            ? cs.onPrimaryContainer
                                            : cs.onSurfaceVariant,
                                      ),
                                    ),
                                  ),
                                ],
                              ),
                            ),
                          ),
                        ),
                      );
                    },
                  ),
                if (snap.supportsMultiSession && snap.sessions.length < 4)
                  Material(
                    color: cs.surfaceContainerHigh,
                    shape: RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(20),
                      side: BorderSide(
                        color: cs.outlineVariant.withValues(alpha: 0.45),
                      ),
                    ),
                    clipBehavior: Clip.antiAlias,
                    child: InkWell(
                      onTap: c.busy
                          ? null
                          : () => _showAddConcurrentRoomDialog(context),
                      child: Padding(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 10,
                          vertical: 5,
                        ),
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Icon(
                              Icons.add_rounded,
                              size: 15,
                              color: cs.primary,
                            ),
                            const SizedBox(width: 3),
                            Text(
                              s.t('多连', 'Add'),
                              style: tt.labelMedium?.copyWith(
                                fontWeight: FontWeight.w600,
                                color: cs.primary,
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                  ),
              ],
            ),
          ),
          const SizedBox(width: 8),
          TextButton(
            style: TextButton.styleFrom(
              tapTargetSize: MaterialTapTargetSize.shrinkWrap,
              minimumSize: const Size(0, 34),
              padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 0),
              foregroundColor: cs.error,
            ),
            onPressed: c.busy
                ? null
                : () async {
                    try {
                      await c.stopSession(stopAll: true);
                    } catch (e) {
                      if (context.mounted) context.showToast(e.toString());
                    }
                  },
            child: Text(s.t('全部断开', 'Disconnect All')),
          ),
        ],
      ),
    );
  }

  Widget _buildCompactSessionBar(BuildContext context, AppSnapshot snap) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final session = snap.session;
    final tunOn = c.isTunEnabled;
    final isClient = session.role == 'client';
    final isTempRoom = snap.isRunningTemporaryRoom;
    final roomTitle = snap.runningSavedRoom?.label ??
        (session.roomName.isNotEmpty
            ? s.t('临时房间 · ${session.roomName}', 'Temp · ${session.roomName}')
            : (snap.activeRoom?.label ?? '-'));

    final gameIpLabel = isClient
        ? (tunOn
            ? s.t('房主 IP', 'Host IP')
            : s.t('本机地址', 'Local Addr'))
        : s.t('房主 IP', 'Host IP');
    final gameIpValue = isClient
        ? (tunOn
            ? (session.hostVirtualIp.isNotEmpty ? session.hostVirtualIp : '-')
            : '127.0.0.1')
        : (session.virtualIp.isNotEmpty ? session.virtualIp : '-');

    final hostIpChip = _CopyIpChip(
      label: gameIpLabel,
      value: gameIpValue,
      tooltip: s.t('点击复制 $gameIpValue', 'Copy $gameIpValue'),
      onCopied: () {
        if (context.mounted) {
          context.showToast(
            s.t('已复制 $gameIpValue', 'Copied $gameIpValue'),
          );
        }
      },
    );

    final copyInviteBtn = FilledButton.icon(
      style: FilledButton.styleFrom(
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
        minimumSize: const Size(0, 40),
        padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 0),
      ),
      onPressed: () => copyFriendlyInviteMessage(context, c),
      icon: const Icon(Icons.copy_rounded, size: 16),
      label: Text(s.t('复制邀请口令', 'Copy Invite')),
    );

    final shareOptionsBtn = IconButton(
      tooltip: s.t('分享链接与选项', 'Share Link & Options'),
      visualDensity: VisualDensity.compact,
      onPressed: () => showShareInviteDialog(context, c),
      icon: const Icon(Icons.share_rounded, size: 18),
    );

    final portTestBtn = IconButton.filledTonal(
      tooltip: (!tunOn && isClient)
          ? s.t('测试本机转发端口', 'Test Local Forwarded Port')
          : s.t('测试端口连通性', 'Test Port Connectivity'),
      style: IconButton.styleFrom(
        fixedSize: const Size(40, 40),
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
      ),
      onPressed: () => showPortTestDialog(context, c, gameIpValue),
      icon: const Icon(Icons.troubleshoot_rounded, size: 18),
    );

    final forceRelayBtn = IconButton.filledTonal(
      tooltip: session.forceRelay
          ? s.t('当前强制中继（点击恢复 P2P 直连）', 'Forced relay active (click to restore P2P)')
          : s.t('主动切换为稳定中继模式', 'Force stable relay mode'),
      style: IconButton.styleFrom(
        fixedSize: const Size(40, 40),
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
        backgroundColor: session.forceRelay ? cs.primaryContainer : null,
        foregroundColor: session.forceRelay ? cs.onPrimaryContainer : null,
      ),
      onPressed: (!c.coreConnected || c.busy || !session.isConnected)
          ? null
          : () async {
              final nextForce = !session.forceRelay;
              try {
                await c.setSessionForceRelay(
                  nextForce,
                  sessionId:
                      session.sessionId.isNotEmpty ? session.sessionId : null,
                );
                if (context.mounted) {
                  context.showToast(
                    nextForce
                        ? s.t('已切换至稳定中继模式', 'Switched to stable relay mode')
                        : s.t('已恢复 P2P 直连模式', 'Restored P2P direct mode'),
                  );
                }
              } catch (e) {
                if (context.mounted) context.showToast(e.toString());
              }
            },
      icon: const Icon(Icons.swap_calls_rounded, size: 18),
    );

    final wolBtn = IconButton.filledTonal(
      tooltip: s.t('签名远程唤醒 (WoL)', 'Signed Wake-on-LAN'),
      style: IconButton.styleFrom(
        fixedSize: const Size(40, 40),
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
      ),
      onPressed: (!c.coreConnected || !session.isConnected)
          ? null
          : () => showWolWakeDialog(context, c),
      icon: const Icon(Icons.power_settings_new_rounded, size: 18),
    );

    final tunToggleRow = Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        Text(
          'TUN',
          style: tt.labelLarge?.copyWith(
            fontWeight: FontWeight.w700,
            color: tunOn ? cs.primary : cs.onSurfaceVariant,
          ),
        ),
        const SizedBox(width: 2),
        SizedBox(
          height: 26,
          child: FittedBox(
            fit: BoxFit.contain,
            child: Switch(
              value: tunOn,
              onChanged: (!c.coreConnected || c.busy)
                  ? null
                  : (v) => handleTunToggle(context, c, v),
            ),
          ),
        ),
      ],
    );

    final bookmarkTempBtn = isTempRoom
        ? IconButton(
            tooltip: s.t('收藏到常用房间', 'Save to Saved Rooms'),
            visualDensity: VisualDensity.compact,
            onPressed: (!c.coreConnected || c.busy)
                ? null
                : () async {
                    try {
                      final saved = await c.saveCurrentSessionAsRoom();
                      if (context.mounted) {
                        context.showToast(
                          s.t(
                            '已收藏为常用房间「${saved.label}」',
                            'Saved as "${saved.label}"',
                          ),
                        );
                      }
                    } catch (e) {
                      if (context.mounted) {
                        context.showToast(e.toString());
                      }
                    }
                  },
            icon: Icon(
              Icons.bookmark_add_outlined,
              size: 18,
              color: cs.primary,
            ),
          )
        : null;

    final metricBadges = <Widget>[
      TonalBadge(
        icon: Icons.tag_rounded,
        label: session.roomName.isEmpty ? '-' : session.roomName,
      ),
      _LiveUptimeBadge(
        startedAtIso: session.startedAt,
        active: session.isConnected,
      ),
      TonalBadge(
        icon: Icons.swap_vert_rounded,
        label:
            '↑${formatCompactBytes(session.totalTxBytes)} ↓${formatCompactBytes(session.totalRxBytes)}',
      ),
      Builder(
        builder: (_) {
          final hasRemotePeer =
              snap.peers.any((p) => !p.isSelf && !p.isPublicServer);
          final startedAt = session.startedAt != null
              ? DateTime.tryParse(session.startedAt!)
              : null;
          final stalledNoNode = session.connectedRelayRttMs == null &&
              session.connectedRelayName == null &&
              !hasRemotePeer &&
              startedAt != null &&
              DateTime.now().difference(startedAt).inSeconds >= 10;
          return TonalBadge(
            icon: session.connectedRelayRttMs != null
                ? Icons.cloud_done_rounded
                : (stalledNoNode
                    ? Icons.cloud_off_rounded
                    : Icons.cloud_sync_rounded),
            backgroundColor: session.connectedRelayRttMs != null
                ? cs.primaryContainer
                : (stalledNoNode
                    ? cs.errorContainer
                    : cs.surfaceContainerHighest),
            foregroundColor: session.connectedRelayRttMs != null
                ? cs.onPrimaryContainer
                : (stalledNoNode
                    ? cs.onErrorContainer
                    : cs.onSurfaceVariant),
            label: session.connectedRelayRttMs != null
                ? '${s.t('节点', 'Node')} ${session.connectedRelayRttMs!.toStringAsFixed(0)} ms'
                : (stalledNoNode
                    ? s.t('等待节点响应', 'Node Unreachable')
                    : s.t('连接节点中', 'Connecting…')),
          );
        },
      ),
      if (session.forceRelay)
        TonalBadge(
          icon: Icons.swap_calls_rounded,
          backgroundColor: cs.primaryContainer,
          foregroundColor: cs.onPrimaryContainer,
          label: s.t('强制中继', 'Relay Only'),
        ),
      if (session.subnetAvoidedConflict)
        TonalBadge(
          icon: Icons.auto_fix_high_rounded,
          backgroundColor: cs.tertiaryContainer,
          foregroundColor: cs.onTertiaryContainer,
          label: s.t('已避让冲突网段', 'Subnet adjusted'),
        ),
      if (c.isProMode && session.proxyNetworks.isNotEmpty)
        TonalBadge(
          icon: Icons.hub_outlined,
          backgroundColor: cs.secondaryContainer,
          foregroundColor: cs.onSecondaryContainer,
          label: s.t(
            '共享子网 ×${session.proxyNetworks.length}',
            'LAN GW ×${session.proxyNetworks.length}',
          ),
        ),
      if (c.isProMode && session.acceptRoutes.isNotEmpty)
        TonalBadge(
          icon: Icons.alt_route_rounded,
          backgroundColor: cs.secondaryContainer,
          foregroundColor: cs.onSecondaryContainer,
          label: s.t(
            '远端网段 ×${session.acceptRoutes.length}',
            'Routes ×${session.acceptRoutes.length}',
          ),
        ),
      if (c.isProMode && session.allowWolRelay)
        TonalBadge(
          icon: Icons.power_settings_new_rounded,
          backgroundColor: cs.tertiaryContainer,
          foregroundColor: cs.onTertiaryContainer,
          label: s.t('WoL 代发中', 'WoL Relay'),
        ),
    ];

    final discoveredRoutes =
        c.isProMode ? session.discoveredRoutes : const <DiscoveredRoute>[];
    final simpleDiscoveredHint =
        (!c.isProMode && session.discoveredRoutes.isNotEmpty)
            ? Padding(
                padding: const EdgeInsets.only(top: 8),
                child: Row(
                  children: [
                    Icon(
                      Icons.hub_outlined,
                      size: 14,
                      color: cs.onSurfaceVariant,
                    ),
                    const SizedBox(width: 6),
                    Expanded(
                      child: Text(
                        s.t(
                          '房内共享了 ${session.discoveredRoutes.length} 个局域网设备/网段，在「设置」开启专业组网可查看并放行。',
                          '${session.discoveredRoutes.length} shared LAN route(s) available. Enable Pro Network in Settings to view.',
                        ),
                        style: tt.labelSmall?.copyWith(
                          color: cs.onSurfaceVariant,
                        ),
                      ),
                    ),
                  ],
                ),
              )
            : null;
    final discoveredStrip = discoveredRoutes.isEmpty
        ? simpleDiscoveredHint
        : Padding(
            padding: const EdgeInsets.only(top: 8),
            child: Wrap(
              spacing: 6,
              runSpacing: 6,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                Text(
                  s.t('远端共享：', 'Shared LAN:'),
                  style: tt.labelSmall?.copyWith(
                    color: cs.onSurfaceVariant,
                    fontWeight: FontWeight.w600,
                  ),
                ),
                for (final route in discoveredRoutes)
                  FilterChip(
                    showCheckmark: route.accepted,
                    visualDensity: VisualDensity.compact,
                    selected: route.accepted,
                    avatar: route.conflictsLocal && !route.accepted
                        ? Icon(
                            Icons.warning_amber_rounded,
                            size: 15,
                            color: cs.error,
                          )
                        : Icon(
                            route.isSingleHost
                                ? Icons.computer_rounded
                                : Icons.hub_outlined,
                            size: 15,
                          ),
                    label: Text(
                      '${route.displayTarget}${route.peerHostname.isNotEmpty ? " (${route.peerHostname})" : ""}${route.conflictsLocal && !route.accepted ? s.t(" · 冲突", " · Conflict") : ""}',
                      style: const TextStyle(fontSize: 11.5),
                    ),
                    onSelected: (!c.coreConnected || c.busy)
                        ? null
                        : (sel) async {
                            if (sel && route.conflictsLocal) {
                              context.showToast(
                                s.t(
                                  '${route.cidr} 与本机局域网冲突，请让分享端配置防冲突映射网段',
                                  '${route.cidr} overlaps your local LAN; ask host to configure mapped_cidr',
                                ),
                              );
                              return;
                            }
                            try {
                              await c.toggleAcceptRoute(
                                cidr: route.cidr,
                                accept: sel,
                                sessionId: session.sessionId.isNotEmpty
                                    ? session.sessionId
                                    : null,
                              );
                              if (context.mounted) {
                                context.showToast(
                                  sel
                                      ? s.t(
                                          '已一键放行 ${route.displayTarget}',
                                          'Accepted route ${route.displayTarget}',
                                        )
                                      : s.t(
                                          '已取消放行 ${route.displayTarget}',
                                          'Removed route ${route.displayTarget}',
                                        ),
                                );
                              }
                            } catch (e) {
                              if (context.mounted) {
                                context.showToast(e.toString());
                              }
                            }
                          },
                  ),
              ],
            ),
          );

    final metricsStrip = SingleChildScrollView(
      scrollDirection: Axis.horizontal,
      child: Row(
        children: [
          for (var i = 0; i < metricBadges.length; i++) ...[
            if (i > 0) const SizedBox(width: 6),
            metricBadges[i],
          ],
        ],
      ),
    );

    final metricsWrap = Wrap(
      spacing: 6,
      runSpacing: 6,
      children: metricBadges,
    );

    return CommonCard(
      selected: true,
      padding: const EdgeInsets.fromLTRB(16, 12, 16, 10),
      child: LayoutBuilder(
        builder: (ctx, box) {
          final isWideBar = box.maxWidth >= 680;

          if (isWideBar) {
            // Symmetric 2-row desktop header: zero 2-row <-> 3-row bounce, balanced left & right!
            return Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                // Row 1: Room identity (left) + Host IP & Invite actions (right)
                Row(
                  children: [
                    Md3PulseDot(
                      active: session.isConnected || session.isStarting,
                      color: cs.primary,
                    ),
                    const SizedBox(width: 8),
                    Expanded(
                      child: Row(
                        children: [
                          Flexible(
                            child: Text(
                              roomTitle,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: tt.titleMedium?.copyWith(
                                fontWeight: FontWeight.w700,
                              ),
                            ),
                          ),
                          const SizedBox(width: 8),
                          TonalBadge(
                            backgroundColor: cs.secondaryContainer,
                            foregroundColor: cs.onSecondaryContainer,
                            label: isClient
                                ? s.t('加入者', 'Client')
                                : s.t('房主', 'Host'),
                          ),
                          if (bookmarkTempBtn != null) ...[
                            const SizedBox(width: 2),
                            bookmarkTempBtn,
                          ],
                          if (session.isStarting || c.busy) ...[
                            const SizedBox(width: 8),
                            SizedBox(
                              width: 14,
                              height: 14,
                              child: CircularProgressIndicator(
                                strokeWidth: 2,
                                color: cs.primary,
                              ),
                            ),
                          ],
                        ],
                      ),
                    ),
                    const SizedBox(width: 10),
                    hostIpChip,
                    const SizedBox(width: 4),
                    shareOptionsBtn,
                    const SizedBox(width: 4),
                    copyInviteBtn,
                  ],
                ),
                const SizedBox(height: 8),
                // Row 2: Live metrics (left) + Port Test & TUN toggle (right)
                Row(
                  children: [
                    Expanded(child: metricsStrip),
                    const SizedBox(width: 10),
                    if (c.isProMode) ...[
                      wolBtn,
                      const SizedBox(width: 6),
                    ],
                    forceRelayBtn,
                    const SizedBox(width: 6),
                    portTestBtn,
                    const SizedBox(width: 6),
                    tunToggleRow,
                  ],
                ),
                if (discoveredStrip != null) discoveredStrip,
              ],
            );
          }

          // Narrow / vertical companion strip layout (< 580px): gracefully stacked, zero overflow!
          return Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Row(
                children: [
                  Md3PulseDot(
                    active: session.isConnected || session.isStarting,
                    color: cs.primary,
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Text(
                      roomTitle,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: tt.titleMedium?.copyWith(
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                  ),
                  const SizedBox(width: 6),
                  TonalBadge(
                    backgroundColor: cs.secondaryContainer,
                    foregroundColor: cs.onSecondaryContainer,
                    label: isClient
                        ? s.t('加入者', 'Client')
                        : s.t('房主', 'Host'),
                  ),
                  if (bookmarkTempBtn != null) bookmarkTempBtn,
                ],
              ),
              const SizedBox(height: 10),
              // Row 2: Host IP copy chip (left) + TUN quick switch (right)
              Row(
                mainAxisAlignment: MainAxisAlignment.spaceBetween,
                children: [
                  Flexible(child: hostIpChip),
                  const SizedBox(width: 8),
                  tunToggleRow,
                ],
              ),
              const SizedBox(height: 10),
              // Row 3: Full-width Invite CTA + uncluttered mobile overflow menu (< 460px)
              // or inline quick action buttons (460..679px).
              if (box.maxWidth < 460)
                Row(
                  children: [
                    Expanded(child: copyInviteBtn),
                    const SizedBox(width: 8),
                    portTestBtn,
                    const SizedBox(width: 6),
                    PopupMenuButton<String>(
                      tooltip: s.t('更多房间操作', 'More Room Actions'),
                      style: IconButton.styleFrom(
                        fixedSize: const Size(40, 40),
                        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                        backgroundColor: session.forceRelay
                            ? cs.primaryContainer
                            : cs.secondaryContainer,
                        foregroundColor: session.forceRelay
                            ? cs.onPrimaryContainer
                            : cs.onSecondaryContainer,
                      ),
                      icon: const Icon(Icons.more_horiz_rounded, size: 20),
                      onSelected: (action) async {
                        if (action == 'share') {
                          await showShareInviteDialog(context, c);
                        } else if (action == 'force_relay') {
                          final nextForce = !session.forceRelay;
                          try {
                            await c.setSessionForceRelay(
                              nextForce,
                              sessionId: session.sessionId.isNotEmpty
                                  ? session.sessionId
                                  : null,
                            );
                            if (context.mounted) {
                              context.showToast(
                                nextForce
                                    ? s.t(
                                        '已切换至稳定中继模式',
                                        'Switched to stable relay mode',
                                      )
                                    : s.t(
                                        '已恢复 P2P 直连模式',
                                        'Restored P2P direct mode',
                                      ),
                              );
                            }
                          } catch (e) {
                            if (context.mounted) {
                              context.showToast(e.toString());
                            }
                          }
                        } else if (action == 'wol') {
                          await showWolWakeDialog(context, c);
                        }
                      },
                      itemBuilder: (_) => [
                        PopupMenuItem<String>(
                          value: 'share',
                          child: Row(
                            children: [
                              const Icon(Icons.share_rounded, size: 18),
                              const SizedBox(width: 10),
                              Text(s.t('分享链接与选项', 'Share Link & Options')),
                            ],
                          ),
                        ),
                        PopupMenuItem<String>(
                          value: 'force_relay',
                          enabled: c.coreConnected &&
                              !c.busy &&
                              session.isConnected,
                          child: Row(
                            children: [
                              Icon(
                                Icons.swap_calls_rounded,
                                size: 18,
                                color:
                                    session.forceRelay ? cs.primary : null,
                              ),
                              const SizedBox(width: 10),
                              Flexible(
                                child: Text(
                                  session.forceRelay
                                      ? s.t('恢复 P2P 直连', 'Restore P2P Direct')
                                      : s.t('切为稳定中继', 'Force Stable Relay'),
                                ),
                              ),
                              if (session.forceRelay) ...[
                                const SizedBox(width: 8),
                                Icon(
                                  Icons.check_rounded,
                                  size: 16,
                                  color: cs.primary,
                                ),
                              ],
                            ],
                          ),
                        ),
                        if (c.isProMode)
                          PopupMenuItem<String>(
                            value: 'wol',
                            enabled: c.coreConnected && session.isConnected,
                            child: Row(
                              children: [
                                const Icon(
                                  Icons.power_settings_new_rounded,
                                  size: 18,
                                ),
                                const SizedBox(width: 10),
                                Text(s.t('远程唤醒 (WoL)', 'Wake-on-LAN')),
                              ],
                            ),
                          ),
                      ],
                    ),
                  ],
                )
              else
                Row(
                  children: [
                    Expanded(child: copyInviteBtn),
                    const SizedBox(width: 8),
                    if (c.isProMode) ...[
                      wolBtn,
                      const SizedBox(width: 4),
                    ],
                    forceRelayBtn,
                    const SizedBox(width: 4),
                    portTestBtn,
                    const SizedBox(width: 2),
                    shareOptionsBtn,
                  ],
                ),
              const SizedBox(height: 10),
              // Row 4: Compact horizontal strip when > 4 badges on phone so Pro metrics don't
              // push the player grid off-screen; clean wrapping otherwise.
              (box.maxWidth < 460 && metricBadges.length > 4)
                  ? metricsStrip
                  : metricsWrap,
              if (discoveredStrip != null) discoveredStrip,
            ],
          );
        },
      ),
    );
  }

  Widget _buildProxyTunRelayTip(BuildContext context) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    return CommonCard(
      color: cs.tertiaryContainer.withValues(alpha: 0.45),
      borderColor: cs.tertiary.withValues(alpha: 0.35),
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
      child: LayoutBuilder(
        builder: (ctx, box) {
          final guideBtn = TextButton.icon(
            style: TextButton.styleFrom(visualDensity: VisualDensity.compact),
            onPressed: () => showProxyTunGuideDialog(context, c),
            icon: const Icon(Icons.help_outline_rounded, size: 16),
            label: Text(s.t('共存指南', 'Guide')),
          );
          final infoRow = Row(
            children: [
              Icon(Icons.alt_route_rounded, size: 18, color: cs.tertiary),
              const SizedBox(width: 8),
              Expanded(
                child: Text(
                  s.t(
                    '检测到代理 TUN，部分成员正走中继。',
                    'Proxy TUN detected; some peers are relayed.',
                  ),
                  style: tt.bodySmall?.copyWith(
                    color: cs.onTertiaryContainer,
                    fontWeight: FontWeight.w500,
                  ),
                ),
              ),
            ],
          );
          if (box.maxWidth < 380) {
            return Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                infoRow,
                const SizedBox(height: 4),
                Align(alignment: Alignment.centerRight, child: guideBtn),
              ],
            );
          }
          return Row(
            children: [
              Expanded(child: infoRow),
              const SizedBox(width: 8),
              guideBtn,
            ],
          );
        },
      ),
    );
  }

  /// Shown ONLY when force-relay fallback is active OR a direct UDP P2P peer has >= 5% packet loss.
  Widget _buildUdpRelayFallbackBar(
    BuildContext context,
    ActiveSessionInfo session,
    PeerInfo? worstLossyUdp,
  ) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final forced = session.forceRelay;
    final lossPct = (worstLossyUdp?.lossRate ?? 0.0).toStringAsFixed(0);
    final peerName = worstLossyUdp?.hostname ?? '';

    return CommonCard(
      color: forced
          ? cs.secondaryContainer.withValues(alpha: 0.52)
          : cs.errorContainer.withValues(alpha: 0.45),
      borderColor: forced
          ? cs.secondary.withValues(alpha: 0.35)
          : cs.error.withValues(alpha: 0.35),
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
      child: LayoutBuilder(
        builder: (ctx, box) {
          final actionBtn = FilledButton.tonal(
            style: FilledButton.styleFrom(
              visualDensity: VisualDensity.compact,
              padding: const EdgeInsets.symmetric(horizontal: 12),
            ),
            onPressed: c.busy
                ? null
                : () async {
                    try {
                      await c.setSessionForceRelay(
                        !forced,
                        sessionId: session.sessionId.isNotEmpty
                            ? session.sessionId
                            : null,
                      );
                      if (context.mounted) {
                        context.showToast(
                          !forced
                              ? s.t('已切换稳定中继模式', 'Switched to stable relay')
                              : s.t('已恢复 P2P 直连模式', 'Restored P2P direct mode'),
                        );
                      }
                    } catch (e) {
                      if (context.mounted) context.showToast(e.toString());
                    }
                  },
            child: Text(
              forced
                  ? s.t('恢复直连', 'Restore P2P')
                  : s.t('立即切中继', 'Use Relay'),
            ),
          );
          final infoRow = Row(
            children: [
              Icon(
                forced
                    ? Icons.swap_calls_rounded
                    : Icons.signal_wifi_bad_rounded,
                size: 18,
                color: forced ? cs.secondary : cs.error,
              ),
              const SizedBox(width: 8),
              Expanded(
                child: Text(
                  forced
                      ? (session.forceRelayReason ??
                          s.t(
                            '已切换至中继模式',
                            'Switched to relay mode',
                          ))
                      : s.t(
                          '与「$peerName」UDP 直连丢包 $lossPct%',
                          'Direct UDP loss $lossPct% to $peerName',
                        ),
                  style: tt.bodySmall?.copyWith(
                    color:
                        forced ? cs.onSecondaryContainer : cs.onErrorContainer,
                    fontWeight: FontWeight.w500,
                  ),
                ),
              ),
            ],
          );
          if (box.maxWidth < 380) {
            return Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                infoRow,
                const SizedBox(height: 6),
                Align(alignment: Alignment.centerRight, child: actionBtn),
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
    );
  }

  /// Slim strip shown ONLY when LAN Broadcast Relay or any optional game adapter is active.
  /// Displays auto-sniffed Minecraft Java random-port LAN worlds with 1-click copy fallback!
  Widget _buildActiveAddonStrip(BuildContext context, AppSnapshot snap) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final relay = snap.broadcastRelay;
    final relayForThisRoom = relay.enabled &&
        (relay.ownerSessionId == null ||
            relay.ownerSessionId == snap.session.sessionId);
    final activeAdapters = snap.adapters
        .where(
          (a) =>
              a.enabled &&
              (a.ownerSessionId == null ||
                  a.ownerSessionId == snap.session.sessionId),
        )
        .toList();

    return CommonCard(
      color: cs.surfaceContainerLow,
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Wrap(
            spacing: 12,
            runSpacing: 8,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              if (relayForThisRoom)
                Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Icon(Icons.campaign_outlined, size: 17, color: cs.primary),
                    const SizedBox(width: 6),
                    Flexible(
                      child: Text(
                        relay.lastActivity,
                        style: tt.bodySmall?.copyWith(
                          color: cs.onSurface,
                          fontFeatures: kTabularFigures,
                        ),
                      ),
                    ),
                  ],
                ),
              for (final adapter in activeAdapters)
                Wrap(
                  spacing: 8,
                  runSpacing: 6,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  children: [
                    Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Icon(Icons.extension_outlined, size: 17, color: cs.primary),
                        const SizedBox(width: 6),
                        Flexible(
                          child: Text(
                            s.isZh ? adapter.nameZh : adapter.nameEn,
                            style: tt.bodySmall?.copyWith(color: cs.primary),
                          ),
                        ),
                      ],
                    ),
                    for (final act in adapter.actions)
                      Builder(
                        builder: (_) {
                          final actionKey = '${adapter.id}:${act.id}';
                          final busyThis = _runningActionKey == actionKey;
                          return FilledButton.tonal(
                            style: FilledButton.styleFrom(
                              visualDensity: VisualDensity.compact,
                              padding:
                                  const EdgeInsets.symmetric(horizontal: 10),
                            ),
                            onPressed: _runningActionKey != null
                                ? null
                                : () async {
                                    setState(
                                      () => _runningActionKey = actionKey,
                                    );
                                    try {
                                      final msg = await c.runAdapterAction(
                                        adapter.id,
                                        act.id,
                                      );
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
                                          () => _runningActionKey = null,
                                        );
                                      }
                                    }
                                  },
                            child: Text(
                              busyThis
                                  ? '...'
                                  : (s.isZh ? act.labelZh : act.labelEn),
                            ),
                          );
                        },
                      ),
                  ],
                ),
            ],
          ),
          if (relay.detectedGames.isNotEmpty) ...[
            const SizedBox(height: 8),
            Wrap(
              spacing: 8,
              runSpacing: 6,
              children: relay.detectedGames.map((g) {
                final directAddr = '${g.hostIp}:${g.remotePort}';
                final statusHint = g.isLocal
                    ? s.t('本机开放 · 已广播给成员', 'Local Host · Broadcasted')
                    : (g.localProxyPort != null
                        ? s.t(
                            '已自动刷入游戏多人列表',
                            'Auto-injected to LAN list',
                          )
                        : s.t('可复制直连', 'Copy to Join'));
                return Container(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 10,
                    vertical: 6,
                  ),
                  decoration: BoxDecoration(
                    color: cs.primaryContainer.withValues(alpha: 0.45),
                    borderRadius: BorderRadius.circular(10),
                    border: Border.all(
                      color: cs.primary.withValues(alpha: 0.35),
                    ),
                  ),
                  child: Wrap(
                    spacing: 6,
                    runSpacing: 4,
                    crossAxisAlignment: WrapCrossAlignment.center,
                    children: [
                      Row(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          Icon(
                            Icons.sports_esports_rounded,
                            size: 15,
                            color: cs.primary,
                          ),
                          const SizedBox(width: 6),
                          ConstrainedBox(
                            constraints: const BoxConstraints(maxWidth: 200),
                            child: Text(
                              '${g.motd} (:${g.remotePort})',
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: tt.labelMedium?.copyWith(
                                color: cs.onSurface,
                                fontWeight: FontWeight.w700,
                                fontFeatures: kTabularFigures,
                              ),
                            ),
                          ),
                        ],
                      ),
                      TonalBadge(
                        backgroundColor: cs.primaryContainer,
                        foregroundColor: cs.onPrimaryContainer,
                        label: statusHint,
                      ),
                      InkWell(
                        borderRadius: BorderRadius.circular(6),
                        onTap: () async {
                          await Clipboard.setData(
                            ClipboardData(text: directAddr),
                          );
                          if (context.mounted) {
                            context.showToast(
                              s.t(
                                '已复制直连地址 $directAddr',
                                'Copied $directAddr',
                              ),
                            );
                          }
                        },
                        child: Padding(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 4,
                            vertical: 2,
                          ),
                          child: Row(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              Icon(
                                Icons.copy_rounded,
                                size: 13,
                                color: cs.primary,
                              ),
                              const SizedBox(width: 3),
                              Text(
                                directAddr,
                                style: tt.labelSmall?.copyWith(
                                  color: cs.primary,
                                  fontWeight: FontWeight.w600,
                                  fontFeatures: kTabularFigures,
                                ),
                              ),
                            ],
                          ),
                        ),
                      ),
                    ],
                  ),
                );
              }).toList(),
            ),
          ],
        ],
      ),
    );
  }

  /// Full remaining-height scrollable Squad Members panel with search, filter, and 2-column grid.
  Widget _buildMembersPanel(
    BuildContext context,
    AppSnapshot snap, {
    required List<PeerInfo> allPlayers,
    required List<PeerInfo> visiblePlayers,
  }) {
    final s = widget.controller.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;

    final p2pCount =
        allPlayers.where((p) => !p.isSelf && p.routeType == 'p2p').length;
    final relayCount =
        allPlayers.where((p) => !p.isSelf && p.routeType != 'p2p').length;
    final showSearchTools = allPlayers.length >= 4 || _searchQuery.isNotEmpty;

    return CommonCard(
      padding: const EdgeInsets.fromLTRB(14, 14, 14, 8),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          LayoutBuilder(
            builder: (ctx, headerBox) {
              final isNarrowHeader = headerBox.maxWidth < 480;
              final titleCluster = Wrap(
                spacing: 8,
                runSpacing: 6,
                crossAxisAlignment: WrapCrossAlignment.center,
                children: [
                  Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      Icon(Icons.groups_rounded, size: 20, color: cs.primary),
                      const SizedBox(width: 8),
                      Text(
                        s.t(
                          '房间成员 (${allPlayers.length})',
                          'Room Members (${allPlayers.length})',
                        ),
                        style: tt.titleMedium?.copyWith(
                          fontWeight: FontWeight.w700,
                        ),
                      ),
                    ],
                  ),
                  if (p2pCount > 0)
                    TonalBadge(
                      backgroundColor: cs.primaryContainer,
                      foregroundColor: cs.onPrimaryContainer,
                      label: s.t('直连 $p2pCount', 'P2P $p2pCount'),
                    ),
                  if (relayCount > 0)
                    TonalBadge(
                      backgroundColor: cs.tertiaryContainer,
                      foregroundColor: cs.onTertiaryContainer,
                      label: s.t('中继 $relayCount', 'Relay $relayCount'),
                    ),
                ],
              );

              final searchField = TextField(
                controller: _searchCtrl,
                onChanged: (v) => setState(() => _searchQuery = v),
                style: tt.bodySmall,
                decoration: InputDecoration(
                  isDense: true,
                  contentPadding: const EdgeInsets.symmetric(
                    horizontal: 10,
                    vertical: 8,
                  ),
                  hintText: s.t('搜索昵称或 IP...', 'Search name/IP...'),
                  prefixIcon: const Icon(Icons.search_rounded, size: 17),
                  prefixIconConstraints: const BoxConstraints(
                    minWidth: 34,
                    minHeight: 34,
                  ),
                  suffixIcon: _searchQuery.isNotEmpty
                      ? IconButton(
                          padding: EdgeInsets.zero,
                          constraints: const BoxConstraints(),
                          icon: const Icon(Icons.close_rounded, size: 15),
                          onPressed: () {
                            _searchCtrl.clear();
                            setState(() => _searchQuery = '');
                          },
                        )
                      : null,
                ),
              );

              final routeFilterControl = SegmentedButton<String>(
                showSelectedIcon: false,
                style: const ButtonStyle(
                  visualDensity: VisualDensity.compact,
                  tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                ),
                segments: [
                  ButtonSegment(
                    value: 'all',
                    label: Text(s.t('全部', 'All')),
                  ),
                  const ButtonSegment(value: 'p2p', label: Text('P2P')),
                  ButtonSegment(
                    value: 'relay',
                    label: Text(s.t('中继', 'Relay')),
                  ),
                ],
                selected: {_routeFilter},
                onSelectionChanged: (v) =>
                    setState(() => _routeFilter = v.first),
              );

              if (isNarrowHeader) {
                return Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    titleCluster,
                    if (showSearchTools) ...[
                      const SizedBox(height: 8),
                      SizedBox(height: 36, child: searchField),
                      const SizedBox(height: 6),
                      SizedBox(
                        width: double.infinity,
                        child: routeFilterControl,
                      ),
                    ],
                  ],
                );
              }

              return Wrap(
                spacing: 10,
                runSpacing: 8,
                crossAxisAlignment: WrapCrossAlignment.center,
                alignment: WrapAlignment.spaceBetween,
                children: [
                  titleCluster,
                  if (showSearchTools)
                    Wrap(
                      spacing: 8,
                      runSpacing: 6,
                      crossAxisAlignment: WrapCrossAlignment.center,
                      children: [
                        SizedBox(width: 210, height: 36, child: searchField),
                        SingleChildScrollView(
                          scrollDirection: Axis.horizontal,
                          child: routeFilterControl,
                        ),
                      ],
                    ),
                ],
              );
            },
          ),
          const SizedBox(height: 10),
          const Divider(),
          const SizedBox(height: 10),
          Expanded(
            child: LayoutBuilder(
              builder: (ctx, box) {
                if (visiblePlayers.isEmpty) {
                  return _buildWaitingOnboardingCard(
                    context,
                    snap,
                    onlySelf: false,
                    availableHeight: box.maxHeight,
                  );
                }
                if (allPlayers.length <= 1 && _searchQuery.isEmpty) {
                  // Only reserve extra bottom FAB clearance on compact/short viewports where the
                  // centered waiting card would actually overlap the bottom-right FAB.
                  final bottomPad = box.maxHeight < 290 ? 84.0 : 12.0;
                  return SingleChildScrollView(
                    padding: EdgeInsets.only(bottom: bottomPad),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        ConstrainedBox(
                          constraints: const BoxConstraints(minHeight: 68),
                          child: _buildMemberTile(
                            context,
                            visiblePlayers.first,
                            hostVirtualIp: snap.session.hostVirtualIp,
                          ),
                        ),
                        const SizedBox(height: 12),
                        _buildWaitingOnboardingCard(
                          context,
                          snap,
                          onlySelf: true,
                          availableHeight: box.maxHeight,
                        ),
                      ],
                    ),
                  );
                }

                final cols = box.maxWidth >= 680 ? 2 : 1;
                final tileWidth = (box.maxWidth - (cols - 1) * 10) / cols;
                // Keep normal 2-column desktop tiles slim (68px); expand to 94px whenever card
                // inner width drops below 360px (tileWidth < 384px) so the 3-line compact layout
                // never overflows on either mobile or narrow Windows tiles with mstsc button.
                final tileExtent = tileWidth < 384 ? 94.0 : 68.0;
                final rows = (visiblePlayers.length / cols).ceil();
                final contentHeight = rows * tileExtent + (rows - 1) * 8;
                final needsFabPad = contentHeight > box.maxHeight - 88;

                return GridView.builder(
                  padding: EdgeInsets.only(bottom: needsFabPad ? 92 : 12),
                  gridDelegate: SliverGridDelegateWithFixedCrossAxisCount(
                    crossAxisCount: cols,
                    crossAxisSpacing: 10,
                    mainAxisSpacing: 8,
                    mainAxisExtent: tileExtent,
                  ),
                  itemCount: visiblePlayers.length,
                  itemBuilder: (ctx, i) {
                    final peer = visiblePlayers[i];
                    return Md3EntranceItem(
                      key: ValueKey(peer.id),
                      child: _buildMemberTile(
                        context,
                        peer,
                        hostVirtualIp: snap.session.hostVirtualIp,
                      ),
                    );
                  },
                );
              },
            ),
          ),
        ],
      ),
    );
  }

  /// Warm onboarding card displayed while waiting for friends to enter the room.
  /// Automatically disappears the moment a second player joins!
  Widget _buildWaitingOnboardingCard(
    BuildContext context,
    AppSnapshot snap, {
    required bool onlySelf,
    double availableHeight = 360,
  }) {
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final isHost = snap.session.role == 'host';
    final gameIp = isHost
        ? (snap.session.virtualIp.isNotEmpty ? snap.session.virtualIp : '10.144.144.1')
        : (snap.session.hostVirtualIp.isNotEmpty
            ? snap.session.hostVirtualIp
            : '10.144.144.1');

    if (!onlySelf && _searchQuery.isNotEmpty) {
      return Center(
        child: Text(
          s.t('没有匹配的成员', 'No matching members'),
          style: tt.bodyMedium?.copyWith(color: cs.onSurfaceVariant),
        ),
      );
    }

    final card = Center(
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 560),
        child: Container(
          padding: const EdgeInsets.all(16),
          decoration: BoxDecoration(
            color: cs.primaryContainer.withValues(alpha: 0.28),
            borderRadius: BorderRadius.circular(18),
            border: Border.all(
              color: cs.primary.withValues(alpha: 0.25),
            ),
          ),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  Icon(
                    Icons.waving_hand_rounded,
                    size: 19,
                    color: cs.primary,
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Text(
                      isHost
                          ? s.t('房间已就绪，等待好友加入…', 'Room is live — waiting for friends…')
                          : s.t('已连入房间，等待房主在线…', 'Connected — waiting for host…'),
                      style: tt.titleSmall?.copyWith(
                        fontWeight: FontWeight.w800,
                        color: cs.primary,
                      ),
                    ),
                  ),
                ],
              ),
              const SizedBox(height: 8),
              Text(
                isHost
                    ? s.t(
                        '1. 复制邀请口令发送给好友，打开 LanLink 即可加入；\n'
                        '2. 在游戏或应用中连接房主 IP：$gameIp',
                        '1. Share the invite link — friends join automatically in LanLink;\n'
                        '2. Connect to host IP ($gameIp) in games or remote tools, or enable broadcast relay in Apps.',
                      )
                    : s.t(
                        '房主上线后自动显示，可在应用中使用 $gameIp 连接。',
                        'Host appears above once online. Connect via $gameIp.',
                      ),
                style: tt.bodySmall?.copyWith(
                  color: cs.onSurfaceVariant,
                  height: 1.48,
                ),
              ),
              if (isHost) ...[
                const SizedBox(height: 10),
                FilledButton.icon(
                  style: FilledButton.styleFrom(
                    tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                    minimumSize: const Size(0, 40),
                    padding: const EdgeInsets.symmetric(horizontal: 14),
                  ),
                  onPressed: () => copyFriendlyInviteMessage(context, c),
                  icon: const Icon(Icons.copy_rounded, size: 16),
                  label: Text(
                    s.t('复制邀请口令', 'Copy Invite'),
                  ),
                ),
              ],
            ],
          ),
        ),
      ),
    );

    if (onlySelf) return card;
    return SingleChildScrollView(
      padding: EdgeInsets.only(bottom: availableHeight < 210 ? 64 : 8),
      child: card,
    );
  }

  String _formatNatLabel(String raw, {required bool isZh, bool compact = false}) {
    final trimmed = raw.trim();
    final normalized = trimmed.toLowerCase().replaceAll(RegExp(r'[\s_-]'), '');
    if (!isZh) {
      return switch (normalized) {
        'openinternet' => compact ? 'Open' : 'OpenInternet',
        'nopat' => 'NoPAT',
        'fullcone' => 'FullCone',
        'restricted' || 'restrictedcone' => 'Restricted',
        'portrestricted' || 'portrestrictedcone' =>
          compact ? 'PortRestr' : 'PortRestricted',
        'symmetric' ||
        'symudpfirewall' ||
        'symmetricudpwall' ||
        'symmetriceasyinc' ||
        'symmetriceasydec' =>
          compact ? 'Sym' : 'Symmetric',
        '' || 'unknown' || 'noipv4' => 'Unknown',
        _ => trimmed,
      };
    }
    return switch (normalized) {
      'openinternet' => compact ? '公网' : '公网直连',
      'nopat' => compact ? '无NAT' : '无 NAT',
      'fullcone' => compact ? '全锥' : '全锥型',
      'restricted' || 'restrictedcone' => compact ? '受限' : '受限型',
      'portrestricted' || 'portrestrictedcone' => '端口受限',
      'symmetric' ||
      'symudpfirewall' ||
      'symmetricudpwall' ||
      'symmetriceasyinc' ||
      'symmetriceasydec' =>
        compact ? '对称' : '对称型',
      '' || 'unknown' || 'noipv4' => '未知',
      _ => trimmed,
    };
  }

  Widget _buildMemberTile(
    BuildContext context,
    PeerInfo p, {
    required String hostVirtualIp,
  }) {
    final s = widget.controller.strings;
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final isP2p = p.routeType == 'p2p';
    final isHostIp = p.virtualIp == hostVirtualIp;
    final lat = p.latencyMs;
    final loss = p.lossRate ?? 0.0;
    final isPoor = !p.isSelf && (lat == null || lat >= 150.0 || loss >= 8.0);
    final isFair =
        !p.isSelf && !isPoor && ((lat != null && lat >= 60.0) || loss >= 2.0);

    final badgeBg = p.isSelf
        ? cs.secondaryContainer
        : isP2p
            ? cs.primaryContainer
            : cs.tertiaryContainer;
    final badgeFg = p.isSelf
        ? cs.onSecondaryContainer
        : isP2p
            ? cs.onPrimaryContainer
            : cs.onTertiaryContainer;
    final routeLabel = p.isSelf
        ? s.t('本机', 'Self')
        : isP2p
            ? s.t('直连', 'P2P')
            : s.t('中继', 'Relay');

    final protoRaw = p.tunnelProto.trim();
    final hasProto = protoRaw.isNotEmpty && protoRaw != '-';
    String buildSubtitle({required bool compactCard}) {
      final protoSegment = p.isSelf
          ? s.t('本机', 'Local')
          : hasProto
              ? protoRaw.toUpperCase()
              : (isP2p
                  ? 'P2P'
                  : (compactCard
                      ? s.t('中继', 'Relay')
                      : s.t('中继转发', 'Relayed')));
      final natLabel =
          _formatNatLabel(p.natType, isZh: s.isZh, compact: compactCard);
      final sep = compactCard ? ' · ' : '  ·  ';
      if (loss >= 1.0 && !p.isSelf) {
        return '${p.virtualIp}$sep$protoSegment$sep${s.t('丢包', 'Loss')} ${loss.toStringAsFixed(0)}%';
      }
      return '${p.virtualIp}$sep$protoSegment$sep$natLabel';
    }

    final isBouncing = _bouncingPeerIp == p.virtualIp;
    final latColor = isPoor
        ? cs.error
        : isFair
            ? cs.tertiary
            : cs.primary;
    final latText = lat != null ? '${lat.toStringAsFixed(0)} ms' : null;
    Widget buildLeftIdentity({required bool compactCard}) => Row(
      children: [
        AnimatedScale(
          scale: isBouncing ? 0.86 : 1.0,
          duration: const Duration(milliseconds: 110),
          curve: Curves.easeOutBack,
          child: CircleAvatar(
            radius: 17,
            backgroundColor: badgeBg,
            foregroundColor: badgeFg,
            child: Icon(
              p.isSelf
                  ? (Platform.isAndroid
                      ? Icons.smartphone_rounded
                      : Icons.computer_rounded)
                  : Icons.person_rounded,
              size: 17,
            ),
          ),
        ),
        const SizedBox(width: 10),
        Expanded(
          child: Column(
            mainAxisAlignment: MainAxisAlignment.center,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  Flexible(
                    child: Text(
                      p.hostname,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: tt.bodyMedium?.copyWith(
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                  ),
                  if (!compactCard) ...[
                    const SizedBox(width: 6),
                    if (isHostIp) ...[
                      TonalBadge(label: s.t('房主', 'Host')),
                      const SizedBox(width: 4),
                    ],
                    TonalBadge(
                      label: routeLabel,
                      backgroundColor: badgeBg,
                      foregroundColor: badgeFg,
                    ),
                  ],
                ],
              ),
              if (compactCard) ...[
                const SizedBox(height: 4),
                SingleChildScrollView(
                  scrollDirection: Axis.horizontal,
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      if (isHostIp) ...[
                        TonalBadge(label: s.t('房主', 'Host')),
                        const SizedBox(width: 4),
                      ],
                      TonalBadge(
                        label: routeLabel,
                        backgroundColor: badgeBg,
                        foregroundColor: badgeFg,
                      ),
                      if (latText != null) ...[
                        const SizedBox(width: 6),
                        Text(
                          latText,
                          maxLines: 1,
                          softWrap: false,
                          style: tt.labelMedium?.copyWith(
                            color: latColor,
                            fontWeight: FontWeight.w700,
                            fontFeatures: kTabularFigures,
                          ),
                        ),
                      ],
                    ],
                  ),
                ),
              ],
              const SizedBox(height: 3),
              Text(
                buildSubtitle(compactCard: compactCard),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: tt.bodySmall?.copyWith(
                  fontSize: compactCard ? 11.5 : null,
                  letterSpacing: compactCard ? -0.1 : null,
                  color: isPoor ? cs.error : cs.onSurfaceVariant,
                  fontFeatures: kTabularFigures,
                ),
              ),
            ],
          ),
        ),
      ],
    );

    return CommonCard(
      color: isPoor
          ? cs.errorContainer.withValues(alpha: 0.28)
          : cs.surfaceContainerLow,
      borderColor: isPoor ? cs.error.withValues(alpha: 0.45) : null,
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
      radius: 14,
      child: LayoutBuilder(
        builder: (cardCtx, cardBox) {
          // On compact tiles (< 360px inner width), badges + latency share a dedicated line
          // so the subtitle row (`IP · UDP · NAT`) keeps full width and never clips into `...`.
          final compactCard = cardBox.maxWidth < 360;
          final leftIdentity = buildLeftIdentity(compactCard: compactCard);
          return Row(
            children: [
              // Only the front identity section (avatar + name) accepts the hidden multi-tap poke,
              // completely isolated from right-side Copy IP button so mis-taps never trigger it.
              Expanded(
                child: p.isSelf
                    ? leftIdentity
                    : GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onTap: () => _handleHiddenPeerTap(p),
                        child: leftIdentity,
                      ),
              ),
              const SizedBox(width: 6),
              if (latText != null && !compactCard) ...[
                const SizedBox(width: 4),
                Text(
                  latText,
                  maxLines: 1,
                  softWrap: false,
                  style: tt.titleSmall?.copyWith(
                    color: latColor,
                    fontWeight: FontWeight.w700,
                    fontFeatures: kTabularFigures,
                  ),
                ),
              ],
          IconButton(
            tooltip: s.t('复制虚拟 IP', 'Copy IP'),
            visualDensity: VisualDensity.compact,
            onPressed: () async {
              await Clipboard.setData(ClipboardData(text: p.virtualIp));
              if (context.mounted) {
                context.showToast(
                  s.t('已复制 ${p.virtualIp}', 'Copied ${p.virtualIp}'),
                );
              }
            },
            icon: const Icon(Icons.copy_rounded, size: 16),
          ),
        ],
      );
        },
      ),
    );
  }
}

/// Self-contained 1Hz uptime badge so ticking the session clock never rebuilds
/// the full LiveRoomPage tree or member grid.
class _LiveUptimeBadge extends StatefulWidget {
  const _LiveUptimeBadge({
    required this.startedAtIso,
    required this.active,
  });

  final String? startedAtIso;
  final bool active;

  @override
  State<_LiveUptimeBadge> createState() => _LiveUptimeBadgeState();
}

class _LiveUptimeBadgeState extends State<_LiveUptimeBadge> {
  Timer? _timer;

  @override
  void initState() {
    super.initState();
    _syncTimer();
  }

  @override
  void didUpdateWidget(covariant _LiveUptimeBadge oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.active != widget.active ||
        oldWidget.startedAtIso != widget.startedAtIso) {
      _syncTimer();
    }
  }

  void _syncTimer() {
    _timer?.cancel();
    _timer = null;
    if (widget.active) {
      _timer = Timer.periodic(const Duration(seconds: 1), (_) {
        if (mounted) setState(() {});
      });
    }
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  String _formatUptime() {
    final iso = widget.startedAtIso;
    if (iso == null) return '00:00:00';
    final started = DateTime.tryParse(iso);
    if (started == null) return '00:00:00';
    final diff = DateTime.now().toUtc().difference(started.toUtc());
    if (diff.isNegative) return '00:00:00';
    final h = diff.inHours.toString().padLeft(2, '0');
    final m = (diff.inMinutes % 60).toString().padLeft(2, '0');
    final s = (diff.inSeconds % 60).toString().padLeft(2, '0');
    return '$h:$m:$s';
  }

  @override
  Widget build(BuildContext context) {
    return TonalBadge(
      icon: Icons.timer_outlined,
      label: _formatUptime(),
    );
  }
}

/// Interactive button-feel IP copy pill with true Material hover/ripple animation
/// and a brief animated checkmark confirmation on tap.
class _CopyIpChip extends StatefulWidget {
  const _CopyIpChip({
    required this.label,
    required this.value,
    required this.tooltip,
    required this.onCopied,
  });

  final String label;
  final String value;
  final String tooltip;
  final VoidCallback onCopied;

  @override
  State<_CopyIpChip> createState() => _CopyIpChipState();
}

class _CopyIpChipState extends State<_CopyIpChip> {
  bool _copied = false;
  Timer? _resetTimer;

  @override
  void dispose() {
    _resetTimer?.cancel();
    super.dispose();
  }

  Future<void> _handleTap() async {
    await Clipboard.setData(ClipboardData(text: widget.value));
    if (!mounted) return;
    widget.onCopied();
    _resetTimer?.cancel();
    setState(() => _copied = true);
    _resetTimer = Timer(const Duration(milliseconds: 1400), () {
      if (mounted) {
        setState(() => _copied = false);
      }
    });
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final tt = Theme.of(context).textTheme;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    return Tooltip(
      message: widget.tooltip,
      child: Material(
        color: _copied
            ? cs.primaryContainer.withValues(alpha: isDark ? 0.55 : 0.7)
            : cs.surfaceContainerLowest,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(12),
          side: BorderSide(
            color: _copied
                ? cs.primary.withValues(alpha: isDark ? 0.50 : 0.72)
                : cs.primary.withValues(alpha: isDark ? 0.30 : 0.42),
          ),
        ),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: _handleTap,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 11, vertical: 7),
            child: FittedBox(
              fit: BoxFit.scaleDown,
              alignment: Alignment.centerLeft,
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Text(
                    '${widget.label} ',
                    style: tt.labelSmall?.copyWith(color: cs.onSurfaceVariant),
                  ),
                  Text(
                    widget.value,
                    maxLines: 1,
                    softWrap: false,
                    style: tt.titleSmall?.copyWith(
                      color: cs.primary,
                      fontWeight: FontWeight.w700,
                      fontFeatures: kTabularFigures,
                    ),
                  ),
                  const SizedBox(width: 6),
                  AnimatedSwitcher(
                    duration: kMd3ShortDuration,
                    transitionBuilder: (child, anim) => ScaleTransition(
                      scale: anim,
                      child: FadeTransition(opacity: anim, child: child),
                    ),
                    child: Icon(
                      _copied ? Icons.check_rounded : Icons.copy_rounded,
                      key: ValueKey(_copied),
                      size: 15,
                      color: cs.primary,
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// Shared multi-connect room picker dialog (Desktop only) used by both the 56px top bar
/// single-room `+ 多连` action and the multi-room switcher strip.
Future<void> showAddConcurrentRoomDialog(
  BuildContext context,
  AppController controller,
) async {
  final c = controller;
  final s = c.strings;
  final snap = c.snapshot;
  final cs = Theme.of(context).colorScheme;
  final tt = Theme.of(context).textTheme;
  final availableRooms = snap.rooms
      .where((r) => !snap.isRoomRunning(r) && !snap.isRoomStarting(r))
      .toList();

  await showMd3Dialog<void>(
    context: context,
    builder: (ctx) => AlertDialog(
      icon: const Icon(Icons.hub_outlined),
      title: Text(s.t('同时连接更多房间', 'Connect Another Room')),
      content: SizedBox(
        width: responsiveDialogWidth(ctx, 500),
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Text(
                s.t(
                  '保留当前房间，多连另一个房间（最多 4 个）：',
                  'Keep current room(s) live and add another concurrently (up to 4):',
                ),
                style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
              ),
              const SizedBox(height: 12),
              if (availableRooms.isNotEmpty) ...[
                for (var i = 0; i < availableRooms.length; i++) ...[
                  if (i > 0) const SizedBox(height: 8),
                  Builder(
                    builder: (_) {
                      final r = availableRooms[i];
                      return Material(
                        color: cs.surfaceContainerLow,
                        shape: RoundedRectangleBorder(
                          borderRadius: BorderRadius.circular(12),
                          side: BorderSide(
                            color: cs.outlineVariant.withValues(alpha: 0.45),
                          ),
                        ),
                        clipBehavior: Clip.antiAlias,
                        child: InkWell(
                          onTap: () async {
                            Navigator.pop(ctx);
                            try {
                              final ready = await ensureCoreElevatedForRoom(
                                context,
                                c,
                                roomId: r.id,
                                expectedMode: r.mode,
                              );
                              if (!ready) return;
                              await c.startActiveRoom(
                                roomId: r.id,
                                concurrent: true,
                              );
                            } catch (e) {
                              if (context.mounted) {
                                context.showToast(e.toString());
                              }
                            }
                          },
                          child: Padding(
                            padding: const EdgeInsets.symmetric(
                              horizontal: 12,
                              vertical: 10,
                            ),
                            child: Row(
                              children: [
                                Icon(
                                  r.role == 'client'
                                      ? Icons.login_rounded
                                      : Icons.lan_rounded,
                                  size: 18,
                                  color: cs.primary,
                                ),
                                const SizedBox(width: 10),
                                Expanded(
                                  child: Column(
                                    crossAxisAlignment:
                                        CrossAxisAlignment.start,
                                    children: [
                                      Text(
                                        r.label,
                                        maxLines: 1,
                                        overflow: TextOverflow.ellipsis,
                                        style: tt.titleSmall?.copyWith(
                                          fontWeight: FontWeight.w700,
                                        ),
                                      ),
                                      Text(
                                        '${r.roomName} · ${r.mode == 'tun' ? 'TUN' : s.t('免权限', 'No-TUN')}',
                                        style: tt.bodySmall?.copyWith(
                                          color: cs.onSurfaceVariant,
                                        ),
                                      ),
                                    ],
                                  ),
                                ),
                                Icon(
                                  Icons.add_rounded,
                                  size: 18,
                                  color: cs.primary,
                                ),
                              ],
                            ),
                          ),
                        ),
                      );
                    },
                  ),
                ],
                const SizedBox(height: 12),
              ],
              Row(
                children: [
                  Expanded(
                    child: OutlinedButton.icon(
                      style: OutlinedButton.styleFrom(
                        minimumSize: const Size(0, 40),
                      ),
                      onPressed: () {
                        Navigator.pop(ctx);
                        joinFriendOneClick(context, c);
                      },
                      icon: const Icon(
                        Icons.content_paste_go_rounded,
                        size: 17,
                      ),
                      label: Text(s.t('粘贴口令', 'Paste Invite')),
                    ),
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: FilledButton.tonalIcon(
                      style: FilledButton.styleFrom(
                        minimumSize: const Size(0, 40),
                      ),
                      onPressed: () async {
                        Navigator.pop(ctx);
                        try {
                          final resolved =
                              await resolveElevatedModeForTemporarySession(
                            context,
                            c,
                            desiredMode: c.isTunEnabled ? 'tun' : 'no_tun',
                          );
                          if (resolved == null) return;
                          await c.startQuickTemporaryHost(
                            mode: resolved,
                            concurrent: true,
                          );
                        } catch (e) {
                          if (context.mounted) {
                            context.showToast(e.toString());
                          }
                        }
                      },
                      icon: const Icon(Icons.bolt_rounded, size: 17),
                      label: Text(s.t('临时房间', 'Quick Room')),
                    ),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(ctx),
          child: Text(s.t('关闭', 'Close')),
        ),
      ],
    ),
  );
}
