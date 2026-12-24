part of '../live_room_page.dart';

extension _LiveRoomMembers on _LiveRoomPageState {
  /// Scrollable room members panel with search, filter, and responsive grid.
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
              final isNarrowHeader =
                  headerBox.maxWidth < AppBreakpoints.narrowFilter;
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
                onChanged: (v) => _updateState(() => _searchQuery = v),
                style: tt.bodySmall,
                decoration: InputDecoration(
                  isDense: true,
                  contentPadding: const EdgeInsets.symmetric(
                    horizontal: 10,
                    vertical: 8,
                  ),
                  hintText: s.t('搜索昵称或 IP…', 'Search name/IP…'),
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
                            _updateState(() => _searchQuery = '');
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
                    _updateState(() => _routeFilter = v.first),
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
                // inner width drops below 360px ((tileWidth - 26) < 360px), matching CommonCard's
                // 24px horizontal padding + 2px border so the compact layout never overflows.
                final tileExtent = (tileWidth - 26) < 360 ? 94.0 : 68.0;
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
    final isNoTunClient = !isHost && snap.session.mode != 'tun';
    final gameIp = isHost
        ? (snap.session.virtualIp.isNotEmpty ? snap.session.virtualIp : '10.144.144.1')
        : (isNoTunClient
            ? '127.0.0.1'
            : (snap.session.hostVirtualIp.isNotEmpty
                ? snap.session.hostVirtualIp
                : '10.144.144.1'));

    if (!onlySelf && (_searchQuery.isNotEmpty || _routeFilter != 'all')) {
      return Center(
        child: Text(
          s.t('当前筛选没有匹配的成员', 'No members match the current filter'),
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
                        '2. 在游戏或应用中直连下方房主 IP，或在应用页开启广播转发。',
                        '1. Share the invite link — friends join automatically in LanLink;\n'
                        '2. Connect to the host IP below in games or remote tools, or enable broadcast relay in Apps.',
                      )
                    : (isNoTunClient
                        ? s.t(
                            '免 VPN/免权限模式下，请在游戏或应用中连接下方本机映射地址（127.0.0.1:本地端口，可在「应用」页查看端口）：',
                            'In No-VPN / No-TUN mode, connect in-game to the local loopback forward address below (127.0.0.1:<port>, see Apps tab):',
                          )
                        : s.t(
                            '房主上线后自动显示，可在应用中使用下方地址连接：',
                            'Host appears above once online. Connect via the address below:',
                          )),
                style: tt.bodySmall?.copyWith(
                  color: cs.onSurfaceVariant,
                  height: 1.48,
                ),
              ),
              const SizedBox(height: 10),
              Wrap(
                spacing: 8,
                runSpacing: 8,
                crossAxisAlignment: WrapCrossAlignment.center,
                children: [
                  if (isHost)
                    FilledButton.icon(
                      style: FilledButton.styleFrom(
                        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                        minimumSize: const Size(0, 40),
                        padding: lanLinkButtonPadding(
                          horizontal: 15,
                          hasIcon: true,
                        ),
                      ),
                      onPressed: () => copyFriendlyInviteMessage(context, c),
                      icon: const Icon(Icons.copy_rounded, size: 16),
                      label: Text(
                        s.t('复制邀请口令', 'Copy Invite'),
                      ),
                    ),
                  Material(
                    color: cs.primaryContainer.withValues(alpha: 0.72),
                    shape: RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(10),
                      side: BorderSide(
                        color: cs.primary.withValues(alpha: 0.35),
                      ),
                    ),
                    clipBehavior: Clip.antiAlias,
                    child: InkWell(
                      onTap: () async {
                        await Clipboard.setData(ClipboardData(text: gameIp));
                        if (context.mounted) {
                          context.showToast(
                            s.t('已复制 $gameIp', 'Copied $gameIp'),
                          );
                        }
                      },
                      child: Padding(
                        padding: EdgeInsets.fromLTRB(
                          11,
                          7,
                          10,
                          7 + kWindowsCjkButtonBottomLift,
                        ),
                        child: FittedBox(
                          fit: BoxFit.scaleDown,
                          alignment: Alignment.centerLeft,
                          child: Row(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              Text(
                                s.t('房主 IP ', 'Host IP '),
                                style: tt.labelSmall?.copyWith(
                                  color: cs.onPrimaryContainer
                                      .withValues(alpha: 0.78),
                                ),
                              ),
                              Text(
                                gameIp,
                                style: tt.titleSmall?.copyWith(
                                  fontSize: 15,
                                  color: cs.onPrimaryContainer,
                                  fontWeight: FontWeight.w800,
                                  fontFeatures: kTabularFigures,
                                ),
                              ),
                              const SizedBox(width: 6),
                              Icon(
                                Icons.copy_rounded,
                                size: 14,
                                color: cs.primary,
                              ),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ),
                ],
              ),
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
    final isTunMode = widget.controller.snapshot.session.mode == 'tun';
    final isHostIp = p.virtualIp == hostVirtualIp;
    final lat = p.latencyMs;
    final loss = p.lossRate ?? 0.0;
    final isPoor =
        !p.isSelf && ((lat != null && lat >= 150.0) || loss >= 8.0);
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
    String buildMetaSuffix({required bool compactCard}) {
      final natLabel =
          _formatNatLabel(p.natType, isZh: s.isZh, compact: compactCard);
      final sep = compactCard ? ' · ' : '  ·  ';
      if (p.isSelf) {
        return '$sep$natLabel';
      }
      final protoSegment = hasProto
          ? protoRaw.toUpperCase()
          : (isP2p ? 'P2P' : s.t('中继', 'Relay'));
      if (loss >= 1.0) {
        return '$sep$protoSegment$sep${s.t('丢包', 'Loss')} ${loss.toStringAsFixed(0)}%';
      }
      return '$sep$protoSegment$sep$natLabel';
    }

    final peerBounceKey =
        '${widget.controller.snapshot.session.sessionId}|${p.virtualIp}';
    final isBouncing = _bouncingPeerIp == peerBounceKey;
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
                      TonalBadge(
                        icon: Icons.star_rounded,
                        backgroundColor: cs.primaryContainer,
                        foregroundColor: cs.onPrimaryContainer,
                        label: s.t('房主', 'Host'),
                      ),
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
                        TonalBadge(
                          icon: Icons.star_rounded,
                          backgroundColor: cs.primaryContainer,
                          foregroundColor: cs.onPrimaryContainer,
                          label: s.t('房主', 'Host'),
                        ),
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
              Text.rich(
                TextSpan(
                  children: [
                    TextSpan(
                      text: p.virtualIp,
                      style: tt.labelMedium?.copyWith(
                        fontSize: compactCard ? 12 : 12.5,
                        fontWeight: FontWeight.w700,
                        color: isPoor ? cs.error : cs.onSurface,
                        fontFeatures: kTabularFigures,
                      ),
                    ),
                    TextSpan(
                      text: buildMetaSuffix(compactCard: compactCard),
                      style: tt.bodySmall?.copyWith(
                        fontSize: compactCard ? 11.5 : null,
                        letterSpacing: compactCard ? -0.1 : null,
                        color: isPoor ? cs.error : cs.onSurfaceVariant,
                        fontFeatures: kTabularFigures,
                      ),
                    ),
                  ],
                ),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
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
          // On compact tiles (< 360px inner width), badges + latency share a line so the
          // subtitle row keeps full width without clipping.
          final compactCard = cardBox.maxWidth < 360;
          final leftIdentity = buildLeftIdentity(compactCard: compactCard);
          return Row(
            children: [
              // Only the identity section accepts the hidden multi-tap poke in TUN mode,
              // isolated from the copy button.
              Expanded(
                child: (p.isSelf || !isTunMode)
                    ? leftIdentity
                    : GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onTap: () => _handleHiddenPeerTap(p),
                        child: leftIdentity,
                      ),
              ),
              const SizedBox(width: 6),
              if (lat != null && !compactCard) ...[
                const SizedBox(width: 6),
                ConstrainedBox(
                  constraints: const BoxConstraints(minWidth: 52),
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    mainAxisAlignment: MainAxisAlignment.end,
                    crossAxisAlignment: CrossAxisAlignment.baseline,
                    textBaseline: TextBaseline.alphabetic,
                    children: [
                      Text(
                        lat.toStringAsFixed(0),
                        maxLines: 1,
                        softWrap: false,
                        style: tt.titleMedium?.copyWith(
                          fontSize: 16.5,
                          height: 1.1,
                          color: latColor,
                          fontWeight: FontWeight.w800,
                          fontFeatures: kTabularFigures,
                        ),
                      ),
                      const SizedBox(width: 2),
                      Text(
                        'ms',
                        style: tt.labelSmall?.copyWith(
                          color: latColor.withValues(alpha: 0.85),
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    ],
                  ),
                ),
              ],
          IconButton(
            tooltip: s.t('复制虚拟 IP', 'Copy Virtual IP'),
            visualDensity: VisualDensity.compact,
            onPressed: p.virtualIp.isEmpty
                ? null
                : () async {
                    await Clipboard.setData(
                      ClipboardData(text: p.virtualIp),
                    );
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
