part of '../live_room_page.dart';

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
  bool _tickerEnabled = true;

  @override
  void initState() {
    super.initState();
    _syncTimer();
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final enabled = TickerMode.of(context);
    if (enabled != _tickerEnabled) {
      _tickerEnabled = enabled;
      _syncTimer();
    }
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
    if (widget.active && _tickerEnabled) {
      _timer = Timer.periodic(const Duration(seconds: 1), (_) {
        if (mounted && _tickerEnabled) setState(() {});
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
            ? cs.primaryContainer
            : cs.primaryContainer.withValues(alpha: isDark ? 0.42 : 0.56),
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(12),
          side: BorderSide(
            color: _copied
                ? cs.primary.withValues(alpha: isDark ? 0.65 : 0.80)
                : cs.primary.withValues(alpha: isDark ? 0.36 : 0.45),
          ),
        ),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: _handleTap,
          child: Padding(
            padding: EdgeInsets.fromLTRB(
              13,
              7,
              12,
              7 + kWindowsCjkButtonBottomLift,
            ),
            child: FittedBox(
              fit: BoxFit.scaleDown,
              alignment: Alignment.centerLeft,
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Text(
                    '${widget.label} ',
                    style: tt.labelMedium?.copyWith(
                      color: cs.onPrimaryContainer.withValues(alpha: 0.78),
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                  Text(
                    widget.value,
                    maxLines: 1,
                    softWrap: false,
                    style: tt.titleMedium?.copyWith(
                      fontSize: 16.5,
                      height: 1.15,
                      color: cs.onPrimaryContainer,
                      fontWeight: FontWeight.w800,
                      fontFeatures: kTabularFigures,
                    ),
                  ),
                  const SizedBox(width: 7),
                  AnimatedSwitcher(
                    duration: kMd3ShortDuration,
                    transitionBuilder: (child, anim) => ScaleTransition(
                      scale: anim,
                      child: FadeTransition(opacity: anim, child: child),
                    ),
                    child: Icon(
                      _copied ? Icons.check_rounded : Icons.copy_rounded,
                      key: ValueKey(_copied),
                      size: 16.5,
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
                            if (!context.mounted) return;
                            try {
                              final ready = await ensureCoreElevatedForRoom(
                                context,
                                c,
                                roomId: r.id,
                                expectedMode: r.mode,
                                preserveRunningSessions: true,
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
                                        '${r.roomName} · ${r.mode == 'tun' ? 'TUN' : (Platform.isAndroid ? s.t('免 VPN', 'No-VPN') : s.t('免权限', 'No-TUN'))}',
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
                        if (!context.mounted) return;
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
                        if (!context.mounted) return;
                        try {
                          final resolved =
                              await resolveElevatedModeForTemporarySession(
                            context,
                            c,
                            desiredMode: c.isTunEnabled ? 'tun' : 'no_tun',
                            preserveRunningSessions: true,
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
