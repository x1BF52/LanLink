import 'dart:io';
import 'dart:math';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';
import '../theme/md3_theme.dart';
import '../utils/ui_helpers.dart';
import 'common_card.dart';
import 'md3_motion.dart';
import 'tun_helper.dart';

final RegExp kInviteCodePattern = RegExp(r'lanlink://v1/[A-Za-z0-9_-]+');

/// Extracts the first `lanlink://v1/...` invite link from arbitrary text (e.g. a chat message).
String? extractInviteCode(String? raw) {
  if (raw == null || raw.isEmpty) return null;
  return kInviteCodePattern.firstMatch(raw)?.group(0);
}

/// Wraps a raw `lanlink://v1/...` code in a warm, chat-friendly WeChat/QQ invitation message
/// that friends can copy whole-message and LanLink auto-extracts cleanly.
String buildFriendlyInviteMessage(
  String code, {
  required bool isZh,
  String? roomLabel,
}) {
  final cleanLabel = roomLabel?.trim() ?? '';
  if (isZh) {
    final header = cleanLabel.isNotEmpty
        ? '来「$cleanLabel」一起联机啦！复制整条消息打开 LanLink 即可自动进房：'
        : '来一起联机啦！复制整条消息打开 LanLink 即可自动进房：';
    return '$header\n$code';
  }
  final header = cleanLabel.isNotEmpty
      ? 'Join "$cleanLabel" on LanLink! Copy this message and open LanLink to connect:'
      : 'Join my LanLink LAN room! Copy this message and open LanLink to connect:';
  return '$header\n$code';
}

/// Resolves the friendly room label for invite messages (respecting temporary rooms!).
String? resolveInviteRoomLabel(
  AppController controller, {
  String? roomId,
}) {
  final snap = controller.snapshot;
  final s = controller.strings;
  if (roomId != null) {
    for (final r in snap.rooms) {
      if (r.id == roomId) return r.label;
    }
  }
  if (snap.isRunningTemporaryRoom) {
    return s.t(
      '临时房间 · ${snap.session.roomName}',
      'Temp Room · ${snap.session.roomName}',
    );
  }
  return snap.runningSavedRoom?.label ?? controller.activeRoom?.label;
}

/// Auto-numbers newly created rooms like desktop folders (`新建房间`, `新建房间 2`, ...).
String nextDefaultRoomLabel(
  List<RoomProfile> existingRooms, {
  required bool isZh,
}) {
  final base = isZh ? '新建房间' : 'New LAN Room';
  final labels = existingRooms.map((r) => r.label.trim()).toSet();
  if (!labels.contains(base)) return base;
  var n = 2;
  while (labels.contains('$base $n')) {
    n++;
  }
  return '$base $n';
}

/// 1-click generate & copy a friendly WeChat/QQ invitation message without modal friction.
Future<void> copyFriendlyInviteMessage(
  BuildContext context,
  AppController controller, {
  String? roomId,
}) async {
  final s = controller.strings;
  try {
    final code = await controller.generateInvite(
      includeSecret: true,
      includeRelays: true,
      roomId: roomId,
    );
    controller.markInviteCopied(code);
    final label = resolveInviteRoomLabel(controller, roomId: roomId);
    final msg = buildFriendlyInviteMessage(
      code,
      isZh: s.isZh,
      roomLabel: label,
    );
    await Clipboard.setData(ClipboardData(text: msg));
    if (context.mounted) {
      context.showToast(
        s.t(
          '已复制邀请口令',
          'Invite link copied',
        ),
      );
    }
  } catch (e) {
    if (context.mounted) context.showToast(e.toString());
  }
}

/// Smart 1-click "Join a Friend": auto-reads clipboard first; if a friend's invite link is already
/// copied, opens the direct preview-and-connect dialog immediately; otherwise opens paste modal.
Future<void> joinFriendOneClick(
  BuildContext context,
  AppController controller,
) async {
  try {
    final clip = await Clipboard.getData(Clipboard.kTextPlain);
    final extracted = extractInviteCode(clip?.text);
    if (extracted != null && !controller.isSelfCopiedInvite(extracted)) {
      final payload = await controller.parseInvite(extracted);
      if (context.mounted) {
        await showClipboardInvitePromptDialog(context, controller, payload);
        return;
      }
    }
  } catch (_) {
    // Fall back to standard paste dialog cleanly.
  }
  if (context.mounted) {
    await showImportInviteDialog(context, controller);
  }
}

final Random _secureRandom = Random.secure();

/// Unambiguous Base31 alphabet (omits `0/1/i/l/o`), matching Rust `SAFE_ROOM_ALPHABET`.
String _randomRoomToken(int len) {
  const chars = 'abcdefghjkmnpqrstuvwxyz23456789';
  return List.generate(len, (_) => chars[_secureRandom.nextInt(chars.length)])
      .join();
}

String _randomRoomName() => 'lan-${_randomRoomToken(6)}';

