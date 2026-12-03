import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../models/app_models.dart';
import '../state/app_controller.dart';

class LobbyPage extends StatefulWidget {
  const LobbyPage({super.key, required this.controller});

  final AppController controller;

  @override
  State<LobbyPage> createState() => _LobbyPageState();
}

class _LobbyPageState extends State<LobbyPage> {
  final _roomNameCtrl = TextEditingController();
  final _roomSecretCtrl = TextEditingController();
  final _nicknameCtrl = TextEditingController();
  final _customPeerCtrl = TextEditingController();
  bool _obscureSecret = true;

  @override
  void initState() {
    super.initState();
    _syncFromController();
  }

  void _syncFromController() {
    final c = widget.controller;
    if (_roomNameCtrl.text.isEmpty && c.draftRoomName.isNotEmpty) {
      _roomNameCtrl.text = c.draftRoomName;
    }
    if (_roomSecretCtrl.text.isEmpty && c.draftRoomSecret.isNotEmpty) {
      _roomSecretCtrl.text = c.draftRoomSecret;
    }
    if (_nicknameCtrl.text.isEmpty && c.draftNickname.isNotEmpty) {
      _nicknameCtrl.text = c.draftNickname;
    }
  }

  @override
  void dispose() {
    _roomNameCtrl.dispose();
    _roomSecretCtrl.dispose();
    _nicknameCtrl.dispose();
    _customPeerCtrl.dispose();
    super.dispose();
  }

