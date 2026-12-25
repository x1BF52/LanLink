part of '../room_dialogs.dart';

/// Clean modal dialog for creating or editing a RoomProfile.
Future<void> showRoomEditorDialog(
  BuildContext context,
  AppController controller, {
  RoomProfile? existing,
}) async {
  final s = controller.strings;
  final isEdit = existing != null;

  final labelCtrl = TextEditingController(
    text: existing?.label ??
        nextDefaultRoomLabel(controller.snapshot.rooms, isZh: s.isZh),
  );
  final roomNameCtrl = TextEditingController(
    text: existing?.roomName ?? _randomRoomName(),
  );
  final secretCtrl = TextEditingController(
    text: existing?.roomSecret ?? _randomRoomSecret(),
  );
  final extraPeerCtrl = TextEditingController();
  final hostIpCtrl = TextEditingController(
    text: existing?.hostVirtualIp ?? '',
  );
  final localIpCtrl = TextEditingController(
    text: existing?.localVirtualIp ?? '',
  );
  final broadcastPortCtrl = TextEditingController();
  final proxyCidrCtrl = TextEditingController();
  final proxyMapCtrl = TextEditingController();
  final acceptRoutesCtrl = TextEditingController(
    text: (existing?.acceptRoutes ?? const []).join(', '),
  );

  var role = existing?.role ?? 'host';
  var mode = existing?.mode ??
      (controller.settings.preferredMode == 'no_tun' ? 'no_tun' : 'tun');
  var usePublicRelays = existing?.usePublicRelays ?? true;
  var broadcastRelay = existing?.broadcastRelay ?? false;
  var civ6Addon = existing?.civ6Addon ?? false;
  var allowWolRelay = existing?.allowWolRelay ?? false;
  var wolWhitelistOnly = existing?.wolWhitelistOnly ?? false;
  final proxyNetworks = List<ProxyNetworkRule>.from(
    existing?.proxyNetworks ?? const [],
  );
  final localSubnetsFuture = (controller.coreConnected && controller.isProMode)
      ? controller.fetchLocalSubnets()
      : Future<List<String>>.value(const []);
  final arpNeighborsFuture = (controller.coreConnected && controller.isProMode)
      ? controller.fetchArpNeighbors()
      : Future<List<ArpNeighbor>>.value(const []);
  final broadcastPorts = <int>[
    if (existing != null && existing.broadcastPorts.isNotEmpty)
      ...existing.broadcastPorts
    else
      4445,
  ];
  var obscure = isEdit;
  var submitting = false;
  var popped = false;
  String? submitError;
  String? broadcastPortError;
  final selectedCustomPeers = <String>{
    ...(existing?.peerUris ?? const <String>[]),
  };

  final saved = await showMd3Dialog<bool>(
    context: context,
    builder: (ctx) => DialogControllerScope(
      notifiers: [
        labelCtrl,
        roomNameCtrl,
        secretCtrl,
        extraPeerCtrl,
        hostIpCtrl,
        localIpCtrl,
        broadcastPortCtrl,
        proxyCidrCtrl,
        proxyMapCtrl,
        acceptRoutesCtrl,
      ],
      child: StatefulBuilder(
        builder: (ctx, setState) {
          final customRelays =
              controller.snapshot.relays.where((r) => !r.isPublic).toList();
          final customRelayUris = customRelays.map((r) => r.uri).toSet();
          final orphanCustomPeers = selectedCustomPeers
              .where((u) => !customRelayUris.contains(u))
              .toList();
          final isCompactSheet =
              AppBreakpoints.isMobileWidth(MediaQuery.sizeOf(ctx).width);
          return AlertDialog(
            insetPadding: EdgeInsets.symmetric(
              horizontal: isCompactSheet ? 14 : 20,
              vertical: isCompactSheet ? 20 : 24,
            ),
            contentPadding: const EdgeInsets.fromLTRB(26, 18, 16, 14),
            icon: Icon(isEdit ? Icons.edit_outlined : Icons.add_box_outlined),
            title: Text(
              isEdit
                  ? s.t('编辑房间', 'Edit Room')
                  : s.t('新建房间', 'New Room'),
            ),
            content: SizedBox(
              width: responsiveDialogWidth(ctx, 560),
              child: SingleChildScrollView(
                padding: const EdgeInsets.fromLTRB(2, 8, 12, 6),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    TextField(
                      controller: labelCtrl,
                      autofocus: !isEdit,
                      decoration: InputDecoration(
                        labelText: s.t('房间名称', 'Room Name'),
                        hintText: s.t('输入房间名称', 'Enter room name'),
                        prefixIcon: const Icon(
                          Icons.label_outline_rounded,
                          size: 20,
                        ),
                      ),
                    ),
                    const SizedBox(height: 16),
                    Text(
                      s.t('我的身份', 'My Role'),
                      style: Theme.of(ctx).textTheme.titleSmall?.copyWith(
                            fontSize: 14.5,
                            fontWeight: FontWeight.w700,
                            color: Theme.of(ctx).colorScheme.onSurface,
                          ),
                    ),
                    const SizedBox(height: 8),
                    LayoutBuilder(
                      builder: (ctx, box) {
                        final seg = SegmentedButton<String>(
                          showSelectedIcon: false,
                          segments: [
                            ButtonSegment(
                              value: 'host',
                              label: Row(
                                mainAxisSize: MainAxisSize.min,
                                children: [
                                  if (box.maxWidth >= 280) ...[
                                    const Icon(
                                      Icons.star_outline_rounded,
                                      size: 17,
                                    ),
                                    const SizedBox(width: 6),
                                  ],
                                  Text(s.t('我是房主', 'Host')),
                                ],
                              ),
                            ),
                            ButtonSegment(
                              value: 'client',
                              label: Row(
                                mainAxisSize: MainAxisSize.min,
                                children: [
                                  if (box.maxWidth >= 280) ...[
                                    const Icon(
                                      Icons.person_outline_rounded,
                                      size: 17,
                                    ),
                                    const SizedBox(width: 6),
                                  ],
                                  Text(s.t('我是加入者', 'Client')),
                                ],
                              ),
                            ),
                          ],
                          selected: {role},
                          onSelectionChanged: (v) =>
                              setState(() => role = v.first),
                        );
                        if (box.maxWidth < 280) {
                          return SingleChildScrollView(
                            scrollDirection: Axis.horizontal,
                            child: seg,
                          );
                        }
                        return SizedBox(width: double.infinity, child: seg);
                      },
                    ),
                    const SizedBox(height: 8),
                    Text(
                      role == 'host'
                          ? s.t('房主负责开房并分享邀请口令，默认分配房主 IP (.1)', 'Hosts the room and shares invite links (.1)')
                          : s.t('加入者连入房主虚拟局域网，在应用或游戏中连接房主 IP', 'Joins the host virtual LAN room'),
                      style: Theme.of(ctx).textTheme.bodySmall?.copyWith(
                            fontSize: 12.5,
                            height: 1.45,
                            color: Theme.of(ctx).colorScheme.onSurfaceVariant,
                          ),
                    ),
                    const SizedBox(height: 16),
                    Text(
                      s.t('房间扩展功能', 'Room Add-ons'),
                      style: Theme.of(ctx).textTheme.titleSmall?.copyWith(
                            fontSize: 14.5,
                            fontWeight: FontWeight.w700,
                            color: Theme.of(ctx).colorScheme.onSurface,
                          ),
                    ),
                    const SizedBox(height: 8),
                    _buildDialogSwitchRow(
                      ctx,
                      value: broadcastRelay,
                      onChanged: (v) => setState(() {
                        broadcastRelay = v;
                        if (v && broadcastPorts.isEmpty) {
                          broadcastPorts.add(4445);
                        }
                      }),
                      title: s.t(
                        '局域网广播转发',
                        'LAN Broadcast Relay',
                      ),
                      subtitle: s.t(
                        mode == 'tun'
                            ? '转发所选 UDP 端口，支持局域网自动搜房'
                            : '仅 TUN 模式生效',
                        mode == 'tun'
                            ? 'Off by default; forwards only selected UDP ports for this room'
                            : 'Applies in TUN mode only',
                      ),
                      extraContent: broadcastRelay
                          ? Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                const SizedBox(height: 8),
                                Wrap(
                                  spacing: 6,
                                  runSpacing: 6,
                                  children: [
                                    for (final quick in [
                                      (4445, 'MC Java · 4445'),
                                      (
                                        19132,
                                        s.t(
                                          'MC 基岩 · 19132',
                                          'MC Bedrock · 19132',
                                        ),
                                      ),
                                      (27015, 'Source · 27015'),
                                    ])
                                      FilterChip(
                                        showCheckmark: false,
                                        visualDensity: VisualDensity.compact,
                                        selected:
                                            broadcastPorts.contains(quick.$1),
                                        label: Text(quick.$2),
                                        onSelected: (sel) => setState(() {
                                          if (sel) {
                                            if (!broadcastPorts
                                                .contains(quick.$1)) {
                                              broadcastPorts.add(quick.$1);
                                            }
                                          } else if (broadcastPorts.length >
                                              1) {
                                            broadcastPorts.remove(quick.$1);
                                          }
                                        }),
                                      ),
                                    for (final port in broadcastPorts.where(
                                      (p) =>
                                          p != 4445 && p != 19132 && p != 27015,
                                    ))
                                      InputChip(
                                        label: Text('UDP $port'),
                                        visualDensity: VisualDensity.compact,
                                        onDeleted: broadcastPorts.length > 1
                                            ? () => setState(() {
                                                  broadcastPorts.remove(port);
                                                })
                                            : null,
                                      ),
                                  ],
                                ),
                                const SizedBox(height: 8),
                                Row(
                                  children: [
                                    Expanded(
                                      child: TextField(
                                        controller: broadcastPortCtrl,
                                        keyboardType: TextInputType.number,
                                        onChanged: (_) {
                                          if (broadcastPortError != null) {
                                            setState(
                                              () => broadcastPortError = null,
                                            );
                                          }
                                        },
                                        decoration: InputDecoration(
                                          isDense: true,
                                          errorText: broadcastPortError,
                                          hintText: s.t(
                                            '添加 UDP 端口',
                                            'Add UDP port (1024-65535)',
                                          ),
                                        ),
                                      ),
                                    ),
                                    const SizedBox(width: 8),
                                    FilledButton.tonal(
                                      style: FilledButton.styleFrom(
                                        minimumSize: const Size(0, 40),
                                        padding: const EdgeInsets.symmetric(
                                          horizontal: 12,
                                        ),
                                        tapTargetSize:
                                            MaterialTapTargetSize.shrinkWrap,
                                      ),
                                      onPressed: () {
                                        final parsed = int.tryParse(
                                          broadcastPortCtrl.text.trim(),
                                        );
                                        if (parsed == null ||
                                            parsed < 1024 ||
                                            parsed > 65535 ||
                                            parsed == 1900 ||
                                            parsed == 5353 ||
                                            parsed == 17892 ||
                                            parsed == 17893) {
                                          setState(() {
                                            broadcastPortError = s.t(
                                              '请输入 1024~65535 的非保留 UDP 端口号',
                                              'Enter a non-reserved port (1024-65535)',
                                            );
                                          });
                                          return;
                                        }
                                        if (broadcastPorts.length >= 16) {
                                          return;
                                        }
                                        setState(() {
                                          broadcastPortError = null;
                                          if (!broadcastPorts
                                              .contains(parsed)) {
                                            broadcastPorts.add(parsed);
                                          }
                                          broadcastPortCtrl.clear();
                                        });
                                      },
                                      child: Text(s.t('添加', 'Add')),
                                    ),
                                  ],
                                ),
                              ],
                            )
                          : null,
                    ),
                    const SizedBox(height: 10),
                    _buildDialogSwitchRow(
                      ctx,
                      value: civ6Addon,
                      onChanged: (v) => setState(() => civ6Addon = v),
                      title: s.t(
                        '文明 6 局域网适配插件',
                        'Civilization VI LAN Plugin (Optional)',
                      ),
                      subtitle: s.t(
                        '《文明 6》搜不到房间时开启',
                        'Enable when Civ VI can\'t find rooms',
                      ),
                    ),
                    const SizedBox(height: 14),
                    Container(
                      decoration: BoxDecoration(
                        color: Theme.of(ctx)
                            .colorScheme
                            .surfaceContainerLow
                            .withValues(alpha: 0.65),
                        borderRadius: BorderRadius.circular(14),
                        border: Border.all(
                          color: Theme.of(ctx)
                              .colorScheme
                              .outlineVariant
                              .withValues(alpha: 0.45),
                        ),
                      ),
                      clipBehavior: Clip.antiAlias,
                      child: Theme(
                        data: Theme.of(ctx).copyWith(
                          dividerColor: Colors.transparent,
                        ),
                        child: ExpansionTile(
                          shape: RoundedRectangleBorder(
                            borderRadius: BorderRadius.circular(14),
                          ),
                          collapsedShape: RoundedRectangleBorder(
                            borderRadius: BorderRadius.circular(14),
                          ),
                          tilePadding: EdgeInsets.symmetric(
                            horizontal:
                                AppBreakpoints.isCompactToolbar(
                                  MediaQuery.sizeOf(ctx).width,
                                )
                                    ? 10
                                    : 14,
                            vertical: 6,
                          ),
                          childrenPadding:
                              AppBreakpoints.isCompactToolbar(
                                MediaQuery.sizeOf(ctx).width,
                              )
                                  ? const EdgeInsets.fromLTRB(10, 6, 10, 12)
                                  : const EdgeInsets.fromLTRB(14, 6, 14, 14),
                          initiallyExpanded: false,
                          leading: const Icon(Icons.tune_rounded, size: 20),
                          title: Text(
                            s.t('高级网络设置', 'Advanced Network Settings'),
                            style: Theme.of(ctx).textTheme.titleSmall?.copyWith(
                                  fontSize: 14.5,
                                  fontWeight: FontWeight.w700,
                                  color: Theme.of(ctx).colorScheme.onSurface,
                                ),
                          ),
                          subtitle: Padding(
                            padding: const EdgeInsets.only(top: 3),
                            child: Text(
                              s.t(
                                '房间号、口令、模式、节点与网段',
                                'Room ID, secret, mode, nodes & subnet',
                              ),
                              style:
                                  Theme.of(ctx).textTheme.bodySmall?.copyWith(
                                        fontSize: 12.5,
                                        height: 1.4,
                                        color: Theme.of(ctx)
                                            .colorScheme
                                            .onSurfaceVariant,
                                      ),
                            ),
                          ),
                          children: [
                            Align(
                              alignment: Alignment.centerLeft,
                              child: Text(
                                s.t('联机模式', 'Network Mode'),
                                style:
                                    Theme.of(ctx).textTheme.titleSmall?.copyWith(
                                          fontSize: 14,
                                          fontWeight: FontWeight.w700,
                                          color: Theme.of(ctx)
                                              .colorScheme
                                              .onSurface,
                                        ),
                              ),
                            ),
                            const SizedBox(height: 8),
                          LayoutBuilder(
                            builder: (ctx, box) {
                              final compactMode = box.maxWidth < 280;
                              final seg = SegmentedButton<String>(
                                showSelectedIcon: false,
                                segments: [
                                  ButtonSegment(
                                    value: 'tun',
                                    label: Text(
                                      compactMode
                                          ? 'TUN'
                                          : s.t('TUN 虚拟网', 'TUN'),
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                    ),
                                  ),
                                  ButtonSegment(
                                    value: 'no_tun',
                                    label: Text(
                                      compactMode
                                          ? (Platform.isAndroid
                                              ? s.t('免 VPN', 'No-VPN')
                                              : s.t('免权限', 'No-TUN'))
                                          : (Platform.isAndroid
                                              ? s.t('免 VPN 模式', 'No-VPN Mode')
                                              : s.t('免权限模式', 'No-TUN Mode')),
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                    ),
                                  ),
                                ],
                                selected: {mode},
                                onSelectionChanged: (v) =>
                                    setState(() => mode = v.first),
                              );
                              return SingleChildScrollView(
                                scrollDirection: Axis.horizontal,
                                child: ConstrainedBox(
                                  constraints: BoxConstraints(
                                    minWidth: box.maxWidth,
                                  ),
                                  child: seg,
                                ),
                              );
                            },
                          ),
                          const SizedBox(height: 12),
                          TextField(
                            controller: roomNameCtrl,
                            decoration: InputDecoration(
                              labelText: s.t('房间号', 'Room Name'),
                              helperText: s.t(
                                '双方一致',
                                'Must match on both sides',
                              ),
                              prefixIcon:
                                  const Icon(Icons.tag_rounded, size: 20),
                              suffixIcon: IconButton(
                                tooltip: s.t('随机生成房间号与密码', 'Randomize'),
                                onPressed: () {
                                  roomNameCtrl.text = _randomRoomName();
                                  secretCtrl.text = _randomRoomSecret();
                                },
                                icon: const Icon(
                                  Icons.auto_awesome_outlined,
                                  size: 19,
                                ),
                              ),
                            ),
                          ),
                          const SizedBox(height: 10),
                          TextField(
                            controller: secretCtrl,
                            obscureText: obscure,
                            decoration: InputDecoration(
                              labelText: s.t('加密口令', 'Room Secret'),
                              helperText: s.t(
                                '双方一致',
                                'Must match on both sides',
                              ),
                              prefixIcon: const Icon(
                                Icons.lock_outline_rounded,
                                size: 20,
                              ),
                              suffixIcon: IconButton(
                                onPressed: () =>
                                    setState(() => obscure = !obscure),
                                icon: Icon(
                                  obscure
                                      ? Icons.visibility_outlined
                                      : Icons.visibility_off_outlined,
                                ),
                              ),
                            ),
                          ),
                          const SizedBox(height: 10),
                          _buildDialogSwitchRow(
                            ctx,
                            value: usePublicRelays,
                            onChanged: (v) =>
                                setState(() => usePublicRelays = v),
                            title: s.t('自动使用已启用的社区公共节点', 'Use enabled public nodes'),
                            subtitle: s.t(
                              '自动并联低延迟节点协助打洞或中继',
                              'Recommended; connects to fastest enabled public nodes',
                            ),
                          ),
                          if (customRelays.isNotEmpty ||
                              orphanCustomPeers.isNotEmpty) ...[
                            const SizedBox(height: 10),
                            Align(
                              alignment: Alignment.centerLeft,
                              child: Text(
                                s.t('附加指定节点', 'Extra Custom Nodes'),
                                style: Theme.of(ctx)
                                    .textTheme
                                    .titleSmall
                                    ?.copyWith(
                                      fontSize: 14,
                                      fontWeight: FontWeight.w700,
                                      color:
                                          Theme.of(ctx).colorScheme.onSurface,
                                    ),
                              ),
                            ),
                            const SizedBox(height: 8),
                            Wrap(
                              spacing: 6,
                              runSpacing: 6,
                              children: [
                                ...customRelays.map((node) {
                                  final on =
                                      selectedCustomPeers.contains(node.uri);
                                  return FilterChip(
                                    selected: on,
                                    showCheckmark: false,
                                    label: Text(node.name),
                                    onSelected: (v) {
                                      setState(() {
                                        if (v) {
                                          selectedCustomPeers.add(node.uri);
                                        } else {
                                          selectedCustomPeers.remove(node.uri);
                                        }
                                      });
                                    },
                                  );
                                }),
                                ...orphanCustomPeers.map((uri) {
                                  return InputChip(
                                    selected: true,
                                    label: Text(
                                      uri,
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                    ),
                                    onDeleted: () {
                                      setState(() {
                                        selectedCustomPeers.remove(uri);
                                      });
                                    },
                                  );
                                }),
                              ],
                            ),
                          ],
                          const SizedBox(height: 10),
                          TextField(
                            controller: extraPeerCtrl,
                            decoration: InputDecoration(
                              labelText: s.t('临时节点地址', 'Ad-hoc Node URI'),
                              hintText: 'tcp://example.com:11010',
                              prefixIcon:
                                  const Icon(Icons.dns_outlined, size: 20),
                            ),
                          ),
                          const SizedBox(height: 10),
                          TextField(
                            controller: hostIpCtrl,
                            decoration: InputDecoration(
                              labelText: s.t(
                                '自定义房主虚拟 IP',
                                'Custom Host Virtual IP (Optional)',
                              ),
                              hintText: '10.144.144.1',
                              prefixIcon:
                                  const Icon(Icons.lan_outlined, size: 20),
                            ),
                          ),
                          if (controller.isProMode) ...[
                          const SizedBox(height: 10),
                          TextField(
                            controller: localIpCtrl,
                            decoration: InputDecoration(
                              labelText: s.t(
                                '本机固定虚拟 IP',
                                'Pinned Local Virtual IP (Optional)',
                              ),
                              hintText: role == 'host'
                                  ? '10.144.144.1'
                                  : '10.144.144.10',
                              helperText: s.t(
                                '适合远程桌面 / SSH / NAS 固定书签，需与房间同网段',
                                'Keeps IP fixed across nickname changes (same /24 subnet)',
                              ),
                              prefixIcon: const Icon(
                                Icons.push_pin_outlined,
                                size: 20,
                              ),
                            ),
                          ),
                          const SizedBox(height: 14),
                          Divider(
                            height: 1,
                            color: Theme.of(ctx)
                                .colorScheme
                                .outlineVariant
                                .withValues(alpha: 0.6),
                          ),
                          const SizedBox(height: 12),
                          Align(
                            alignment: Alignment.centerLeft,
                            child: Text(
                              s.t(
                                '单机 / 子网网关与远程唤醒',
                                'Host / Subnet Gateway & WoL (Private Only)',
                              ),
                              style:
                                  Theme.of(ctx).textTheme.titleSmall?.copyWith(
                                        fontSize: 13.5,
                                        fontWeight: FontWeight.w700,
                                        color: Theme.of(ctx)
                                            .colorScheme
                                            .onSurface,
                                      ),
                            ),
                          ),
                          const SizedBox(height: 6),
                          Text(
                            s.t(
                              '可填单机 IP（如 192.168.1.50）或整段子网（如 192.168.1.0/24）。',
                              'Enter a host IP (e.g. 192.168.1.50) or subnet (/24).',
                            ),
                            style: Theme.of(ctx).textTheme.bodySmall?.copyWith(
                                  fontSize: 12,
                                  height: 1.4,
                                  color: Theme.of(ctx)
                                      .colorScheme
                                      .onSurfaceVariant,
                                ),
                          ),
                          if (proxyNetworks.isNotEmpty) ...[
                            const SizedBox(height: 8),
                            Wrap(
                              spacing: 6,
                              runSpacing: 6,
                              children: [
                                for (var i = 0; i < proxyNetworks.length; i++)
                                  InputChip(
                                    visualDensity: VisualDensity.compact,
                                    label: Text(
                                      proxyNetworks[i].mappedCidr != null
                                          ? '${proxyNetworks[i].cidr} → ${proxyNetworks[i].mappedCidr}'
                                          : proxyNetworks[i].cidr,
                                      style: const TextStyle(
                                        fontFamily: kLanLinkMonoFontFamily,
                                        fontFamilyFallback:
                                            kLanLinkMonoFontFallback,
                                        fontSize: 12,
                                      ),
                                    ),
                                    onDeleted: () => setState(
                                      () => proxyNetworks.removeAt(i),
                                    ),
                                  ),
                              ],
                            ),
                          ],
                          const SizedBox(height: 8),
                          LayoutBuilder(
                            builder: (ctx, proxyBox) {
                              final stackProxyInputs = proxyBox.maxWidth < 310;
                              final cidrField = TextField(
                                controller: proxyCidrCtrl,
                                decoration: InputDecoration(
                                  isDense: true,
                                  labelText: s.t(
                                    '分享设备 IP 或网段',
                                    'Share IP or CIDR',
                                  ),
                                  hintText: '192.168.1.50 或 /24',
                                ),
                              );
                              final mappedField = TextField(
                                controller: proxyMapCtrl,
                                decoration: InputDecoration(
                                  isDense: true,
                                  labelText: s.t(
                                    '映射地址（可选）',
                                    'Mapped address (optional)',
                                  ),
                                  hintText: '10.200.1.50',
                                ),
                              );
                              final addProxyBtn = IconButton.filledTonal(
                                tooltip: s.t('添加共享设备/网段', 'Add Host/Subnet'),
                                onPressed: () {
                                  final cidr = proxyCidrCtrl.text.trim();
                                  if (cidr.isEmpty) return;
                                  final mapped = proxyMapCtrl.text.trim();
                                  setState(() {
                                    proxyNetworks.add(
                                      ProxyNetworkRule(
                                        cidr: cidr,
                                        mappedCidr:
                                            mapped.isEmpty ? null : mapped,
                                      ),
                                    );
                                    proxyCidrCtrl.clear();
                                    proxyMapCtrl.clear();
                                  });
                                },
                                icon: const Icon(Icons.add_rounded, size: 18),
                              );
                              if (stackProxyInputs) {
                                return Column(
                                  crossAxisAlignment:
                                      CrossAxisAlignment.stretch,
                                  children: [
                                    cidrField,
                                    const SizedBox(height: 8),
                                    Row(
                                      children: [
                                        Expanded(child: mappedField),
                                        const SizedBox(width: 6),
                                        addProxyBtn,
                                      ],
                                    ),
                                  ],
                                );
                              }
                              return Row(
                                children: [
                                  Expanded(child: cidrField),
                                  const SizedBox(width: 8),
                                  Expanded(child: mappedField),
                                  const SizedBox(width: 6),
                                  addProxyBtn,
                                ],
                              );
                            },
                          ),
                          FutureBuilder<List<String>>(
                            future: localSubnetsFuture,
                            builder: (ctx, snap) {
                              final detected = snap.data ?? const [];
                              if (detected.isEmpty) {
                                return const SizedBox.shrink();
                              }
                              return Padding(
                                padding: const EdgeInsets.only(top: 6),
                                child: Wrap(
                                  spacing: 6,
                                  runSpacing: 6,
                                  children: detected.take(3).map((cidr) {
                                    return ActionChip(
                                      visualDensity: VisualDensity.compact,
                                      avatar: const Icon(
                                        Icons.add_circle_outline_rounded,
                                        size: 15,
                                      ),
                                      label: Text(
                                        s.t('整段 $cidr', 'LAN $cidr'),
                                        style: const TextStyle(fontSize: 11.5),
                                      ),
                                      onPressed: () {
                                        proxyCidrCtrl.text = cidr;
                                        if (proxyMapCtrl.text.trim().isEmpty &&
                                            cidr.startsWith('192.168.')) {
                                          final parts = cidr.split('/');
                                          final octs = parts.first.split('.');
                                          if (octs.length == 4 &&
                                              parts.length == 2) {
                                            proxyMapCtrl.text =
                                                '10.200.${octs[2]}.0/${parts[1]}';
                                          }
                                        }
                                      },
                                    );
                                  }).toList(),
                                ),
                              );
                            },
                          ),
                          FutureBuilder<List<ArpNeighbor>>(
                            future: arpNeighborsFuture,
                            builder: (ctx, snap) {
                              final neighbors = snap.data ?? const [];
                              if (neighbors.isEmpty) {
                                return const SizedBox.shrink();
                              }
                              return Padding(
                                padding: const EdgeInsets.only(top: 6),
                                child: Wrap(
                                  spacing: 6,
                                  runSpacing: 6,
                                  children: neighbors.take(6).map((n) {
                                    return ActionChip(
                                      visualDensity: VisualDensity.compact,
                                      avatar: const Icon(
                                        Icons.computer_rounded,
                                        size: 14,
                                      ),
                                      label: Text(
                                        s.t('单机 ${n.ip}', 'Host ${n.ip}'),
                                        style: const TextStyle(fontSize: 11.5),
                                      ),
                                      onPressed: () {
                                        proxyCidrCtrl.text = '${n.ip}/32';
                                        if (proxyMapCtrl.text.trim().isEmpty &&
                                            n.ip.startsWith('192.168.')) {
                                          final octs = n.ip.split('.');
                                          if (octs.length == 4) {
                                            proxyMapCtrl.text =
                                                '10.200.${octs[2]}.${octs[3]}/32';
                                          }
                                        }
                                      },
                                    );
                                  }).toList(),
                                ),
                              );
                            },
                          ),
                          const SizedBox(height: 10),
                          TextField(
                            controller: acceptRoutesCtrl,
                            decoration: InputDecoration(
                              labelText: s.t(
                                '放行远端私有设备 / 网段',
                                'Accept Remote Private IPs / CIDRs',
                              ),
                              hintText: '10.200.1.50/32, 10.200.1.0/24',
                              helperText: s.t(
                                '留空不自动接收，联机后可在房间页按需开启',
                                'Leave blank to isolate host routes; you can also 1-click accept discovered routes live',
                              ),
                              prefixIcon: const Icon(
                                Icons.alt_route_rounded,
                                size: 20,
                              ),
                            ),
                          ),
                          const SizedBox(height: 10),
                          _buildDialogSwitchRow(
                            ctx,
                            value: allowWolRelay,
                            onChanged: (v) => setState(() => allowWolRelay = v),
                            title: s.t(
                              '允许本机代发 WoL 远程唤醒',
                              'Allow WoL Relay on This Device',
                            ),
                            subtitle: s.t(
                              '允许同房间成员通过本机唤醒局域网设备',
                              'Off by default; verifies room-secret HMAC signatures before broadcasting WoL locally',
                            ),
                          ),
                          if (allowWolRelay) ...[
                            const SizedBox(height: 8),
                            _buildDialogSwitchRow(
                              ctx,
                              value: wolWhitelistOnly,
                              onChanged: (v) =>
                                  setState(() => wolWhitelistOnly = v),
                              title: s.t(
                                '仅允许唤醒已登记设备',
                                'Restrict WoL to Saved Devices Only',
                              ),
                              subtitle: s.t(
                                '拒绝唤醒未登记的 MAC 地址，多人房间更安全',
                                'Blocks arbitrary MACs not saved in this room’s WoL device list',
                              ),
                            ),
                          ],
                          ],
                        ],
                      ),
                    ),
                    ),
                    if (submitError != null) ...[
                      const SizedBox(height: 10),
                      Text(
                        submitError!,
                        style: TextStyle(
                          color: Theme.of(ctx).colorScheme.error,
                          fontSize: 12.5,
                        ),
                      ),
                    ],
                  ],
                ),
              ),
            ),
            actions: [
              TextButton(
                onPressed: submitting ? null : () => Navigator.pop(ctx, false),
                child: Text(s.t('取消', 'Cancel')),
              ),
              FilledButton(
                onPressed: submitting
                    ? null
                    : () async {
                        if (submitting) return;
                        final label = labelCtrl.text.trim();
                        final roomName = roomNameCtrl.text.trim();
                        final roomSecret = secretCtrl.text.trim();
                        if (label.isEmpty ||
                            roomName.isEmpty ||
                            roomSecret.isEmpty) {
                          final missing = <String>[
                            if (label.isEmpty)
                              s.t('房间名称', 'Room Name'),
                            if (roomName.isEmpty)
                              s.t('房间号', 'Room ID'),
                            if (roomSecret.isEmpty)
                              s.t('加密口令', 'Room Secret'),
                          ].join(s.isZh ? '、' : ', ');
                          setState(() {
                            submitError = s.t(
                              '请填写$missing',
                              'Please fill in: $missing',
                            );
                          });
                          return;
                        }
                        final peers = <String>[
                          ...selectedCustomPeers,
                          if (extraPeerCtrl.text.trim().isNotEmpty)
                            extraPeerCtrl.text.trim(),
                        ];
                        final finalProxyNetworks = <ProxyNetworkRule>[
                          ...proxyNetworks,
                          if (proxyCidrCtrl.text.trim().isNotEmpty)
                            ProxyNetworkRule(
                              cidr: proxyCidrCtrl.text.trim(),
                              mappedCidr: proxyMapCtrl.text.trim().isEmpty
                                  ? null
                                  : proxyMapCtrl.text.trim(),
                            ),
                        ];
                        final finalAcceptRoutes = acceptRoutesCtrl.text
                            .split(RegExp(r'[,，\s]+'))
                            .map((e) => e.trim())
                            .where((e) => e.isNotEmpty)
                            .toList();
                        final localVirtualIp = localIpCtrl.text.trim();
                        final effectiveLocalVirtualIp = controller.isProMode
                            ? (localVirtualIp.isEmpty ? null : localVirtualIp)
                            : existing?.localVirtualIp;
                        final effectiveProxyNetworks = controller.isProMode
                            ? finalProxyNetworks
                            : (existing?.proxyNetworks ??
                                const <ProxyNetworkRule>[]);
                        final effectiveAcceptRoutes = controller.isProMode
                            ? finalAcceptRoutes
                            : (existing?.acceptRoutes ?? const <String>[]);
                        final effectiveAllowWolRelay = controller.isProMode
                            ? allowWolRelay
                            : (existing?.allowWolRelay ?? false);
                        final effectiveWolWhitelistOnly = controller.isProMode
                            ? wolWhitelistOnly
                            : (existing?.wolWhitelistOnly ?? false);
                        setState(() {
                          submitting = true;
                          submitError = null;
                        });
                        try {
                          await controller.saveRoom(
                            id: existing?.id,
                            label: label,
                            role: role,
                            mode: mode,
                            roomName: roomName,
                            roomSecret: roomSecret,
                            peerUris: peers,
                            usePublicRelays: usePublicRelays,
                            civ6Addon: civ6Addon,
                            broadcastRelay: broadcastRelay,
                            broadcastPorts: List<int>.from(broadcastPorts),
                            gamePresets: existing?.gamePresets ?? const [],
                            hostVirtualIp: hostIpCtrl.text.trim().isEmpty
                                ? null
                                : hostIpCtrl.text.trim(),
                            localVirtualIp: effectiveLocalVirtualIp,
                            proxyNetworks: effectiveProxyNetworks,
                            acceptRoutes: effectiveAcceptRoutes,
                            allowWolRelay: effectiveAllowWolRelay,
                            wolWhitelistOnly: effectiveWolWhitelistOnly,
                            wolDevices: existing?.wolDevices ?? const [],
                          );
                          if (ctx.mounted && !popped) {
                            Navigator.pop(ctx, true);
                            popped = true;
                          }
                        } catch (e) {
                          if (ctx.mounted) {
                            setState(() {
                              submitError = e.toString();
                            });
                          }
                        } finally {
                          if (!popped) {
                            if (ctx.mounted) {
                              setState(() => submitting = false);
                            } else {
                              submitting = false;
                            }
                          }
                        }
                      },
                child: Text(
                  submitting ? s.t('保存中...', 'Saving...') : s.t('保存房间', 'Save'),
                ),
              ),
            ],
          );
        },
      ),
    ),
  );

  if (saved == true && context.mounted) {
    context.showToast(
      isEdit
          ? s.t('房间配置已更新', 'Room updated')
          : s.t('已创建新房间', 'Room created'),
    );
  }
}