String _randomRoomSecret() =>
    '${_randomRoomToken(4)}-${_randomRoomToken(4)}-${_randomRoomToken(4)}';

String _presetDisplayName(AppController c, String id) {
  for (final p in c.presets) {
    if (p.id == id) return c.strings.isZh ? p.nameZh : p.nameEn;
  }
  return id;
}

/// Clean modal dialog for creating or editing a RoomProfile (no Civ6 clutter!).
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
  String? submitError;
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
          final isCompactSheet = MediaQuery.sizeOf(ctx).width < 600;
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
                                    for (final quick in const [
                                      (4445, 'MC Java · 4445'),
                                      (19132, 'MC 基岩 · 19132'),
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
                                        decoration: InputDecoration(
                                          isDense: true,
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
                                            submitError = s.t(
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
                                          submitError = null;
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
                        '游玩《文明 6》搜不到房间时开启',
                        'Enable only for Civilization VI rooms; scoped to this room',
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
                                MediaQuery.sizeOf(ctx).width < 460 ? 10 : 14,
                            vertical: 6,
                          ),
                          childrenPadding:
                              MediaQuery.sizeOf(ctx).width < 460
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
                                '房间号、加密口令、联机模式、节点与虚拟网段可按需自定义',
                                'Room ID, secret, mode, relay nodes & virtual subnet',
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
                                              ? s.t('免 VPN 模式', 'No-TUN')
                                              : s.t('免权限隧道', 'No-TUN')),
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
                              labelText: s.t('房间号 (双方一致)', 'Room Name'),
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
                              labelText: s.t('加密口令 (双方一致)', 'Room Secret'),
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
                          if (customRelays.isNotEmpty) ...[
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
                              children: customRelays.map((node) {
                                final on =
                                    selectedCustomPeers.contains(node.uri);
                                return FilterChip(
                                  selected: on,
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
                              }).toList(),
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
                              'Expose a single LAN device (enter 192.168.1.50 -> /32) or subnet (/24) with optional conflict-free mapped CIDR. Auto-enables user-space NAT.',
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
                                        fontFamily: 'Cascadia Mono',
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
                                    '防冲突映射地址 (可选)',
                                    'Mapped IP/CIDR (Opt.)',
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
                        setState(() {
                          submitting = true;
                          submitError = null;
                        });
                        try {
                          await controller.saveRoom(
                            id: existing?.id,
                            label: labelCtrl.text.trim(),
                            role: role,
                            mode: mode,
                            roomName: roomNameCtrl.text.trim(),
                            roomSecret: secretCtrl.text.trim(),
                            peerUris: peers,
                            usePublicRelays: usePublicRelays,
                            civ6Addon: civ6Addon,
                            broadcastRelay: broadcastRelay,
                            broadcastPorts: List<int>.from(broadcastPorts),
                            gamePresets: existing?.gamePresets ?? const [],
                            hostVirtualIp: hostIpCtrl.text.trim().isEmpty
                                ? null
                                : hostIpCtrl.text.trim(),
                            localVirtualIp: localIpCtrl.text.trim().isEmpty
                                ? null
                                : localIpCtrl.text.trim(),
                            proxyNetworks: finalProxyNetworks,
                            acceptRoutes: finalAcceptRoutes,
                            allowWolRelay: allowWolRelay,
                            wolWhitelistOnly: wolWhitelistOnly,
                            wolDevices: existing?.wolDevices ?? const [],
                          );
                          if (ctx.mounted) {
                            Navigator.pop(ctx, true);
                          }
                        } catch (e) {
                          if (ctx.mounted) {
                            setState(() {
                              submitting = false;
                              submitError = e.toString();
                            });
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

const List<String> _nickAdjsZh = [
  '星海', '极光', '暗夜', '疾风', '量子', '像素', '霜月', '赤焰',
  '微光', '碧落', '云端', '苍穹', '幻影', '轻舟', '深空', '晨曦',
  '银翼', '雷鸣', '霓虹', '落日', '晴空', '琥珀', '幽蓝', '跃迁',
];

const List<String> _nickNounsZh = [
  '旅人', '领航员', '开拓者', '游侠', '建筑师', '探险家', '指挥官', '追风客',
  '骑士', '工匠', '舰长', '信使', '猎手', '智者', '守望者', '学者',
  '玩家', '队友', '先锋', '行者', '极客', '车手', '画师', '猫头鹰',
];

const List<String> _nickAdjsEn = [
  'Aurora', 'Swift', 'Quantum', 'Pixel', 'Frost', 'Crimson', 'Cosmic', 'Neon',
  'Silver', 'Solar', 'Lunar', 'Velvet', 'Cloud', 'Cobalt', 'Amber', 'Sonic',
  'Echo', 'Stellar', 'Hyper', 'Prism', 'Breeze', 'Turbo', 'Nova', 'Apex',
];

const List<String> _nickNounsEn = [
  'Voyager', 'Builder', 'Ranger', 'Pilot', 'Pioneer', 'Scout', 'Captain', 'Rider',
  'Knight', 'Crafter', 'Falcon', 'Drifter', 'Hunter', 'Keeper', 'Seeker', 'Runner',
  'Player', 'Walker', 'Striker', 'Nomad', 'Fox', 'Owl', 'Spark', 'Lynx',
];

String pickRandomFriendlyNickname(bool isZh, {String? avoid}) {
  final adjs = isZh ? _nickAdjsZh : _nickAdjsEn;
  final nouns = isZh ? _nickNounsZh : _nickNounsEn;
  for (var i = 0; i < 6; i++) {
    final adj = adjs[_secureRandom.nextInt(adjs.length)];
    final noun = nouns[_secureRandom.nextInt(nouns.length)];
    final suffix = 100 + _secureRandom.nextInt(900);
    final candidate = '$adj$noun$suffix';
    if (candidate != avoid?.trim()) return candidate;
  }
  return '${adjs[_secureRandom.nextInt(adjs.length)]}${nouns[_secureRandom.nextInt(nouns.length)]}${100 + _secureRandom.nextInt(900)}';
}

/// Clean MD3 dialog for customizing the player's visible room nickname.
Future<void> showNicknameDialog(
  BuildContext context,
  AppController controller,
) async {
  final s = controller.strings;
  final ctrl = TextEditingController(text: controller.settings.nickname);
  var submitting = false;
  String? errorMsg;

  final savedNick = await showMd3Dialog<String>(
    context: context,
    builder: (ctx) => DialogControllerScope(
      notifiers: [ctrl],
      child: StatefulBuilder(
        builder: (ctx, setState) => AlertDialog(
          icon: const Icon(Icons.badge_outlined),
          title: Text(s.t('设置联机昵称', 'Set Multiplayer Nickname')),
          content: SizedBox(
            width: responsiveDialogWidth(ctx, 480),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  s.t(
                    '好友在房间成员列表中看到的名字：',
                    'Name displayed to friends in the room:',
                  ),
                  style: Theme.of(ctx).textTheme.bodySmall?.copyWith(
                        color: Theme.of(ctx).colorScheme.onSurfaceVariant,
                      ),
                ),
                const SizedBox(height: 12),
                TextField(
                  controller: ctrl,
                  autofocus: true,
                  maxLength: 24,
                  onChanged: (_) {
                    if (errorMsg != null) {
                      setState(() => errorMsg = null);
                    }
                  },
                  decoration: InputDecoration(
                    labelText: s.t('联机昵称', 'Nickname'),
                    hintText: s.t('输入你在房间内显示的昵称', 'Enter your nickname'),
                    prefixIcon: const Icon(
                      Icons.badge_outlined,
                      size: 20,
                    ),
                    suffixIcon: IconButton(
                      tooltip: s.t('随机昵称', 'Random nickname'),
                      onPressed: submitting
                          ? null
                          : () {
                              ctrl.text = pickRandomFriendlyNickname(
                                s.isZh,
                                avoid: ctrl.text,
                              );
                              if (errorMsg != null) {
                                setState(() => errorMsg = null);
                              }
                            },
                      icon: const Icon(Icons.auto_awesome_outlined, size: 19),
                    ),
                    counterText: '',
                    errorText: errorMsg,
                  ),
                ),
                if (controller.snapshot.session.isActive) ...[
                  const SizedBox(height: 8),
                  Text(
                    s.t(
                      '提示：当前已联机，新昵称将在下次重连时同步给房间内成员。',
                      'Note: takes effect on next reconnect.',
                    ),
                    style: Theme.of(ctx).textTheme.bodySmall?.copyWith(
                          color: Theme.of(ctx).colorScheme.primary,
                        ),
                  ),
                ],
              ],
            ),
          ),
          actions: [
            TextButton(
              onPressed: submitting ? null : () => Navigator.pop(ctx),
              child: Text(s.t('取消', 'Cancel')),
            ),
            FilledButton(
              onPressed: submitting
                  ? null
                  : () async {
                      final next = ctrl.text.trim();
                      if (next.isEmpty) {
                        setState(
                          () => errorMsg =
                              s.t('昵称不能为空', 'Nickname cannot be empty'),
                        );
                        return;
                      }
                      setState(() {
                        submitting = true;
                        errorMsg = null;
                      });
                      try {
                        await controller.updateSettings(
                          controller.settings.copyWith(
                            nickname: next,
                            nicknameCustomized: true,
                          ),
                        );
                        if (ctx.mounted) {
                          Navigator.pop(ctx, next);
                        }
                      } catch (e) {
                        if (ctx.mounted) {
                          setState(() {
                            submitting = false;
                            errorMsg = e.toString();
                          });
                        }
                      }
                    },
              child: Text(
                submitting ? s.t('保存中...', 'Saving...') : s.t('保存昵称', 'Save'),
              ),
            ),
          ],
        ),
      ),
    ),
  );

  if (savedNick != null && context.mounted) {
    context.showToast(
      s.t('昵称已更新为「$savedNick」', 'Nickname saved: $savedNick'),
    );
  }
}

Widget _buildInvitePreviewCard(
  BuildContext ctx,
  AppController controller,
  InvitePayload payload,
) {
  final s = controller.strings;
  final cs = Theme.of(ctx).colorScheme;
  final tt = Theme.of(ctx).textTheme;

  final hasFriendlyLabel =
      payload.label != null && payload.label!.trim().isNotEmpty;
  final titleText = hasFriendlyLabel
      ? '${payload.label!.trim()}  (${payload.roomName})'
      : s.t('房间号：${payload.roomName}', 'Room: ${payload.roomName}');

  return Container(
    width: double.infinity,
    padding: const EdgeInsets.all(14),
    decoration: BoxDecoration(
      color: cs.secondaryContainer.withValues(alpha: 0.72),
      borderRadius: BorderRadius.circular(14),
    ),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          titleText,
          style: tt.titleSmall?.copyWith(
            fontWeight: FontWeight.w700,
            color: cs.onSecondaryContainer,
          ),
        ),
        const SizedBox(height: 8),
        Wrap(
          spacing: 6,
          runSpacing: 6,
          children: [
            TonalBadge(
              icon: payload.recommendedMode == 'tun'
                  ? Icons.router_outlined
                  : Icons.swap_horiz_rounded,
              backgroundColor: cs.primaryContainer,
              foregroundColor: cs.onPrimaryContainer,
              label: payload.recommendedMode == 'tun'
                  ? 'TUN 虚拟局域网'
                  : (Platform.isAndroid
                      ? s.t('免 VPN 模式', 'No-TUN')
                      : s.t('免权限隧道', 'No-TUN')),
            ),
            TonalBadge(
              icon: Icons.dns_outlined,
              label: !payload.usePublicRelays
                  ? s.t(
                      '${payload.peerUris.length} 个私服节点',
                      '${payload.peerUris.length} private',
                    )
                  : (payload.peerUris.isEmpty
                      ? s.t('自动公共节点', 'Auto Public')
                      : s.t('公共 + 锚点节点', 'Public + Anchor')),
            ),
            if (payload.broadcastRelay)
              TonalBadge(
                icon: Icons.campaign_outlined,
                label: s.t('含局域网广播', 'LAN Broadcast'),
              ),
            for (final pid in payload.gamePresets)
              TonalBadge(
                icon: Icons.sports_esports_outlined,
                label: _presetDisplayName(controller, pid),
              ),
            if (payload.customPortForwards.isNotEmpty)
              TonalBadge(
                icon: Icons.lan_outlined,
                label: s.t(
                  '+${payload.customPortForwards.length} 自定义端口',
                  '+${payload.customPortForwards.length} ports',
                ),
              ),
            if (payload.civ6AddonSuggested)
              TonalBadge(
                icon: Icons.extension_outlined,
                label: s.t('文明 6 插件', 'Civ VI Plugin'),
              ),
          ],
        ),
      ],
    ),
  );
}