  void _toast(String msg) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(msg)));
  }

  Future<void> _onConnect() async {
    final c = widget.controller;
    final s = c.strings;
    final room = _roomNameCtrl.text.trim();
    final secret = _roomSecretCtrl.text.trim();
    final nick = _nicknameCtrl.text.trim();

    if (room.isEmpty) {
      _toast(s.t('请先填写房间名称', 'Please enter a room name'));
      return;
    }
    if (secret.isEmpty) {
      _toast(s.t('请填写房间密码（用于端到端加密）', 'Please enter a room password'));
      return;
    }

    final peers = <String>[
      ...c.selectedRelayUris,
      if (_customPeerCtrl.text.trim().isNotEmpty) _customPeerCtrl.text.trim(),
    ];

    try {
      await c.startSession(
        role: c.draftRole,
        nickname: nick.isEmpty ? c.settings.nickname : nick,
        roomName: room,
        roomSecret: secret,
        mode: c.draftMode,
        peerUris: peers,
      );
      _toast(s.t('联机房间已启动！', 'Room session started!'));
    } catch (e) {
      _toast(e.toString());
    }
  }

  Future<void> _showImportInviteDialog() async {
    final c = widget.controller;
    final s = c.strings;
    final inputCtrl = TextEditingController();

    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        icon: const Icon(Icons.qr_code_scanner_rounded),
        title: Text(s.t('导入邀请码一键填表', 'Import Invite Code')),
        content: SizedBox(
          width: 440,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                s.t(
                  '粘贴好友发来的 lanlink://v1/... 邀请码，将自动填入房间名、中继地址和推荐模式。',
                  'Paste a lanlink://v1/... code from your friend to auto-fill room settings.',
                ),
              ),
              const SizedBox(height: 16),
              TextField(
                controller: inputCtrl,
                maxLines: 3,
                decoration: InputDecoration(
                  labelText: s.t('邀请码', 'Invite Code'),
                  hintText: 'lanlink://v1/...',
                ),
              ),
            ],
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: Text(s.t('取消', 'Cancel')),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(ctx, true),
            child: Text(s.t('解析并填入', 'Import')),
          ),
        ],
      ),
    );

    if (ok == true && inputCtrl.text.trim().isNotEmpty) {
      try {
        final payload = await c.importInviteCode(inputCtrl.text.trim());
        setState(() {
          _roomNameCtrl.text = payload.roomName;
          if (payload.roomSecret != null && payload.roomSecret!.isNotEmpty) {
            _roomSecretCtrl.text = payload.roomSecret!;
          }
          if (payload.peerUris.isNotEmpty) {
            final savedUris = c.snapshot.relays.map((r) => r.uri).toSet();
            final extras =
                payload.peerUris.where((u) => !savedUris.contains(u)).toList();
            if (extras.isNotEmpty) {
              _customPeerCtrl.text = extras.first;
            }
          }
        });
        if (payload.civ6AddonSuggested) {
          _toast(s.t(
            '已填入房间信息！提示：房主启用了「文明6专属增强」，请前往「游戏增强」页开启。',
            'Room imported! Host enabled the optional Civ VI add-on.',
          ));
        } else {
          _toast(s.t('已解析邀请码并填入表单！', 'Invite imported!'));
        }
      } catch (e) {
        _toast(e.toString());
      }
    }
    inputCtrl.dispose();
  }

  Future<void> _showShareInviteDialog() async {
    final c = widget.controller;
    final s = c.strings;
    var includeSecret = false;
    var includeRelays = true;
    String? generated;
    String? errorMsg;

    await showDialog<void>(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setDialogState) {
          Future<void> buildCode() async {
            try {
              final code = await c.generateInvite(
                includeSecret: includeSecret,
                includeRelays: includeRelays,
              );
              setDialogState(() {
                generated = code;
                errorMsg = null;
              });
            } catch (e) {
              setDialogState(() {
                errorMsg = e.toString();
              });
            }
          }

          return AlertDialog(
            icon: const Icon(Icons.share_rounded),
            title: Text(s.t('生成安全邀请码', 'Share Room Invite')),
            content: SizedBox(
              width: 460,
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  SwitchListTile(
                    contentPadding: EdgeInsets.zero,
                    value: includeSecret,
                    onChanged: (v) {
                      setDialogState(() {
                        includeSecret = v;
                        generated = null;
                      });
                    },
                    title: Text(s.t('在邀请码中包含房间密码', 'Include room password')),
                    subtitle: Text(
                      s.t(
                        '发到公共群聊时建议关闭，口令单独私发更安全',
                        'Keep off when posting in public chats',
                      ),
                    ),
                  ),
                  SwitchListTile(
                    contentPadding: EdgeInsets.zero,
                    value: includeRelays,
                    onChanged: (v) {
                      setDialogState(() {
                        includeRelays = v;
                        generated = null;
                      });
                    },
                    title: Text(s.t('包含中继节点地址', 'Include relay server URI')),
                  ),
                  const SizedBox(height: 12),
                  if (errorMsg != null)
                    Text(
                      errorMsg!,
                      style:
                          TextStyle(color: Theme.of(ctx).colorScheme.error),
                    ),
                  if (generated != null)
                    Container(
                      width: double.infinity,
                      padding: const EdgeInsets.all(12),
                      decoration: BoxDecoration(
                        color: Theme.of(ctx).colorScheme.surfaceContainerHigh,
                        borderRadius: BorderRadius.circular(12),
                      ),
                      child: SelectableText(
                        generated!,
                        style: const TextStyle(
                          fontFamily: 'monospace',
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
              if (generated == null)
                FilledButton.icon(
                  onPressed: buildCode,
                  icon: const Icon(Icons.auto_awesome_rounded),
                  label: Text(s.t('生成邀请码', 'Generate')),
                )
              else
                FilledButton.icon(
                  onPressed: () async {
                    await Clipboard.setData(ClipboardData(text: generated!));
                    if (ctx.mounted) Navigator.pop(ctx);
                    _toast(s.t('邀请码已复制到剪贴板', 'Invite copied to clipboard'));
                  },
                  icon: const Icon(Icons.copy_rounded),
                  label: Text(s.t('复制邀请码', 'Copy Code')),
                ),
            ],
          );
        },
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    _syncFromController();
    final c = widget.controller;
    final s = c.strings;
    final cs = Theme.of(context).colorScheme;
    final snap = c.snapshot;
    final session = snap.session;

    return SingleChildScrollView(
      padding: const EdgeInsets.all(24),
      child: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 1040),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              _buildHeroStatusCard(context, session, snap.peers, cs),
              const SizedBox(height: 20),
              if (!snap.diagnostics.isElevatedAdmin &&
                  c.draftMode == 'tun' &&
                  !session.isActive) ...[
                _buildAdminHintBanner(context, cs),
                const SizedBox(height: 16),
              ],
              _buildRoomConfigCard(context, snap, cs),
              const SizedBox(height: 20),
              _buildPeersCard(context, snap.peers, cs),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildHeroStatusCard(
    BuildContext context,
    ActiveSessionInfo session,
    List<PeerInfo> peers,
    ColorScheme cs,
  ) {
    final s = widget.controller.strings;
    final tt = Theme.of(context).textTheme;
    final isConnected = session.isConnected;
    final isError = session.status == 'error';

    final containerColor = isConnected
        ? cs.primaryContainer
        : isError
            ? cs.errorContainer
            : cs.surfaceContainerHigh;
    final onContainerColor = isConnected
        ? cs.onPrimaryContainer
        : isError
            ? cs.onErrorContainer
            : cs.onSurface;

    final statusText = switch (session.status) {
      'connected' => s.statusConnected,
      'starting' => s.statusStarting,
      'error' => s.statusError,
      _ => s.statusDisconnected,
    };

    return Card(
      color: containerColor,
      child: Padding(
        padding: const EdgeInsets.all(24),
        child: Wrap(
          spacing: 24,
          runSpacing: 16,
          alignment: WrapAlignment.spaceBetween,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                CircleAvatar(
                  radius: 26,
                  backgroundColor: isConnected ? cs.primary : cs.surface,
                  foregroundColor: isConnected ? cs.onPrimary : cs.primary,
                  child: Icon(
                    isConnected
                        ? Icons.lan_rounded
                        : isError
                            ? Icons.error_outline_rounded
                            : Icons.hub_outlined,
                    size: 28,
                  ),
                ),
                const SizedBox(width: 16),
                Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      statusText,
                      style: tt.headlineSmall?.copyWith(
                        color: onContainerColor,
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                    const SizedBox(height: 4),
                    Text(
                      isConnected
                          ? s.t(
                              '房间：${session.roomName} · 本机虚拟 IP：${session.virtualIp} · 在线 ${peers.isEmpty ? 1 : peers.length} 人',
                              'Room: ${session.roomName} · Virtual IP: ${session.virtualIp} · ${peers.isEmpty ? 1 : peers.length} online',
                            )
                          : session.errorMessage ??
                              s.t(
                                '统一基于 EasyTier 端到端加密组网，支持 P2P 自动打洞与自建 VPS 中继',
                                'End-to-end encrypted EasyTier mesh with automatic P2P & VPS relay',
                              ),
                      style: tt.bodyMedium?.copyWith(color: onContainerColor),
                    ),
                  ],
                ),
              ],
            ),
            Wrap(
              spacing: 10,
              runSpacing: 10,
              children: [
                if (isConnected) ...[
                  FilledButton.tonalIcon(
                    onPressed: () async {
                      await Clipboard.setData(
                        ClipboardData(text: session.virtualIp),
                      );
                      _toast(s.t(
                        '已复制虚拟 IP: ${session.virtualIp}',
                        'Copied virtual IP: ${session.virtualIp}',
                      ));
                    },
                    icon: const Icon(Icons.copy_rounded, size: 18),
                    label: Text(session.virtualIp),
                  ),
                  FilledButton.tonalIcon(
                    onPressed: _showShareInviteDialog,
                    icon: const Icon(Icons.share_rounded, size: 18),
                    label: Text(s.t('分享邀请码', 'Share Invite')),
                  ),
                  FilledButton.icon(
                    style: FilledButton.styleFrom(
                      backgroundColor: cs.error,
                      foregroundColor: cs.onError,
                    ),
                    onPressed: widget.controller.busy
                        ? null
                        : () => widget.controller.stopSession(),
                    icon: const Icon(Icons.power_settings_new_rounded, size: 18),
                    label: Text(s.t('断开连接', 'Disconnect')),
                  ),
                ] else ...[
                  FilledButton.tonalIcon(
                    onPressed: _showImportInviteDialog,
                    icon: const Icon(Icons.qr_code_scanner_rounded, size: 18),
                    label: Text(s.t('粘贴邀请码加入', 'Import Invite')),
                  ),
                ],
              ],
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildAdminHintBanner(BuildContext context, ColorScheme cs) {
    final c = widget.controller;
    final s = c.strings;
    return Card(
      color: cs.tertiaryContainer,
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 12),
        child: Row(
          children: [
            Icon(Icons.shield_outlined, color: cs.onTertiaryContainer),
            const SizedBox(width: 12),
            Expanded(
              child: Text(
                s.t(
                  '当前未以管理员身份运行：虚拟局域网 (TUN) 需要管理员权限创建虚拟网卡；如不方便提权，可直接切换「免权限端口隧道」。',
                  'Not running as Administrator: TUN mode requires admin rights. Switch to Driver-free Tunnel if preferred.',
                ),
                style: Theme.of(context)
                    .textTheme
                    .bodySmall
                    ?.copyWith(color: cs.onTertiaryContainer),
              ),
            ),
            const SizedBox(width: 12),
            TextButton(
              onPressed: () {
                setState(() {
                  c.draftMode = 'no_tun';
                });
              },
              child: Text(s.t('切到免权限模式', 'Use No-TUN')),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildRoomConfigCard(
    BuildContext context,
    AppSnapshot snap,
    ColorScheme cs,
  ) {
    final c = widget.controller;
    final s = c.strings;
    final tt = Theme.of(context).textTheme;
    final disabled = snap.session.isActive;

    return Card(
      child: Padding(
        padding: const EdgeInsets.all(24),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Icon(Icons.meeting_room_outlined, color: cs.primary),
                const SizedBox(width: 10),
                Text(
                  s.t('房间配置与组网模式', 'Room Setup & Engine Mode'),
                  style: tt.titleMedium?.copyWith(fontWeight: FontWeight.w600),
                ),
              ],
            ),
            const SizedBox(height: 20),
            Wrap(
              spacing: 16,
              runSpacing: 16,
              children: [
                Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(s.t('我的身份', 'Role'), style: tt.labelLarge),
                    const SizedBox(height: 8),
                    SegmentedButton<String>(
                      segments: [
                        ButtonSegment(
                          value: 'host',
                          icon: const Icon(Icons.flag_rounded),
                          label: Text(s.t('我是房主 (10.144.144.1)', 'Host')),
                        ),
                        ButtonSegment(
                          value: 'client',
                          icon: const Icon(Icons.person_add_alt_1_rounded),
                          label: Text(s.t('加入好友房间', 'Join Room')),
                        ),
                      ],
                      selected: {c.draftRole},
                      onSelectionChanged: disabled
                          ? null
                          : (sel) => setState(() => c.draftRole = sel.first),
                    ),
                  ],
                ),
                Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(s.t('联机模式', 'Network Mode'), style: tt.labelLarge),
                    const SizedBox(height: 8),
                    SegmentedButton<String>(
                      segments: [
                        ButtonSegment(
                          value: 'tun',
                          icon: const Icon(Icons.router_outlined),
                          label: Text(s.modeTun),
                        ),
                        ButtonSegment(
                          value: 'no_tun',
                          icon: const Icon(Icons.swap_horiz_rounded),
                          label: Text(s.modeNoTun),
                        ),
                      ],
                      selected: {c.draftMode},
                      onSelectionChanged: disabled
                          ? null
                          : (sel) => setState(() => c.draftMode = sel.first),
                    ),
                  ],
                ),
              ],
            ),
            const SizedBox(height: 8),
            Text(
              c.draftMode == 'tun' ? s.modeTunDesc : s.modeNoTunDesc,
              style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
            ),
            const SizedBox(height: 20),
            LayoutBuilder(
              builder: (ctx, box) {
                final wide = box.maxWidth >= 680;
                final fields = [
                  TextField(
                    controller: _nicknameCtrl,
                    enabled: !disabled,
                    decoration: InputDecoration(
                      labelText: s.t('玩家昵称', 'Nickname'),
                      prefixIcon: const Icon(Icons.badge_outlined),
                    ),
                  ),
                  TextField(
                    controller: _roomNameCtrl,
                    enabled: !disabled,
                    decoration: InputDecoration(
                      labelText: s.t('房间名称 (双方一致)', 'Room Name'),
                      hintText: 'weekend-lan',
                      prefixIcon: const Icon(Icons.tag_rounded),
                    ),
                  ),
                  TextField(
                    controller: _roomSecretCtrl,
                    enabled: !disabled,
                    obscureText: _obscureSecret,
                    decoration: InputDecoration(
                      labelText: s.t('房间加密口令 (双方一致)', 'Room Secret'),
                      prefixIcon: const Icon(Icons.lock_outline_rounded),
                      suffixIcon: IconButton(
                        onPressed: () =>
                            setState(() => _obscureSecret = !_obscureSecret),
                        icon: Icon(
                          _obscureSecret
                              ? Icons.visibility_outlined
                              : Icons.visibility_off_outlined,
                        ),
                      ),
                    ),
                  ),
                ];
                if (wide) {
                  return Row(
                    children: [
                      Expanded(child: fields[0]),
                      const SizedBox(width: 12),
                      Expanded(child: fields[1]),
                      const SizedBox(width: 12),
                      Expanded(child: fields[2]),
                    ],
                  );
                }
                return Column(
                  children: [
                    fields[0],
                    const SizedBox(height: 12),
                    fields[1],
                    const SizedBox(height: 12),
                    fields[2],
                  ],
                );
              },
            ),
            const SizedBox(height: 20),
            Text(
              s.t('中继 / 协调节点（可选，支持多选或手动填写自建 VPS）', 'Relay / Coordination Peers'),
              style: tt.labelLarge,
            ),
            const SizedBox(height: 8),
            if (snap.relays.isNotEmpty)
              Wrap(
                spacing: 8,
                runSpacing: 8,
                children: snap.relays.map((r) {
                  final selected = c.selectedRelayUris.contains(r.uri);
                  return FilterChip(
                    selected: selected,
                    label: Text(
                      r.lastRttMs != null
                          ? '${r.name} (${r.lastRttMs!.toStringAsFixed(0)} ms)'
                          : r.name,
                    ),
                    avatar: Icon(
                      r.reachable == true
                          ? Icons.cloud_done_outlined
                          : Icons.dns_outlined,
                      size: 16,
                    ),
                    onSelected: disabled
                        ? null
                        : (v) {
                            setState(() {
                              if (v) {
                                c.selectedRelayUris.add(r.uri);
                              } else {
                                c.selectedRelayUris.remove(r.uri);
                              }
                            });
                          },
                  );
                }).toList(),
              )
            else
              Text(
                s.t(
                  '尚未保存自建 VPS 节点。你可以在「中继节点」页添加，或在下方直接输入节点地址（例如 tcp://你的VPS:11010）。',
                  'No saved VPS relays yet. Add one in the Relays tab or enter a URI below.',
                ),
                style: tt.bodySmall?.copyWith(color: cs.onSurfaceVariant),
              ),
            const SizedBox(height: 12),
            TextField(
              controller: _customPeerCtrl,
              enabled: !disabled,
              decoration: InputDecoration(
                labelText: s.t('临时中继或对端直连地址（可选）', 'Extra Relay / Peer URI (Optional)'),
                hintText: 'tcp://my.vps.com:11010',
                prefixIcon: const Icon(Icons.link_rounded),
              ),
            ),
            const SizedBox(height: 20),
            Row(
              mainAxisAlignment: MainAxisAlignment.end,
              children: [
                if (!disabled)
                  FilledButton.icon(
                    onPressed: c.busy || !c.coreConnected ? null : _onConnect,
                    icon: c.busy
                        ? const SizedBox(
                            width: 16,
                            height: 16,
                            child: CircularProgressIndicator(strokeWidth: 2),
                          )
                        : const Icon(Icons.rocket_launch_rounded),
                    label: Text(
                      c.draftRole == 'host'
                          ? s.t('启动房主并创建局域网', 'Create Room')
                          : s.t('加入好友局域网', 'Join Room'),
                    ),
                  )
                else
                  OutlinedButton.icon(
                    onPressed: c.busy ? null : () => c.stopSession(),
                    icon: const Icon(Icons.stop_circle_outlined),
                    label: Text(s.t('停止当前房间', 'Stop Room')),
                  ),
              ],
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildPeersCard(
    BuildContext context,
    List<PeerInfo> peers,
    ColorScheme cs,
  ) {
    final s = widget.controller.strings;
    final tt = Theme.of(context).textTheme;

    return Card(
      child: Padding(
        padding: const EdgeInsets.all(24),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              mainAxisAlignment: MainAxisAlignment.spaceBetween,
              children: [
                Row(
                  children: [
                    Icon(Icons.groups_rounded, color: cs.primary),
                    const SizedBox(width: 10),
                    Text(
                      s.t('在线成员与实时链路', 'Online Peers & Live Links'),
                      style: tt.titleMedium?.copyWith(fontWeight: FontWeight.w600),
                    ),
                  ],
                ),
                Chip(
                  label: Text(s.t('${peers.length} 个节点', '${peers.length} peers')),
                  visualDensity: VisualDensity.compact,
                ),
              ],
            ),
            const SizedBox(height: 16),
            if (peers.isEmpty)
              Container(
                width: double.infinity,
                padding: const EdgeInsets.all(24),
                decoration: BoxDecoration(
                  color: cs.surfaceContainer,
                  borderRadius: BorderRadius.circular(12),
                ),
                child: Column(
                  children: [
                    Icon(Icons.radar_rounded,
                        size: 36, color: cs.onSurfaceVariant),
                    const SizedBox(height: 8),
                    Text(
                      s.t(
                        '启动房间后，EasyTier RPC 将自动在此实时展示所有队友的虚拟 IP、直连/中继状态和延迟。',
                        'Once connected, EasyTier RPC will display all room peers, P2P/Relay routes, and live RTT here.',
                      ),
                      textAlign: TextAlign.center,
                      style: tt.bodyMedium?.copyWith(color: cs.onSurfaceVariant),
                    ),
                  ],
                ),
              )
            else
              ListView.separated(
                shrinkWrap: true,
                physics: const NeverScrollableScrollPhysics(),
                itemCount: peers.length,
                separatorBuilder: (_, __) => const Divider(),
                itemBuilder: (ctx, i) {
                  final p = peers[i];
                  final isP2p = p.routeType == 'p2p';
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
                          ? s.t('P2P 直连', 'P2P Direct')
                          : s.t('VPS 中继', 'Relay');

                  return ListTile(
                    contentPadding: const EdgeInsets.symmetric(vertical: 4),
                    leading: CircleAvatar(
                      backgroundColor: badgeBg,
                      foregroundColor: badgeFg,
                      child: Icon(
                        p.isSelf ? Icons.computer_rounded : Icons.person_rounded,
                      ),
                    ),
                    title: Row(
                      children: [
                        Text(
                          p.hostname,
                          style: const TextStyle(fontWeight: FontWeight.w600),
                        ),
                        const SizedBox(width: 8),
                        Container(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 8,
                            vertical: 2,
                          ),
                          decoration: BoxDecoration(
                            color: badgeBg,
                            borderRadius: BorderRadius.circular(999),
                          ),
                          child: Text(
                            routeLabel,
                            style: tt.labelSmall?.copyWith(color: badgeFg),
                          ),
                        ),
                      ],
                    ),
                    subtitle: Text(
                      '${p.virtualIp}  ·  ${p.tunnelProto.toUpperCase()}  ·  NAT: ${p.natType}',
                    ),
                    trailing: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        if (p.latencyMs != null)
                          Text(
                            '${p.latencyMs!.toStringAsFixed(1)} ms',
                            style: tt.titleSmall?.copyWith(
                              color: cs.primary,
                              fontWeight: FontWeight.w700,
                            ),
                          ),
                        const SizedBox(width: 8),
                        IconButton(
                          tooltip: s.t('复制虚拟 IP', 'Copy IP'),
                          onPressed: () async {
                            await Clipboard.setData(
                              ClipboardData(text: p.virtualIp),
                            );
                            _toast(s.t('已复制 ${p.virtualIp}', 'Copied ${p.virtualIp}'));
                          },
                          icon: const Icon(Icons.copy_rounded, size: 18),
                        ),
                      ],
                    ),
                  );
                },
              ),
          ],
        ),
      ),
    );
  }
}
