import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';
import '../theme/breakpoints.dart';
import '../theme/md3_theme.dart';
import '../utils/ui_helpers.dart';
import '../widgets/common_card.dart';
import '../widgets/md3_motion.dart';
import '../widgets/port_test_dialog.dart';
import '../widgets/room_dialogs.dart';
import '../widgets/tun_helper.dart';
import '../widgets/update_dialog.dart';
import '../widgets/wol_dialog.dart';

part 'live_room/status_banners.dart';
part 'live_room/members_panel.dart';
part 'live_room/live_room_widgets.dart';

/// Dedicated full-viewport Live Room page — appears in the nav bar only while connected.
/// Keeps a compact session bar pinned above a searchable, filterable member grid.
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
  String? _lastFocusedSessionId;
  bool _focusInitialized = false;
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

  void _updateState(VoidCallback fn) => setState(fn);

  Future<void> _setForceRelay(
    BuildContext context,
    ActiveSessionInfo session,
    bool nextForce,
  ) async {
    final c = widget.controller;
    final s = c.strings;
    try {
      await c.setSessionForceRelay(
        nextForce,
        sessionId: session.sessionId.isNotEmpty ? session.sessionId : null,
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
  }

  void _triggerAvatarBounce(String peerKey) {
    _bounceResetTimer?.cancel();
    if (mounted) {
      setState(() => _bouncingPeerIp = peerKey);
    }
    _bounceResetTimer = Timer(const Duration(milliseconds: 140), () {
      if (mounted && _bouncingPeerIp == peerKey) {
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
    final peerKey = '${snap.session.sessionId}|${p.virtualIp}';
    _triggerAvatarBounce(peerKey);

    // Opportunistically prune expired bursts / cooldowns so maps never grow unbounded.
    if (_peerTapBursts.length > 32) {
      _peerTapBursts.removeWhere(
        (key, list) =>
            key != peerKey &&
            (list.isEmpty || now.difference(list.last).inSeconds > 10),
      );
    }
    if (_peerPokeCooldownUntil.length > 32) {
      _peerPokeCooldownUntil.removeWhere((_, until) => !until.isAfter(now));
    }

    final cooldownEnd = _peerPokeCooldownUntil[peerKey];
    if (cooldownEnd != null && now.isBefore(cooldownEnd)) {
      return;
    }

    final bucket = _peerTapBursts.putIfAbsent(peerKey, () => <DateTime>[]);
    bucket.removeWhere((t) => now.difference(t).inMilliseconds > 2200);
    bucket.add(now);

    if (bucket.length < 5) {
      return;
    }
    bucket.clear();
    _peerPokeCooldownUntil[peerKey] = now.add(const Duration(seconds: 5));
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
        final safeName = rawName.runes.length > 18
            ? '${String.fromCharCodes(rawName.runes.take(18))}…'
            : rawName;
        context.showToast(
          c.strings.t('👆 戳了「$safeName」一下', '👆 Nudged "$safeName"'),
        );
      }
    } catch (_) {
      // Allow retry on transient failure; keep the easter egg silent.
      _peerPokeCooldownUntil.remove(peerKey);
    }
  }

  List<PeerInfo> _filteredAndSortedPeers(
    List<PeerInfo> raw,
    String hostVirtualIp, {
    required String searchQuery,
    required String routeFilter,
  }) {
    final q = searchQuery.trim().toLowerCase();
    // Keep routeFilter active whenever the filter bar is visible (>= 4 peers or active search).
    final effectiveFilter =
        (raw.length >= 4 || q.isNotEmpty) ? routeFilter : 'all';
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

    final focusedSessionId = snap.focusedSessionId;
    final isSwitching =
        _focusInitialized && _lastFocusedSessionId != focusedSessionId;
    if (!_focusInitialized) {
      _focusInitialized = true;
      _lastFocusedSessionId = focusedSessionId;
    } else if (isSwitching) {
      _lastFocusedSessionId = focusedSessionId;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted) return;
        _searchCtrl.clear();
        _updateState(() {
          _searchQuery = '';
          _routeFilter = 'all';
        });
      });
    }

    final effectiveSearch = isSwitching ? '' : _searchQuery;
    if (allPlayers.length < 4 && effectiveSearch.trim().isEmpty) {
      _routeFilter = 'all';
    }
    final effectiveRouteFilter = isSwitching ? 'all' : _routeFilter;
    final visiblePlayers = _filteredAndSortedPeers(
      allPlayers,
      session.hostVirtualIp,
      searchQuery: effectiveSearch,
      routeFilter: effectiveRouteFilter,
    );

    return LayoutBuilder(
      builder: (outerCtx, outerBox) {
        final isCompact = AppBreakpoints.isMobileWidth(outerBox.maxWidth);
        final hPad = isCompact ? 14.0 : 24.0;
        return Padding(
          padding: EdgeInsets.fromLTRB(hPad, 8, hPad, isCompact ? 8 : 12),
          child: Center(
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 980),
              child: LayoutBuilder(
                builder: (ctx, box) {
              // On very short viewports (e.g. 560x420 min window) or when many header banners
              // stack up, allow whole-page vertical scroll instead of squeezing the members
              // panel below 0px and triggering overflow stripes.
              final compactHeight = box.maxHeight < 420;
              final proxyTunRelayTipVisible = snap.diagnostics.proxyTunDetected &&
                  !session.forceRelay &&
                  allPlayers.any((p) => !p.isSelf && p.routeType != 'p2p');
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
              final showAddonStrip = (snap.broadcastRelay.enabled &&
                      (snap.broadcastRelay.ownerSessionId == null ||
                          snap.broadcastRelay.ownerSessionId ==
                              session.sessionId)) ||
                  snap.adapters.any(
                    (a) =>
                        a.enabled &&
                        (a.ownerSessionId == null ||
                            a.ownerSessionId == session.sessionId),
                  );
              final activeHeaderBannerCount = <bool>[
                if (snap.sessions.length >= 2) true,
                if (session.ipConflictWarning != null) true,
                if (session.configDirtyReason != null) true,
                if (proxyTunRelayTipVisible) true,
                if (showRelayBar) true,
                if (showAddonStrip) true,
              ].length;
              final estimatedHeaderHeight =
                  (isCompact ? 176.0 : 128.0) + activeHeaderBannerCount * 68.0;
              final useWholePageScroll = compactHeight ||
                  box.maxHeight < 520 ||
                  activeHeaderBannerCount >= 3 ||
                  (box.maxHeight - estimatedHeaderHeight) < 260;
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
                      sessionId: session.sessionId,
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
                      sessionId: session.sessionId,
                      engineGeneration: session.engineGeneration,
                    ),
                  ),
                ),
                Md3FadeSlideReveal(
                  visible: proxyTunRelayTipVisible,
                  child: Padding(
                    padding: const EdgeInsets.only(top: 10),
                    child: _buildProxyTunRelayTip(context),
                  ),
                ),
                Md3FadeSlideReveal(
                  visible: showRelayBar,
                  child: Padding(
                    padding: const EdgeInsets.only(top: 10),
                    child: _buildUdpRelayFallbackBar(
                      context,
                      session,
                      worstLossyUdp,
                    ),
                  ),
                ),
                Md3FadeSlideReveal(
                  visible: showAddonStrip,
                  child: Padding(
                    padding: const EdgeInsets.only(top: 10),
                    child: _buildActiveAddonStrip(context, snap),
                  ),
                ),
                const SizedBox(height: 12),
              ];

              if (useWholePageScroll) {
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

  Future<void> _showAddConcurrentRoomDialog(BuildContext context) {
    return showAddConcurrentRoomDialog(context, widget.controller);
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
    final hasValidIp = gameIpValue != '-' && gameIpValue.isNotEmpty;

    final rawHostIpChip = CopyIpChip(
      label: gameIpLabel,
      value: gameIpValue,
      tooltip: hasValidIp
          ? s.t('点击复制 $gameIpValue', 'Copy $gameIpValue')
          : s.t('暂无可用 IP', 'No IP available'),
      onCopied: () {
        if (context.mounted) {
          context.showToast(
            s.t('已复制 $gameIpValue', 'Copied $gameIpValue'),
          );
        }
      },
    );
    final Widget hostIpChip = hasValidIp
        ? rawHostIpChip
        : IgnorePointer(
            child: Opacity(opacity: 0.55, child: rawHostIpChip),
          );

    final copyInviteBtn = FilledButton.icon(
      style: FilledButton.styleFrom(
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
        minimumSize: const Size(0, 40),
        padding: lanLinkButtonPadding(horizontal: 15, hasIcon: true),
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
      tooltip: s.t('测试端口连通性', 'Test Port Connectivity'),
      style: IconButton.styleFrom(
        fixedSize: const Size(40, 40),
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
      ),
      onPressed: hasValidIp
          ? () => showPortTestDialog(context, c, gameIpValue)
          : null,
      icon: const Icon(Icons.troubleshoot_rounded, size: 18),
    );

    final forceRelayBtn = IconButton.filledTonal(
      tooltip: session.forceRelay
          ? s.t('强制中继中 · 点击恢复直连', 'Forced relay · tap to restore direct')
          : s.t('主动切换为稳定中继模式', 'Force stable relay mode'),
      style: IconButton.styleFrom(
        fixedSize: const Size(40, 40),
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
        backgroundColor: session.forceRelay ? cs.primaryContainer : null,
        foregroundColor: session.forceRelay ? cs.onPrimaryContainer : null,
      ),
      onPressed: (!c.coreConnected || c.busy || !session.isConnected)
          ? null
          : () => _setForceRelay(context, session, !session.forceRelay),
      icon: const Icon(Icons.swap_calls_rounded, size: 18),
    );

    final wolBtn = IconButton.filledTonal(
      tooltip: s.t('远程唤醒 WoL', 'Wake on LAN · WoL'),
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
                      final saved = await c.saveCurrentSessionAsRoom(
                        sessionId: session.sessionId.isNotEmpty
                            ? session.sessionId
                            : null,
                      );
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
                ? '${s.t('中继', 'Relay')} ${session.connectedRelayRttMs!.toStringAsFixed(0)} ms'
                : (stalledNoNode
                    ? s.t('中继无响应', 'Relay Unreachable')
                    : s.t('连接中继中', 'Connecting to relay…')),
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
                          '房内有 ${session.discoveredRoutes.length} 个共享网段 · 在设置开启专业组网查看',
                          '${session.discoveredRoutes.length} shared subnets · Enable Pro Network in Settings to view',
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
                      [
                        route.displayTarget,
                        if (route.peerHostname.isNotEmpty) route.peerHostname,
                        if (route.conflictsLocal && !route.accepted)
                          s.t('冲突', 'Conflict'),
                      ].join(' · '),
                      style: const TextStyle(fontSize: 11.5),
                    ),
                    onSelected: (!c.coreConnected || c.busy)
                        ? null
                        : (sel) async {
                            if (sel && route.conflictsLocal) {
                              context.showToast(
                                s.t(
                                  '${route.cidr} 与本机局域网冲突，请让房主改用其他映射网段',
                                  '${route.cidr} overlaps your local LAN; ask host to use another mapped subnet',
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
            // Symmetric 2-row desktop header with balanced left/right clusters.
            return Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                // Row 1: Room identity (left) + Host IP & Invite actions (right)
                Row(
                  children: [
                    Md3PulseDot(
                      active: session.isConnected || session.isStarting,
                      color: cs.primary,
                      size: 10,
                    ),
                    const SizedBox(width: 9),
                    Expanded(
                      child: Row(
                        children: [
                          Flexible(
                            child: Text(
                              roomTitle,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: tt.titleLarge?.copyWith(
                                fontSize: 18,
                                height: 1.2,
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

          // Narrow/vertical companion strip layout (< 580px): stacked without overflow.
          return Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Row(
                children: [
                  Md3PulseDot(
                    active: session.isConnected || session.isStarting,
                    color: cs.primary,
                    size: 10,
                  ),
                  const SizedBox(width: 9),
                  Expanded(
                    child: Text(
                      roomTitle,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: tt.titleLarge?.copyWith(
                        fontSize: 18,
                        height: 1.2,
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
              if (AppBreakpoints.isCompactToolbar(box.maxWidth))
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
                          await _setForceRelay(
                            context,
                            session,
                            !session.forceRelay,
                          );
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
                                Text(s.t('远程唤醒 WoL', 'Wake on LAN · WoL')),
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
              (AppBreakpoints.isCompactToolbar(box.maxWidth) &&
                      metricBadges.length > 4)
                  ? metricsStrip
                  : metricsWrap,
              if (discoveredStrip != null) discoveredStrip,
            ],
          );
        },
      ),
    );
  }
}