/// Shared execution flow after user confirms joining an InvitePayload.
/// By default (`saveToRooms == false`), joining starts a temporary (ephemeral) session
/// without cluttering the Dashboard's "Saved Rooms" list.
Future<void> _executeImportAction(
  BuildContext context,
  AppController controller,
  InvitePayload payload, {
  required String action,
  required String secretOverride,
  bool saveToRooms = false,
}) async {
  final s = controller.strings;
  try {
    var concurrent = false;
    final anyActive = controller.snapshot.activeSessionCount > 0 ||
        controller.snapshot.session.isActive;
    final canMulti = controller.snapshot.supportsMultiSession;
    if (action == 'connect' &&
        anyActive &&
        controller.snapshot.session.roomName != payload.roomName &&
        context.mounted) {
      final choice = await showMd3Dialog<String>(
        context: context,
        builder: (ctx) => AlertDialog(
          icon: Icon(
            canMulti ? Icons.hub_outlined : Icons.swap_horiz_rounded,
          ),
          title: Text(
            canMulti
                ? s.t('加入「${payload.roomName}」', 'Join "${payload.roomName}"')
                : s.t('切换联机房间？', 'Switch Active Room?'),
          ),
          content: Text(
            canMulti
                ? s.t(
                    '保留当前房间并多连「${payload.roomName}」，或断开后切换？',
                    'Keep current room(s) and join "${payload.roomName}" concurrently, or disconnect and switch.',
                  )
                : s.t(
                    '当前正在房间「${controller.snapshot.session.roomName}」联机中，立即连接将断开当前房间并加入「${payload.roomName}」。',
                    'You are currently connected to "${controller.snapshot.session.roomName}". Connecting will disconnect it and join "${payload.roomName}".',
                  ),
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(ctx, 'cancel'),
              child: Text(s.t('取消', 'Cancel')),
            ),
            if (canMulti)
              OutlinedButton(
                onPressed: () => Navigator.pop(ctx, 'replace'),
                child: Text(s.t('断开并切换', 'Switch')),
              ),
            FilledButton(
              onPressed: () => Navigator.pop(
                ctx,
                canMulti ? 'concurrent' : 'replace',
              ),
              child: Text(
                canMulti
                    ? s.t('同时连接', 'Multi-Connect')
                    : s.t('断开并切换', 'Disconnect & Join'),
              ),
            ),
          ],
        ),
      );
      if (choice == null || choice == 'cancel') return;
      concurrent = choice == 'concurrent';
    }

    if (action == 'save' || saveToRooms) {
      final isConnecting = action == 'connect';
      final room = await controller.importInviteAsRoom(
        payload,
        secretOverride: secretOverride,
      );
      var started = false;
      if (isConnecting && context.mounted) {
        final ready = await ensureCoreElevatedForRoom(
          context,
          controller,
          roomId: room.id,
          expectedMode: room.mode,
        );
        if (!ready) return;
        await controller.startActiveRoom(
          roomId: room.id,
          concurrent: concurrent,
        );
        started = true;
      }
      if (context.mounted) {
        context.showToast(
          started
              ? s.t('已保存并正在连接好友房间', 'Saved & connecting')
              : s.t('已保存到常用房间', 'Saved to rooms'),
        );
      }
      return;
    }

    // Ephemeral temporary join — zero clutter in Saved Rooms!
    if (!context.mounted) return;
    final resolvedMode = await resolveElevatedModeForTemporarySession(
      context,
      controller,
      desiredMode: payload.recommendedMode,
    );
    if (resolvedMode == null) return;
    await controller.joinInviteTemporary(
      payload,
      secretOverride: secretOverride,
      modeOverride: resolvedMode,
      concurrent: concurrent,
    );
    if (context.mounted) {
      context.showToast(
        s.t('已以临时房间加入，不会占用常用房间列表', 'Joined as temporary room'),
      );
    }
  } catch (e) {
    if (context.mounted) context.showToast(e.toString());
  }
}

