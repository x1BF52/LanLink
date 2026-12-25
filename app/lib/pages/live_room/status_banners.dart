part of '../live_room_page.dart';

extension _LiveRoomBanners on _LiveRoomPageState {
  Widget _buildIpConflictBar(
    BuildContext context,
    String warning, {
    required bool isHost,
    required String sessionId,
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
          final isCompact = box.maxWidth < AppBreakpoints.narrowBanner;
          final switchBtn = isHost
              ? FilledButton.tonalIcon(
                  style: FilledButton.styleFrom(
                    visualDensity: VisualDensity.compact,
                  ),
                  onPressed: c.busy
                      ? null
                      : () async {
                          try {
                            await c.switchActiveRoleToClient(
                              sessionId:
                                  sessionId.isNotEmpty ? sessionId : null,
                            );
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

  Widget _buildConfigDirtyBar(
    BuildContext context,
    String reason, {
    required String sessionId,
    required int engineGeneration,
  }) {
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
          final isCompact = box.maxWidth < AppBreakpoints.narrowBanner;
          final reconnectBtn = FilledButton.tonalIcon(
            style: FilledButton.styleFrom(visualDensity: VisualDensity.compact),
            onPressed: c.busy
                ? null
                : () async {
                    try {
                      if (sessionId.isNotEmpty) {
                        await c.restartSession(
                          sessionId,
                          expectedGeneration: engineGeneration > 0
                              ? engineGeneration
                              : null,
                        );
                      } else if (c.snapshot.isRunningTemporaryRoom) {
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

  /// Compact multi-room switcher strip shown when 2+ rooms are connected concurrently.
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
                          child: Row(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              InkWell(
                                borderRadius: const BorderRadius.horizontal(
                                  left: Radius.circular(20),
                                ),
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
                                  padding:
                                      const EdgeInsets.fromLTRB(10, 6, 8, 6),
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
                                              AppBreakpoints.isCompactToolbar(
                                            MediaQuery.sizeOf(ctx).width,
                                          )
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
                                    ],
                                  ),
                                ),
                              ),
                              Tooltip(
                                message: s.t('断开此房间', 'Disconnect room'),
                                child: Semantics(
                                  button: true,
                                  label: s.t('断开此房间', 'Disconnect room'),
                                  child: InkWell(
                                    borderRadius: const BorderRadius.horizontal(
                                      right: Radius.circular(20),
                                    ),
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
                                      padding: const EdgeInsets.fromLTRB(
                                        6,
                                        6,
                                        9,
                                        6,
                                      ),
                                      child: Icon(
                                        Icons.close_rounded,
                                        size: 14,
                                        color: isFocused
                                            ? cs.onPrimaryContainer
                                            : cs.onSurfaceVariant,
                                      ),
                                    ),
                                  ),
                                ),
                              ),
                            ],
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
                              s.t('多连', 'Add Room'),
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
              padding: lanLinkButtonPadding(horizontal: 10),
              foregroundColor: cs.error,
            ),
            onPressed: c.busy
                ? null
                : () async {
                    final confirmed = await showMd3ConfirmDeleteDialog(
                      context: context,
                      icon: Icons.link_off_rounded,
                      title: s.t('断开全部房间？', 'Disconnect All Rooms?'),
                      message: s.t(
                        '将断开当前全部 ${snap.sessions.length} 个房间连接。',
                        'This will disconnect all ${snap.sessions.length} active rooms.',
                      ),
                      confirmLabel: s.t('全部断开', 'Disconnect All'),
                      cancelLabel: s.t('取消', 'Cancel'),
                    );
                    if (!confirmed || !context.mounted) return;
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
            label: Text(s.t('冲突处理指南', 'Conflict Guide')),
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
          if (box.maxWidth < AppBreakpoints.narrowBanner) {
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

  /// Shown when force-relay is active or a direct UDP P2P peer has >= 5% packet loss.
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
              padding: lanLinkButtonPadding(horizontal: 12),
            ),
            onPressed: c.busy
                ? null
                : () => _setForceRelay(context, session, !forced),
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
          if (box.maxWidth < AppBreakpoints.narrowBanner) {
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

  /// Strip shown when LAN Broadcast Relay or an optional game adapter is active.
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
                              padding: lanLinkButtonPadding(horizontal: 10),
                            ),
                            onPressed: _runningActionKey != null
                                ? null
                                : () async {
                                    _updateState(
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
                                        _updateState(
                                          () => _runningActionKey = null,
                                        );
                                      }
                                    }
                                  },
                            child: Text(
                              busyThis
                                  ? '…'
                                  : (s.isZh ? act.labelZh : act.labelEn),
                            ),
                          );
                        },
                      ),
                  ],
                ),
            ],
          ),
          if (relayForThisRoom && relay.detectedGames.isNotEmpty) ...[
            const SizedBox(height: 8),
            Wrap(
              spacing: 8,
              runSpacing: 6,
              children: relay.detectedGames.map((g) {
                final directAddr = '${g.hostIp}:${g.remotePort}';
                final statusHint = g.isLocal
                    ? s.t('本机开放 · 已广播给成员', 'Local host · Broadcast to room')
                    : (g.localProxyPort != null
                        ? s.t('已加入局域网列表', 'Added to LAN list')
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
}
