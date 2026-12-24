part of '../room_dialogs.dart';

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
            child: SingleChildScrollView(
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
        if (hasFriendlyLabel) ...[
          Text(
            payload.label!.trim(),
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: tt.labelLarge?.copyWith(
              fontWeight: FontWeight.w700,
              color: cs.onSecondaryContainer.withValues(alpha: 0.84),
            ),
          ),
          const SizedBox(height: 3),
        ],
        Row(
          children: [
            Icon(
              Icons.tag_rounded,
              size: 18,
              color: cs.primary,
            ),
            const SizedBox(width: 5),
            Expanded(
              child: Text(
                payload.roomName,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: tt.titleLarge?.copyWith(
                  fontSize: 18.5,
                  height: 1.2,
                  fontWeight: FontWeight.w800,
                  color: cs.onSecondaryContainer,
                  fontFeatures: kTabularFigures,
                ),
              ),
            ),
          ],
        ),
        const SizedBox(height: 10),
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
                  ? s.t('TUN 虚拟局域网', 'Virtual LAN (TUN)')
                  : (Platform.isAndroid
                      ? s.t('免 VPN 模式', 'No-VPN Mode')
                      : s.t('免权限模式', 'No-TUN Mode')),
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
    final effectiveSecret = (payload.roomSecret?.isNotEmpty ?? false)
        ? payload.roomSecret!
        : secretOverride;
    final runningSaved = controller.snapshot.runningSavedRoom;
    final sameSingleRunningRoom = controller.snapshot.activeSessionCount <= 1 &&
        runningSaved != null &&
        runningSaved.roomName == payload.roomName &&
        effectiveSecret.isNotEmpty &&
        runningSaved.roomSecret == effectiveSecret;
    if (action == 'connect' &&
        anyActive &&
        !sameSingleRunningRoom &&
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
          preserveRunningSessions: concurrent,
        );
        if (!ready) {
          if (context.mounted) {
            context.showToast(
              s.t('已保存到常用房间（未启动连接）', 'Saved to rooms (not connected)'),
              tone: ToastTone.info,
            );
          }
          return;
        }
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

    // Ephemeral temporary join — zero clutter in Saved Rooms.
    if (!context.mounted) return;
    final resolvedMode = await resolveElevatedModeForTemporarySession(
      context,
      controller,
      desiredMode: payload.recommendedMode,
      preserveRunningSessions: concurrent,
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

/// Auto-prompt dialog shown when LanLink detects a fresh `lanlink://v1/...` link in the clipboard.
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
              child: Text(s.t('不加入', 'Dismiss')),
            ),
            OutlinedButton(
              onPressed: () {
                if (popped) return;
                popped = true;
                Navigator.pop(ctx, ('save', secretCtrl.text.trim()));
              },
              child: Text(s.t('仅保存', 'Save Only')),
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

/// Paste-Invite dialog (auto-reads clipboard if it already holds an invite link).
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
            // Invalidate any previous parsed payload immediately so users can never submit
            // a stale invite while the updated input is still parsing asynchronously.
            setState(() {
              parsed = null;
              errorMsg = null;
            });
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
                  child: Text(s.t('仅保存', 'Save Only')),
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

/// Confirm and rotate a saved room's password (secret), optionally copying the fresh invite.
Future<RotateRoomSecretResult?> confirmAndRotateRoomSecret(
  BuildContext context,
  AppController controller, {
  required String roomId,
  required String roomLabel,
  bool isLive = false,
  bool copyToClipboard = true,
}) async {
  final s = controller.strings;
  final confirmed = await showMd3ConfirmDeleteDialog(
    context: context,
    icon: Icons.key_off_rounded,
    title: s.t('重置房间密钥？', 'Reset Room Password?'),
    message: isLive
        ? s.t(
            '重置「$roomLabel」的密钥后，旧邀请码将无法再加入本房间，当前联机将自动热重载，其他成员需使用新邀请码重新加入。',
            'Resetting "$roomLabel" prevents old invite codes from joining this room and reloads your live session. Peers must rejoin with the new invite.',
          )
        : s.t(
            '重置「$roomLabel」的密钥后，旧邀请码将无法再加入本房间，后续需将新邀请码分享给好友。',
            'Resetting "$roomLabel" prevents old invite codes from joining this room. Share the new invite with friends.',
          ),
    confirmLabel: s.t('重置密钥', 'Reset Password'),
    cancelLabel: s.t('取消', 'Cancel'),
  );
  if (!confirmed || !context.mounted) return null;
  try {
    final result = await controller.rotateRoomSecret(roomId);
    if (copyToClipboard && result.inviteCode.isNotEmpty) {
      final msg = buildFriendlyInviteMessage(
        result.inviteCode,
        isZh: s.isZh,
        roomLabel: result.room.label,
      );
      try {
        await Clipboard.setData(ClipboardData(text: msg));
        controller.markInviteCopied(result.inviteCode);
        if (context.mounted) {
          context.showToast(
            s.t(
              '密钥已重置，新邀请口令已复制到剪贴板',
              'Password reset & new invite copied',
            ),
          );
        }
      } catch (_) {
        if (context.mounted) {
          context.showToast(
            s.t(
              '密钥已重置，但复制到剪贴板失败，请点击分享重新复制',
              'Password reset, but clipboard copy failed — copy again from Share',
            ),
            tone: ToastTone.warning,
          );
        }
      }
    }
    return result;
  } catch (e) {
    if (context.mounted) context.showToast(e.toString());
    return null;
  }
}

/// Share Invite dialog showing everything packed into the link (mode, presets, broadcast, relays).
Future<void> showShareInviteDialog(
  BuildContext context,
  AppController controller, {
  String? roomId,
}) async {
  final s = controller.strings;
  // Pin target room / ephemeral session identity BEFORE the first async RPC so focus switches
  // or disconnects during generation/regeneration can never cross-contaminate another room's invite!
  final snap = controller.snapshot;
  final resolvedRoomId = (roomId != null && roomId.isNotEmpty)
      ? roomId
      : (snap.session.isActive
          ? ((snap.session.roomId != null && snap.session.roomId!.isNotEmpty)
              ? snap.session.roomId
              : null)
          : snap.activeRoom?.id);
  final pinnedEphemeralSessionId =
      (resolvedRoomId == null && snap.session.isActive && snap.session.sessionId.isNotEmpty)
          ? snap.session.sessionId
          : null;
  final pinnedLabel = resolveInviteRoomLabel(controller, roomId: resolvedRoomId);

  var includeSecret = true;
  var includeRelays = true;
  String? generated;
  String? errorMsg;

  Future<String?> buildNow() async {
    if (pinnedEphemeralSessionId != null) {
      final cur = controller.snapshot.session;
      if (!cur.isActive || cur.sessionId != pinnedEphemeralSessionId) {
        throw Exception(
          s.t(
            '该临时房间已断开或已切换焦点，请重新打开分享窗口',
            'This temporary room disconnected or lost focus — please reopen Share Invite',
          ),
        );
      }
    }
    return controller.generateInvite(
      includeSecret: includeSecret,
      includeRelays: includeRelays,
      roomId: resolvedRoomId,
    );
  }

  try {
    generated = await buildNow();
  } catch (e) {
    errorMsg = e.toString();
  }
  if (!context.mounted) return;

  RoomProfile? targetRoom;
  if (resolvedRoomId != null && resolvedRoomId.isNotEmpty) {
    for (final r in snap.rooms) {
      if (r.id == resolvedRoomId) {
        targetRoom = r;
        break;
      }
    }
  }
  final ActiveSessionEntry? targetRunningEntry = targetRoom != null
      ? snap.findRunningSessionForRoom(targetRoom)
      : (snap.session.isActive &&
              (resolvedRoomId == null || resolvedRoomId.isEmpty)
          ? ActiveSessionEntry(
              sessionId: snap.session.sessionId,
              roomId: snap.session.roomId,
              label: snap.session.label,
              isEphemeral: snap.isRunningTemporaryRoom,
              session: snap.session,
              peers: snap.peers,
            )
          : null);
  final isLive = targetRunningEntry != null;
  final targetSid = targetRunningEntry?.sessionId;
  final resolvedTargetRoom = targetRoom;
  final activePresets = resolvedTargetRoom != null
      ? controller.presets
          .where(
            (p) =>
                !p.requiresSpecialAdapter &&
                resolvedTargetRoom.gamePresets.contains(p.id),
          )
          .toList()
      : controller.activeGenericPresets;
  final broadcastOn = isLive
      ? (snap.broadcastRelay.enabled &&
          (snap.broadcastRelay.ownerSessionId == null ||
              snap.broadcastRelay.ownerSessionId == targetSid))
      : (resolvedTargetRoom?.broadcastRelay ?? false);
  final civ6On = isLive
      ? (snap.civ6.enabled &&
          (snap.civ6.ownerSessionId == null ||
              snap.civ6.ownerSessionId == targetSid))
      : (resolvedTargetRoom?.civ6Addon ?? false);
  final isTun = isLive
      ? targetRunningEntry.session.mode == 'tun'
      : (resolvedTargetRoom != null
          ? resolvedTargetRoom.mode == 'tun'
          : controller.isTunEnabled);

  var regenSeq = 0;
  var regenerating = false;
  var copying = false;
  var popped = false;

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
            child: SingleChildScrollView(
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
                              ? s.t('免 VPN 模式', 'No-VPN Mode')
                              : s.t('免权限模式', 'No-TUN Mode')),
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
          ),
          actions: [
            if (resolvedRoomId != null)
              TextButton.icon(
                onPressed: (regenerating || controller.busy)
                    ? null
                    : () async {
                        final res = await confirmAndRotateRoomSecret(
                          ctx,
                          controller,
                          roomId: resolvedRoomId,
                          roomLabel: resolveInviteRoomLabel(
                                controller,
                                roomId: resolvedRoomId,
                              ) ??
                              '',
                          isLive: isLive,
                          copyToClipboard: false,
                        );
                        if (res != null && ctx.mounted) {
                          await regen();
                        }
                      },
                icon: const Icon(Icons.key_rounded, size: 18),
                label: Text(s.t('重置密钥', 'Reset Password')),
              ),
            TextButton(
              onPressed: () => Navigator.pop(ctx),
              child: Text(s.t('关闭', 'Close')),
            ),
            FilledButton.icon(
              onPressed:
                  (regenerating || generated == null || copying || popped)
                      ? null
                      : () async {
                          if (copying || popped) return;
                          final codeToCopy = generated!;
                          final msg = buildFriendlyInviteMessage(
                            codeToCopy,
                            isZh: s.isZh,
                            roomLabel: pinnedLabel,
                          );
                          setState(() => copying = true);
                          try {
                            await Clipboard.setData(ClipboardData(text: msg));
                          } catch (e) {
                            if (ctx.mounted) {
                              setState(() => copying = false);
                            } else {
                              copying = false;
                            }
                            if (context.mounted) {
                              context.showToast(e.toString());
                            }
                            return;
                          }
                          if (!ctx.mounted || popped) {
                            copying = false;
                            return;
                          }
                          controller.markInviteCopied(codeToCopy);
                          popped = true;
                          setState(() => copying = false);
                          Navigator.pop(ctx);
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