/// Auto-prompt dialog shown when LanLink detects a fresh `lanlink://v1/...` link in the clipboard!
Future<void> showClipboardInvitePromptDialog(
  BuildContext context,
  AppController controller,
  InvitePayload payload,
) async {
  final s = controller.strings;
  final needsSecret =
      payload.roomSecret == null || payload.roomSecret!.isEmpty;
  final secretCtrl = TextEditingController();
  var saveToRooms = false;
  var popped = false;

  final result = await showMd3Dialog<(String, String)>(
    context: context,
    builder: (ctx) => DialogControllerScope(
      notifiers: [secretCtrl],
      child: StatefulBuilder(
        builder: (ctx, setState) => AlertDialog(
          icon: const Icon(Icons.content_paste_go_rounded),
          title: Text(s.t('检测到剪贴板联机链接', 'Invite Link Detected in Clipboard')),
          content: SizedBox(
            width: responsiveDialogWidth(ctx, 540),
            child: SingleChildScrollView(
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    s.t(
                      '默认以临时房间加入，可按需收藏：',
                      'Joins as a temporary room by default without cluttering Saved Rooms:',
                    ),
                    style: Theme.of(ctx).textTheme.bodyMedium?.copyWith(
                          color: Theme.of(ctx).colorScheme.onSurfaceVariant,
                        ),
                  ),
                  const SizedBox(height: 12),
                  _buildInvitePreviewCard(ctx, controller, payload),
                  if (needsSecret) ...[
                    const SizedBox(height: 12),
                    TextField(
                      controller: secretCtrl,
                      decoration: InputDecoration(
                        labelText:
                            s.t('请输入好友告知的房间密码', 'Room Password from Host'),
                        prefixIcon:
                            const Icon(Icons.lock_outline_rounded, size: 20),
                      ),
                    ),
                  ],
                  const SizedBox(height: 8),
                  CheckboxListTile(
                    contentPadding: const EdgeInsets.symmetric(
                      horizontal: 10,
                      vertical: 2,
                    ),
                    controlAffinity: ListTileControlAffinity.leading,
                    dense: true,
                    shape: RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(12),
                    ),
                    value: saveToRooms,
                    onChanged: (v) => setState(() => saveToRooms = v ?? false),
                    title: Text(
                      s.t('同时保存到「常用房间」', 'Also save to Saved Rooms'),
                    ),
                  ),
                ],
              ),
            ),
          ),
          actions: [
            TextButton(
              onPressed: () {
                if (popped) return;
                popped = true;
                Navigator.pop(ctx);
              },
              child: Text(s.t('忽略', 'Ignore')),
            ),
            OutlinedButton(
              onPressed: () {
                if (popped) return;
                popped = true;
                Navigator.pop(ctx, ('save', secretCtrl.text.trim()));
              },
              child: Text(s.t('仅保存', 'Save')),
            ),
            FilledButton.icon(
              onPressed: () {
                if (popped) return;
                popped = true;
                Navigator.pop(ctx, ('connect', secretCtrl.text.trim()));
              },
              icon: const Icon(Icons.bolt_rounded, size: 18),
              label: Text(s.t('立即加入', 'Join Now')),
            ),
          ],
        ),
      ),
    ),
  );

  if (result != null && context.mounted) {
    final (action, secret) = result;
    await _executeImportAction(
      context,
      controller,
      payload,
      action: action,
      secretOverride: secret,
      saveToRooms: saveToRooms,
    );
  }
}

