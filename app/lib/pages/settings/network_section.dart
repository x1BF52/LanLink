part of '../settings_page.dart';

extension _SettingsNetworkSection on _SettingsPageState {
  Widget _buildIdentityNetworkCard(
    BuildContext context, {
    required bool isCompact,
  }) {
    final controller = widget.controller;
    final s = controller.strings;
    final snap = controller.snapshot;
    final settings = snap.settings;

    return CommonCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          CardHeader(
            icon: Icons.tune_rounded,
            title: s.t('昵称与网络', 'Profile & Network'),
          ),
          const SizedBox(height: 14),
          Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  Expanded(
                    child: TextField(
                      controller: _nicknameCtrl,
                      focusNode: _nickFocus,
                      maxLength: 24,
                      decoration: InputDecoration(
                        labelText: s.t('联机昵称', 'Display Nickname'),
                        hintText: isCompact
                            ? s.t('输入昵称', 'Nickname')
                            : s.t(
                                '输入你在房间内显示的昵称',
                                'Nickname shown to peers in the room',
                              ),
                        prefixIcon: const Icon(
                          Icons.badge_outlined,
                          size: 20,
                        ),
                        suffixIcon: IconButton(
                          tooltip: s.t('随机昵称', 'Random'),
                          onPressed: () {
                            _nicknameCtrl.text = pickRandomFriendlyNickname(
                              s.isZh,
                              avoid: _nicknameCtrl.text,
                            );
                          },
                          icon: const Icon(
                            Icons.auto_awesome_outlined,
                            size: 19,
                          ),
                        ),
                        counterText: '',
                      ),
                    ),
                  ),
                  const SizedBox(width: 8),
                  FilledButton.tonal(
                    style: FilledButton.styleFrom(
                      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                      minimumSize: const Size(0, 42),
                      padding: lanLinkButtonPadding(horizontal: 16),
                    ),
                    onPressed: !controller.coreConnected
                        ? null
                        : () async {
                            final name = _nicknameCtrl.text.trim();
                            if (name.isEmpty) {
                              context.showToast(
                                s.t('昵称不能为空', 'Nickname cannot be empty'),
                              );
                              return;
                            }
                            final ok = await _applySettings(
                              controller.settings.copyWith(
                                nickname: name,
                                nicknameCustomized: true,
                              ),
                            );
                            if (!ok || !mounted) return;
                            _syncedNickname = name;
                            _nicknameCtrl.text = name;
                            if (context.mounted) {
                              context.showToast(
                                controller.snapshot.session.isActive
                                    ? s.t(
                                        '昵称已保存为「$name」，重连后生效',
                                        'Saved "$name" (applies on reconnect)',
                                      )
                                    : s.t(
                                        '昵称已更新为「$name」',
                                        'Nickname saved: $name',
                                      ),
                              );
                            }
                          },
                    child: Text(s.t('保存', 'Save')),
                  ),
                ],
              ),
              const SizedBox(height: 14),
              const Divider(height: 1),
              _buildSettingControlRow(
                context,
                label: s.t('弱网加速', 'TCP Acceleration'),
                subtitle: s.t(
                  '仅 UDP 直连高丢包时建议开启；走中继或正常网络推荐关闭（防延迟跳动）',
                  'Only recommended for lossy UDP P2P links; keep Off on relays or clean networks',
                ),
                minInlineWidth: 420,
                control: SingleChildScrollView(
                  scrollDirection: Axis.horizontal,
                  child: SegmentedButton<String>(
                    showSelectedIcon: false,
                    style: isCompact
                        ? ButtonStyle(
                            padding: WidgetStateProperty.all(
                              const EdgeInsets.symmetric(
                                horizontal: 10,
                                vertical: 0,
                              ),
                            ),
                          )
                        : null,
                    segments: [
                      ButtonSegment(
                        value: 'off',
                        label: Text(s.t('关闭', 'Off')),
                      ),
                      const ButtonSegment(
                        value: 'kcp',
                        label: Text('KCP'),
                      ),
                      const ButtonSegment(
                        value: 'quic',
                        label: Text('QUIC'),
                      ),
                    ],
                    selected: {
                      settings.enableQuicProxy
                          ? 'quic'
                          : (settings.enableKcp ? 'kcp' : 'off'),
                    },
                    onSelectionChanged: (v) {
                      final mode = v.first;
                      _applySettings(
                        controller.settings.copyWith(
                          enableKcp: mode == 'kcp',
                          enableQuicProxy: mode == 'quic',
                        ),
                      );
                    },
                  ),
                ),
              ),
              const Divider(height: 1),
              _buildSettingSwitchRow(
                context,
                title: s.t(
                  '延迟优先路由',
                  'Latency-First Routing',
                ),
                subtitle: s.t(
                  '直连绕路或被限速时优先走低延迟中继',
                  'Allows faster relays to beat slow or throttled P2P links',
                ),
                value: settings.latencyFirst,
                onChanged: (v) => _applySettings(
                  controller.settings.copyWith(latencyFirst: v),
                ),
              ),
              if (settings.proMode) ...[
                const Divider(height: 1),
                _buildSettingSwitchRow(
                  context,
                  title: s.t(
                    '用户态协议栈',
                    'User-Space Stack',
                  ),
                  subtitle: s.t(
                    '子网共享时自动开启；遇严格防火墙可手动开启',
                    'Auto-enabled for subnet sharing; toggle manually for strict firewalls',
                  ),
                  value: settings.useSmoltcp,
                  onChanged: (v) => _applySettings(
                    controller.settings.copyWith(useSmoltcp: v),
                  ),
                ),
                const Divider(height: 1),
                _buildSettingControlRow(
                  context,
                  label: s.t('隧道 MTU', 'Tunnel MTU'),
                  subtitle: s.t(
                    '遇校园网或拨号卡死可尝试调低',
                    'Lower if PPPoE or campus networks stall TCP',
                  ),
                  minInlineWidth: 420,
                  control: SingleChildScrollView(
                    scrollDirection: Axis.horizontal,
                    child: SegmentedButton<int>(
                      showSelectedIcon: false,
                      style: isCompact
                          ? ButtonStyle(
                              padding: WidgetStateProperty.all(
                                const EdgeInsets.symmetric(
                                  horizontal: 10,
                                  vertical: 0,
                                ),
                              ),
                            )
                          : null,
                      segments: [
                        ButtonSegment(
                          value: 0,
                          label: Text(s.t('自动', 'Auto')),
                        ),
                        const ButtonSegment(
                          value: 1360,
                          label: Text('1360'),
                        ),
                        const ButtonSegment(
                          value: 1280,
                          label: Text('1280'),
                        ),
                      ],
                      selected: {
                        (settings.mtu == 1360 || settings.mtu == 1280)
                            ? settings.mtu!
                            : 0,
                      },
                      onSelectionChanged: (v) {
                        final nextMtu = v.first;
                        _applySettings(
                          nextMtu == 0
                              ? controller.settings.copyWith(clearMtu: true)
                              : controller.settings.copyWith(mtu: nextMtu),
                        );
                      },
                    ),
                  ),
                ),
                const Divider(height: 1),
                Padding(
                  padding: const EdgeInsets.symmetric(vertical: 10),
                  child: Row(
                    children: [
                      Expanded(
                        child: TextField(
                          controller: _listenPortCtrl,
                          focusNode: _listenPortFocus,
                          keyboardType: TextInputType.number,
                          decoration: InputDecoration(
                            labelText: s.t(
                              '固定监听端口',
                              'Listener Port',
                            ),
                            hintText: s.t(
                              '留空自动分配（1024–65535）',
                              'Auto (1024–65535)',
                            ),
                            prefixIcon: const Icon(
                              Icons.settings_ethernet_rounded,
                              size: 19,
                            ),
                          ),
                        ),
                      ),
                      const SizedBox(width: 8),
                      FilledButton.tonal(
                        style: FilledButton.styleFrom(
                          tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                          minimumSize: const Size(0, 42),
                          padding: const EdgeInsets.symmetric(
                            horizontal: 16,
                          ),
                        ),
                        onPressed: !controller.coreConnected
                            ? null
                            : () async {
                                final raw = _listenPortCtrl.text.trim();
                                if (raw.isEmpty) {
                                  final ok = await _applySettings(
                                    controller.settings.copyWith(
                                      clearListenPort: true,
                                    ),
                                  );
                                  if (!ok || !context.mounted) return;
                                  _syncedListenPort = null;
                                  context.showToast(
                                    s.t(
                                      '已恢复自动随机监听端口',
                                      'Restored random listener port',
                                    ),
                                  );
                                  return;
                                }
                                final p = int.tryParse(raw);
                                if (p == null || p < 1024 || p > 65535) {
                                  if (mounted) {
                                    context.showToast(
                                      s.t(
                                        '请输入 1024–65535 之间的有效端口',
                                        'Port must be 1024–65535',
                                      ),
                                    );
                                  }
                                  return;
                                }
                                final ok = await _applySettings(
                                  controller.settings.copyWith(listenPort: p),
                                );
                                if (!ok || !mounted) return;
                                _syncedListenPort = p;
                                _listenPortCtrl.text = p.toString();
                                context.showToast(
                                  s.t(
                                    '已保存固定监听端口 $p',
                                    'Saved listener port $p',
                                  ),
                                );
                              },
                        child: Text(s.t('应用', 'Apply')),
                      ),
                    ],
                  ),
                ),
              ],
              if (Platform.isWindows || Platform.isLinux) ...[
                const Divider(height: 1),
                _buildSettingSwitchRow(
                  context,
                  title: s.t(
                    '联机时最小化到托盘',
                    'Minimize to tray while connected',
                  ),
                  subtitle: s.t(
                    '联机时关闭窗口将最小化到托盘，未联机则直接退出',
                    'Closing the window minimizes to tray while connected; exits directly when idle',
                  ),
                  value: settings.closeToTray,
                  onChanged: (v) => _applySettings(
                    controller.settings.copyWith(closeToTray: v),
                  ),
                ),
              ],
            ],
          ),
        ],
      ),
    );
  }

  Widget _buildAdvancedNetworkCard(
    BuildContext context, {
    required double subIndent,
  }) {
    final controller = widget.controller;
    final s = controller.strings;
    final cs = Theme.of(context).colorScheme;
    final diag = controller.snapshot.diagnostics;
    final coreName =
        Platform.isWindows ? 'easytier-core.exe' : 'easytier-core';

    return CommonCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          CardHeader(
            icon: Icons.health_and_safety_outlined,
            title: s.t('网络与环境状态', 'Network & Environment'),
            trailing: Wrap(
              spacing: 8,
              runSpacing: 6,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                if ((Platform.isWindows || Platform.isLinux) &&
                    !diag.isElevatedAdmin)
                  OutlinedButton.icon(
                    style: OutlinedButton.styleFrom(
                      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                      minimumSize: const Size(0, 38),
                      padding: const EdgeInsets.symmetric(
                        horizontal: 14,
                        vertical: 0,
                      ),
                    ),
                    onPressed: (controller.busy || _authorizingTun)
                        ? null
                        : () async {
                            if (_authorizingTun) return;
                            _updateState(() => _authorizingTun = true);
                            try {
                              if (Platform.isLinux) {
                                final ok = await controller
                                    .grantLinuxTunCapability();
                                if (context.mounted) {
                                  context.showToast(
                                    ok
                                        ? s.t(
                                            '已为 easytier-core 授予 TUN 权限，今后可直接开启 TUN',
                                            'Linux TUN capability granted',
                                          )
                                        : s.t(
                                            '未授予 TUN 权限（已取消或授权失败）',
                                            'TUN authorization cancelled or failed',
                                          ),
                                  );
                                }
                                return;
                              }
                              final ok = await controller
                                  .elevateCoreInPlaceWindows();
                              if (context.mounted) {
                                context.showToast(
                                  ok
                                      ? s.t(
                                          '已获取 TUN 管理员权限',
                                          'TUN elevated successfully',
                                        )
                                      : s.t(
                                          '未获取到管理员权限',
                                          'Elevation cancelled or denied',
                                        ),
                                );
                              }
                            } catch (e) {
                              if (context.mounted) {
                                context.showToast(e.toString());
                              }
                            } finally {
                              if (mounted) {
                                _updateState(() => _authorizingTun = false);
                              }
                            }
                          },
                    icon: const Icon(Icons.shield_outlined, size: 17),
                    label: Text(s.t('授权 TUN', 'Authorize TUN')),
                  ),
                if (Platform.isWindows && diag.isElevatedAdmin)
                  OutlinedButton.icon(
                    style: OutlinedButton.styleFrom(
                      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                      minimumSize: const Size(0, 38),
                      padding: lanLinkButtonPadding(
                        horizontal: 15,
                        hasIcon: true,
                      ),
                    ),
                    onPressed: (_fixingFirewall || controller.busy)
                        ? null
                        : () async {
                            _updateState(() => _fixingFirewall = true);
                            try {
                              final msg = await controller
                                  .fixWindowsFirewall();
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
                                  () => _fixingFirewall = false,
                                );
                              }
                            }
                          },
                    icon: _fixingFirewall
                        ? const SizedBox(
                            width: 15,
                            height: 15,
                            child: CircularProgressIndicator(
                              strokeWidth: 2,
                            ),
                          )
                        : const Icon(
                            Icons.security_rounded,
                            size: 17,
                          ),
                    label: Text(s.t('修复防火墙', 'Fix Firewall')),
                  ),
                FilledButton.tonalIcon(
                  style: FilledButton.styleFrom(
                    tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                    minimumSize: const Size(0, 38),
                    padding: lanLinkButtonPadding(
                      horizontal: 15,
                      hasIcon: true,
                    ),
                  ),
                  onPressed: controller.busy
                      ? null
                      : () => controller.runDiagnostics(),
                  icon: const Icon(Icons.refresh_rounded, size: 17),
                  label: Text(
                    s.t('重新检测', 'Re-check'),
                    maxLines: 1,
                    softWrap: false,
                  ),
                ),
              ],
            ),
          ),
          const SizedBox(height: 10),
          _diagRow(
            context,
            Platform.isAndroid
                ? s.t('EasyTier 引擎', 'EasyTier Engine')
                : s.t('EasyTier 核心文件', 'EasyTier Binary'),
            Platform.isAndroid
                ? ''
                : diag.easytierFound
                    ? (diag.easytierPath ?? 'OK')
                    : s.t('未找到 $coreName', 'Missing $coreName'),
            ok: Platform.isAndroid || diag.easytierFound,
            warning: !Platform.isAndroid && !diag.easytierFound,
            copyable: !Platform.isAndroid && diag.easytierFound,
            indent: subIndent,
            titleBadge: Platform.isAndroid
                ? TonalBadge(
                    backgroundColor: cs.primaryContainer,
                    foregroundColor: cs.onPrimaryContainer,
                    label: s.t('已内置', 'Bundled'),
                  )
                : null,
          ),
          if (!Platform.isAndroid) ...[
            const Divider(height: 1),
            _diagRow(
              context,
              s.t('TUN 授权状态', 'TUN Authorization'),
              diag.isElevatedAdmin
                  ? s.t('已授权', 'Authorized')
                  : s.t('标准权限', 'Standard'),
              ok: diag.isElevatedAdmin,
              indent: subIndent,
            ),
          ],
          const Divider(height: 1),
          _diagRow(
            context,
            s.t('公网 IPv6', 'Public IPv6'),
            diag.hasPublicIpv6 && diag.localIpv6s.isNotEmpty
                ? diag.localIpv6s.first
                : s.t('未检测到，使用 IPv4', 'Not detected, using IPv4'),
            ok: diag.hasPublicIpv6,
            copyable: diag.hasPublicIpv6 && diag.localIpv6s.isNotEmpty,
            indent: subIndent,
            titleBadge: diag.hasPublicIpv6
                ? TonalBadge(
                    backgroundColor: cs.primaryContainer,
                    foregroundColor: cs.onPrimaryContainer,
                    label: diag.localIpv6s.length > 1
                        ? s.t(
                            '可用 (+${diag.localIpv6s.length - 1})',
                            'Available (+${diag.localIpv6s.length - 1})',
                          )
                        : s.t('可用', 'Available'),
                  )
                : null,
          ),
          const Divider(height: 1),
          _diagRow(
            context,
            s.t('公网出口 / NAT', 'Public Endpoint / NAT'),
            diag.stunPublicAddr != null
                ? '${diag.stunPublicAddr}  ·  ${diag.natHint}'
                : (diag.natHint.isEmpty ? '-' : diag.natHint),
            ok: diag.stunPublicAddr != null,
            copyable: diag.stunPublicAddr != null,
            indent: subIndent,
          ),
          if (!Platform.isAndroid ||
              diag.occupiedSubnets.contains('10.144.144.0/24')) ...[
            const Divider(height: 1),
            _diagRow(
              context,
              Platform.isAndroid
                  ? s.t('虚拟网段检测', 'Subnet Check')
                  : s.t('代理 TUN 与网段检测', 'Proxy TUN & Subnets'),
              diag.proxyTunDetected && !Platform.isAndroid
                  ? s.t(
                      '检测到代理 TUN，规则模式下通常可直接联机',
                      'Proxy TUN detected — usually works in Rule mode',
                    )
                  : diag.routerFakeIpDetected
                      ? s.t(
                          '检测到路由器 Fake-IP，已启用直连解析绕过',
                          'Router Fake-IP detected — direct DNS bypass active',
                        )
                      : diag.occupiedSubnets.contains('10.144.144.0/24')
                          ? s.t(
                              '10.144.144.0/24 已被占用，将自动避让',
                              '10.144.144.0/24 in use — auto-avoid enabled',
                            )
                          : s.t(
                              '未检测到冲突',
                              'No conflicts detected',
                            ),
              ok: !(diag.proxyTunDetected && !Platform.isAndroid),
              warning: (diag.proxyTunDetected && !Platform.isAndroid) ||
                  diag.routerFakeIpDetected ||
                  diag.occupiedSubnets.contains('10.144.144.0/24'),
              indent: subIndent,
              trailing: (diag.proxyTunDetected && !Platform.isAndroid)
                  ? TextButton.icon(
                      style: TextButton.styleFrom(
                        visualDensity: VisualDensity.compact,
                        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                      ),
                      onPressed: () =>
                          showProxyTunGuideDialog(context, controller),
                      icon: const Icon(
                        Icons.alt_route_rounded,
                        size: 16,
                      ),
                      label: Text(s.t('共存指南', 'Guide')),
                    )
                  : null,
            ),
          ],
        ],
      ),
    );
  }
}