/// Paste-Invite dialog (auto-reads clipboard if it already holds an invite link!).
Future<void> showImportInviteDialog(
  BuildContext context,
  AppController controller,
) async {
  final s = controller.strings;
  final inputCtrl = TextEditingController();
  final secretCtrl = TextEditingController();
  InvitePayload? parsed;
  String? errorMsg;

  // Pre-fill directly from clipboard if it contains a valid lanlink://v1/... link
  try {
    final clip = await Clipboard.getData(Clipboard.kTextPlain);
    final extracted = extractInviteCode(clip?.text);
    if (extracted != null) {
      inputCtrl.text = extracted;
      parsed = await controller.parseInvite(extracted);
    }
  } catch (_) {}

  if (!context.mounted) {
    inputCtrl.dispose();
    secretCtrl.dispose();
    return;
  }

  var parseSeq = 0;
  var saveToRooms = false;
  var popped = false;

  final result = await showMd3Dialog<(String, String)>(
    context: context,
    builder: (ctx) => DialogControllerScope(
      notifiers: [inputCtrl, secretCtrl],
      child: StatefulBuilder(
        builder: (ctx, setState) {
          Future<void> tryParse() async {
            final seq = ++parseSeq;
            if (!ctx.mounted) return;
            final raw = extractInviteCode(inputCtrl.text) ?? inputCtrl.text.trim();
            if (raw.isEmpty) {
              setState(() {
                parsed = null;
                errorMsg = null;
              });
              return;
            }
            try {
              final res = await controller.parseInvite(raw);
              if (!ctx.mounted || seq != parseSeq) return;
              setState(() {
                parsed = res;
                errorMsg = null;
              });
            } catch (e) {
              if (!ctx.mounted || seq != parseSeq) return;
              setState(() {
                parsed = null;
                errorMsg = e.toString();
              });
            }
          }

          final needsSecret = parsed != null &&
              (parsed!.roomSecret == null || parsed!.roomSecret!.isEmpty);

          return AlertDialog(
            icon: const Icon(Icons.content_paste_go_rounded),
            title: Text(s.t('粘贴口令加入', 'Join via Invite')),
            content: SizedBox(
              width: responsiveDialogWidth(ctx, 540),
              child: SingleChildScrollView(
                padding: const EdgeInsets.only(top: 6),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    TextField(
                      controller: inputCtrl,
                      minLines: 1,
                      maxLines: 4,
                      onChanged: (_) => tryParse(),
                      decoration: InputDecoration(
                        labelText: s.t('邀请口令或聊天消息', 'Invite Message or Link'),
                        hintText: s.t(
                          '整条粘贴好友发的邀请即可自动识别',
                          'Paste friend\'s invite message or link',
                        ),
                        errorText: errorMsg,
                        suffixIcon: IconButton(
                          tooltip: s.t('从剪贴板粘贴', 'Paste'),
                          onPressed: () async {
                            try {
                              final clip =
                                  await Clipboard.getData(Clipboard.kTextPlain);
                              if (!ctx.mounted) return;
                              final txt = clip?.text?.trim();
                              if (txt != null && txt.isNotEmpty) {
                                inputCtrl.text = extractInviteCode(txt) ?? txt;
                                await tryParse();
                              }
                            } catch (_) {}
                          },
                          icon: const Icon(Icons.content_paste_rounded, size: 18),
                        ),
                      ),
                    ),
                    if (parsed != null) ...[
                      const SizedBox(height: 14),
                      _buildInvitePreviewCard(ctx, controller, parsed!),
                    ],
                    if (needsSecret) ...[
                      const SizedBox(height: 12),
                      TextField(
                        controller: secretCtrl,
                        decoration: InputDecoration(
                          labelText: s.t('好友口头告知的房间密码', 'Room Password from Host'),
                          prefixIcon:
                              const Icon(Icons.lock_outline_rounded, size: 20),
                        ),
                      ),
                    ],
                    if (parsed != null) ...[
                      const SizedBox(height: 8),
                      CheckboxListTile(
                        contentPadding: const EdgeInsets.symmetric(
                          horizontal: 10,
                          vertical: 2,
                        ),
                        controlAffinity: ListTileControlAffinity.leading,
                        dense: true,
                        shape: RoundedRectangleBorder(
                          borderRadius: BorderRadius.circular(12),
                        ),
                        value: saveToRooms,
                        onChanged: (v) =>
                            setState(() => saveToRooms = v ?? false),
                        title: Text(
                          s.t('同时保存到「常用房间」', 'Also save to Saved Rooms'),
                        ),
                      ),
                    ],
                  ],
                ),
              ),
            ),
            actions: [
              TextButton(
                onPressed: () {
                  if (popped) return;
                  popped = true;
                  Navigator.pop(ctx);
                },
                child: Text(s.t('取消', 'Cancel')),
              ),
              if (parsed != null) ...[
                OutlinedButton(
                  onPressed: () {
                    if (popped) return;
                    popped = true;
                    Navigator.pop(ctx, ('save', secretCtrl.text.trim()));
                  },
                  child: Text(s.t('仅保存', 'Save')),
                ),
                FilledButton.icon(
                  onPressed: () {
                    if (popped) return;
                    popped = true;
                    Navigator.pop(ctx, ('connect', secretCtrl.text.trim()));
                  },
                  icon: const Icon(Icons.bolt_rounded, size: 18),
                  label: Text(s.t('立即加入', 'Join Now')),
                ),
              ],
            ],
          );
        },
      ),
    ),
  );

  if (parsed != null && result != null && context.mounted) {
    final (action, secret) = result;
    await _executeImportAction(
      context,
      controller,
      parsed!,
      action: action,
      secretOverride: secret,
      saveToRooms: saveToRooms,
    );
  }
}

/// Share Invite dialog showing everything packed into the link (mode, presets, broadcast, relays).
Future<void> showShareInviteDialog(
  BuildContext context,
  AppController controller, {
  String? roomId,
}) async {
  final s = controller.strings;
  var includeSecret = true;
  var includeRelays = true;
  String? generated;
  String? errorMsg;

  Future<String?> buildNow() async {
    return controller.generateInvite(
      includeSecret: includeSecret,
      includeRelays: includeRelays,
      roomId: roomId,
    );
  }

  try {
    generated = await buildNow();
  } catch (e) {
    errorMsg = e.toString();
  }
  if (!context.mounted) return;

  final snap = controller.snapshot;
  final isLive = snap.session.isActive;
  final activePresets = controller.activeGenericPresets;
  final broadcastOn = isLive
      ? (snap.broadcastRelay.enabled &&
          (snap.broadcastRelay.ownerSessionId == null ||
              snap.broadcastRelay.ownerSessionId == snap.session.sessionId))
      : (snap.activeRoom?.broadcastRelay ?? false);
  final civ6On = isLive
      ? (snap.civ6.enabled &&
          (snap.civ6.ownerSessionId == null ||
              snap.civ6.ownerSessionId == snap.session.sessionId))
      : (snap.activeRoom?.civ6Addon ?? false);
  final isTun = controller.isTunEnabled;

  var regenSeq = 0;
  var regenerating = false;

  await showMd3Dialog<void>(
    context: context,
    builder: (ctx) => StatefulBuilder(
      builder: (ctx, setState) {
        final cs = Theme.of(ctx).colorScheme;
        final tt = Theme.of(ctx).textTheme;

        Future<void> regen() async {
          final seq = ++regenSeq;
          setState(() {
            regenerating = true;
            generated = null;
            errorMsg = null;
          });
          try {
            final code = await buildNow();
            if (!ctx.mounted || seq != regenSeq) return;
            setState(() {
              generated = code;
              errorMsg = null;
              regenerating = false;
            });
          } catch (e) {
            if (!ctx.mounted || seq != regenSeq) return;
            setState(() {
              generated = null;
              errorMsg = e.toString();
              regenerating = false;
            });
          }
        }

        return AlertDialog(
          icon: const Icon(Icons.share_rounded),
          title: Text(s.t('分享一键联机链接', 'Share Invite Link')),
          content: SizedBox(
            width: responsiveDialogWidth(ctx, 560),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  s.t(
                    '复制口令发给好友，打开 LanLink 即可加入：',
                    'Friends just copy this link — LanLink auto-detects it and syncs your setup in one click:',
                  ),
                  style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
                ),
                const SizedBox(height: 10),
                Wrap(
                  spacing: 6,
                  runSpacing: 6,
                  children: [
                    TonalBadge(
                      icon: isTun
                          ? Icons.router_outlined
                          : Icons.swap_horiz_rounded,
                      backgroundColor: cs.primaryContainer,
                      foregroundColor: cs.onPrimaryContainer,
                      label: isTun
                          ? 'TUN 模式'
                          : (Platform.isAndroid
                              ? s.t('免 VPN 模式', 'No-TUN')
                              : s.t('免权限模式', 'No-TUN')),
                    ),
                    if (broadcastOn)
                      TonalBadge(
                        icon: Icons.campaign_outlined,
                        label: s.t('局域网广播', 'Broadcast'),
                      ),
                    for (final p in activePresets)
                      TonalBadge(
                        icon: Icons.sports_esports_outlined,
                        label: s.isZh ? p.nameZh : p.nameEn,
                      ),
                    if (civ6On)
                      TonalBadge(
                        icon: Icons.extension_outlined,
                        label: s.t('文明 6 插件', 'Civ VI'),
                      ),
                  ],
                ),
                const SizedBox(height: 12),
                _buildDialogSwitchRow(
                  ctx,
                  value: includeSecret,
                  onChanged: regenerating
                      ? null
                      : (v) async {
                          setState(() => includeSecret = v);
                          await regen();
                        },
                  title: s.t('包含房间密码', 'Include room password'),
                  subtitle: s.t(
                    '关闭后仅分享房间号，密码可另行告知',
                    'Disable to share password separately',
                  ),
                ),
                const SizedBox(height: 8),
                _buildDialogSwitchRow(
                  ctx,
                  value: includeRelays,
                  onChanged: regenerating
                      ? null
                      : (v) async {
                          setState(() => includeRelays = v);
                          await regen();
                        },
                  title: s.t('同步可用节点', 'Sync available nodes'),
                  subtitle: s.t(
                    '帮助双方连入相同中继以加速发现',
                    'Helps peers connect through shared relays',
                  ),
                ),
                const SizedBox(height: 10),
                if (regenerating)
                  const Padding(
                    padding: EdgeInsets.symmetric(vertical: 8),
                    child: LinearProgressIndicator(minHeight: 3),
                  )
                else if (errorMsg != null)
                  Text(errorMsg!, style: TextStyle(color: cs.error))
                else if (generated != null)
                  Container(
                    width: double.infinity,
                    padding: const EdgeInsets.all(12),
                    decoration: BoxDecoration(
                      color: cs.surfaceContainerLow,
                      borderRadius: BorderRadius.circular(12),
                      border: Border.all(
                        color: cs.outlineVariant.withValues(alpha: 0.7),
                      ),
                    ),
                    child: SelectableText(
                      generated!,
                      maxLines: 4,
                      style: const TextStyle(
                        fontFamily: kLanLinkMonoFontFamily,
                        fontFamilyFallback: kLanLinkMonoFontFallback,
                        fontSize: 12,
                      ),
                    ),
                  ),
              ],
            ),
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(ctx),
              child: Text(s.t('关闭', 'Close')),
            ),
            FilledButton.icon(
              onPressed: (regenerating || generated == null)
                  ? null
                  : () async {
                      final codeToCopy = generated!;
                      controller.markInviteCopied(codeToCopy);
                      final msg = buildFriendlyInviteMessage(
                        codeToCopy,
                        isZh: s.isZh,
                        roomLabel: resolveInviteRoomLabel(
                          controller,
                          roomId: roomId,
                        ),
                      );
                      try {
                        await Clipboard.setData(ClipboardData(text: msg));
                      } catch (e) {
                        if (context.mounted) context.showToast(e.toString());
                        return;
                      }
                      if (ctx.mounted) {
                        Navigator.pop(ctx);
                      }
                      if (context.mounted) {
                        context.showToast(
                          s.t(
                            '已复制邀请口令，发给好友即可自动进房',
                            'Invite copied — paste to chat for friends',
                          ),
                        );
                      }
                    },
              icon: const Icon(Icons.copy_rounded, size: 18),
              label: Text(s.t('复制邀请口令', 'Copy Invite')),
            ),
          ],
        );
      },
    ),
  );
}

/// Rounded, evenly padded dialog switch row that prevents labels from ever touching card/hover borders.
Widget _buildDialogSwitchRow(
  BuildContext context, {
  required bool value,
  required ValueChanged<bool>? onChanged,
  required String title,
  String? subtitle,
  Widget? extraContent,
}) {
  final cs = Theme.of(context).colorScheme;
  final tt = Theme.of(context).textTheme;
  return Container(
    decoration: BoxDecoration(
      color: cs.surfaceContainerLow,
      borderRadius: BorderRadius.circular(12),
      border: Border.all(
        color: cs.outlineVariant.withValues(alpha: 0.55),
      ),
    ),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Material(
          color: Colors.transparent,
          borderRadius: BorderRadius.circular(12),
          clipBehavior: Clip.antiAlias,
          child: InkWell(
            onTap: onChanged == null ? null : () => onChanged(!value),
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
              child: Row(
                children: [
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          title,
                          style: tt.titleSmall?.copyWith(
                            fontSize: 14.5,
                            fontWeight: FontWeight.w700,
                            color: cs.onSurface,
                          ),
                        ),
                        if (subtitle != null && subtitle.isNotEmpty) ...[
                          const SizedBox(height: 3),
                          Text(
                            subtitle,
                            style: tt.bodySmall?.copyWith(
                              fontSize: 12.5,
                              height: 1.4,
                              color: cs.onSurfaceVariant,
                            ),
                          ),
                        ],
                      ],
                    ),
                  ),
                  const SizedBox(width: 12),
                  Switch(
                    value: value,
                    onChanged: onChanged,
                  ),
                ],
              ),
            ),
          ),
        ),
        if (extraContent != null)
          Padding(
            padding: const EdgeInsets.fromLTRB(14, 0, 14, 14),
            child: extraContent,
          ),
      ],
    ),
  );
}
