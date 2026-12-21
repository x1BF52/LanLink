// Strongly typed Dart models mirroring `lanlink-core` v0.9 JSON schema.

class ProxyNetworkRule {
  const ProxyNetworkRule({
    required this.cidr,
    this.mappedCidr,
  });

  final String cidr;
  final String? mappedCidr;

  Map<String, dynamic> toJson() => {
        'cidr': cidr,
        if (mappedCidr != null && mappedCidr!.trim().isNotEmpty)
          'mapped_cidr': mappedCidr!.trim(),
      };

  factory ProxyNetworkRule.fromJson(Map<String, dynamic> json) {
    final mapped = json['mapped_cidr'] as String?;
    return ProxyNetworkRule(
      cidr: (json['cidr'] as String?) ?? '',
      mappedCidr:
          mapped != null && mapped.trim().isNotEmpty ? mapped.trim() : null,
    );
  }
}

class WolDevice {
  const WolDevice({
    this.id = '',
    required this.name,
    required this.mac,
    this.relayIp,
  });

  final String id;
  final String name;
  final String mac;
  final String? relayIp;

  Map<String, dynamic> toJson() => {
        if (id.isNotEmpty) 'id': id,
        'name': name,
        'mac': mac,
        if (relayIp != null && relayIp!.trim().isNotEmpty)
          'relay_ip': relayIp!.trim(),
      };

  factory WolDevice.fromJson(Map<String, dynamic> json) {
    final relay = json['relay_ip'] as String?;
    return WolDevice(
      id: (json['id'] as String?) ?? '',
      name: (json['name'] as String?) ?? '',
      mac: (json['mac'] as String?) ?? '',
      relayIp: relay != null && relay.trim().isNotEmpty ? relay.trim() : null,
    );
  }
}

class DiscoveredRoute {
  const DiscoveredRoute({
    required this.cidr,
    required this.peerHostname,
    required this.peerIp,
    this.conflictsLocal = false,
    this.accepted = false,
  });

  final String cidr;
  final String peerHostname;
  final String peerIp;
  final bool conflictsLocal;
  final bool accepted;

  bool get isSingleHost => cidr.endsWith('/32');
  String get displayTarget => isSingleHost ? cidr.substring(0, cidr.length - 3) : cidr;

  factory DiscoveredRoute.fromJson(Map<String, dynamic> json) {
    return DiscoveredRoute(
      cidr: (json['cidr'] as String?) ?? '',
      peerHostname: (json['peer_hostname'] as String?) ?? '',
      peerIp: (json['peer_ip'] as String?) ?? '',
      conflictsLocal: (json['conflicts_local'] as bool?) ?? false,
      accepted: (json['accepted'] as bool?) ?? false,
    );
  }
}

class ArpNeighbor {
  const ArpNeighbor({
    required this.ip,
    required this.mac,
  });

  final String ip;
  final String mac;

  factory ArpNeighbor.fromJson(Map<String, dynamic> json) {
    return ArpNeighbor(
      ip: (json['ip'] as String?) ?? '',
      mac: (json['mac'] as String?) ?? '',
    );
  }
}

class ContinuousPingReport {
  const ContinuousPingReport({
    required this.targetIp,
    required this.method,
    this.samplesMs = const [],
    this.sent = 0,
    this.received = 0,
    this.lossPct = 0,
    this.minMs,
    this.avgMs,
    this.maxMs,
    this.jitterMs,
    this.routeType,
    this.tunnelProto,
    this.detail = '',
  });

  final String targetIp;
  final String method;
  final List<double?> samplesMs;
  final int sent;
  final int received;
  final double lossPct;
  final double? minMs;
  final double? avgMs;
  final double? maxMs;
  final double? jitterMs;
  final String? routeType;
  final String? tunnelProto;
  final String detail;

  factory ContinuousPingReport.fromJson(Map<String, dynamic> json) {
    return ContinuousPingReport(
      targetIp: (json['target_ip'] as String?) ?? '',
      method: (json['method'] as String?) ?? '',
      samplesMs: ((json['samples_ms'] as List?) ?? const [])
          .map((e) => (e as num?)?.toDouble())
          .toList(),
      sent: (json['sent'] as num?)?.toInt() ?? 0,
      received: (json['received'] as num?)?.toInt() ?? 0,
      lossPct: (json['loss_pct'] as num?)?.toDouble() ?? 0.0,
      minMs: (json['min_ms'] as num?)?.toDouble(),
      avgMs: (json['avg_ms'] as num?)?.toDouble(),
      maxMs: (json['max_ms'] as num?)?.toDouble(),
      jitterMs: (json['jitter_ms'] as num?)?.toDouble(),
      routeType: json['route_type'] as String?,
      tunnelProto: json['tunnel_proto'] as String?,
      detail: (json['detail'] as String?) ?? '',
    );
  }
}

class ActiveSessionInfo {
  const ActiveSessionInfo({
    this.sessionId = '',
    this.roomId,
    this.label = '',
    this.devName = 'LanLink',
    this.broadcastRelay = false,
    this.civ6Addon = false,
    this.proxyNetworks = const [],
    this.acceptRoutes = const [],
    this.allowWolRelay = false,
    this.discoveredRoutes = const [],
    this.status = 'disconnected',
    this.role = 'host',
    this.mode = 'tun',
    this.nickname = '',
    this.roomName = '',
    this.virtualIp = '',
    this.hostVirtualIp = '10.144.144.1',
    this.peerUris = const [],
    this.enableKcp = true,
    this.startedAt,
    this.errorMessage,
    this.connectedRelayName,
    this.connectedRelayRttMs,
    this.totalRxBytes = 0,
    this.totalTxBytes = 0,
    this.subnetAvoidedConflict = false,
    this.configDirtyReason,
    this.ipConflictWarning,
    this.forceRelay = false,
    this.forceRelayReason,
    this.engineGeneration = 0,
    this.effectiveMtu,
  });

  final String sessionId;
  final String? roomId;
  final String label;
  final String devName;
  final bool broadcastRelay;
  final bool civ6Addon;
  final List<ProxyNetworkRule> proxyNetworks;
  final List<String> acceptRoutes;
  final bool allowWolRelay;
  final List<DiscoveredRoute> discoveredRoutes;
  final String status;
  final String role;
  final String mode;
  final String nickname;
  final String roomName;
  final String virtualIp;
  final String hostVirtualIp;
  final List<String> peerUris;
  final bool enableKcp;
  final String? startedAt;
  final String? errorMessage;
  final String? connectedRelayName;
  final double? connectedRelayRttMs;
  final int totalRxBytes;
  final int totalTxBytes;
  final bool subnetAvoidedConflict;
  final String? configDirtyReason;
  final String? ipConflictWarning;
  final bool forceRelay;
  final String? forceRelayReason;
  final int engineGeneration;
  final int? effectiveMtu;

  bool get isConnected => status == 'connected';
  bool get isStarting => status == 'starting';
  bool get isError => status == 'error';
  bool get isActive => isConnected || isStarting;

  factory ActiveSessionInfo.fromJson(Map<String, dynamic> json) {
    return ActiveSessionInfo(
      sessionId: (json['session_id'] as String?) ?? '',
      roomId: json['room_id'] as String?,
      label: (json['label'] as String?) ?? '',
      devName: (json['dev_name'] as String?) ?? 'LanLink',
      broadcastRelay: (json['broadcast_relay'] as bool?) ?? false,
      civ6Addon: (json['civ6_addon'] as bool?) ?? false,
      proxyNetworks: ((json['proxy_networks'] as List?) ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(ProxyNetworkRule.fromJson)
          .toList(),
      acceptRoutes: ((json['accept_routes'] as List?) ?? const [])
          .map((e) => e.toString())
          .where((s) => s.isNotEmpty)
          .toList(),
      allowWolRelay: (json['allow_wol_relay'] as bool?) ?? false,
      discoveredRoutes: ((json['discovered_routes'] as List?) ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(DiscoveredRoute.fromJson)
          .where((r) => r.cidr.isNotEmpty)
          .toList(),
      status: (json['status'] as String?) ?? 'disconnected',
      role: (json['role'] as String?) ?? 'host',
      mode: (json['mode'] as String?) ?? 'tun',
      nickname: (json['nickname'] as String?) ?? '',
      roomName: (json['room_name'] as String?) ?? '',
      virtualIp: (json['virtual_ip'] as String?) ?? '',
      hostVirtualIp: (json['host_virtual_ip'] as String?) ?? '10.144.144.1',
      peerUris: ((json['peer_uris'] as List?) ?? const [])
          .map((e) => e.toString())
          .toList(),
      enableKcp: (json['enable_kcp'] as bool?) ?? true,
      startedAt: json['started_at'] as String?,
      errorMessage: json['error_message'] as String?,
      connectedRelayName: json['connected_relay_name'] as String?,
      connectedRelayRttMs: (json['connected_relay_rtt_ms'] as num?)?.toDouble(),
      totalRxBytes: (json['total_rx_bytes'] as num?)?.toInt() ?? 0,
      totalTxBytes: (json['total_tx_bytes'] as num?)?.toInt() ?? 0,
      subnetAvoidedConflict:
          (json['subnet_avoided_conflict'] as bool?) ?? false,
      configDirtyReason: json['config_dirty_reason'] as String?,
      ipConflictWarning: json['ip_conflict_warning'] as String?,
      forceRelay: (json['force_relay'] as bool?) ?? false,
      forceRelayReason: json['force_relay_reason'] as String?,
      engineGeneration: (json['engine_generation'] as num?)?.toInt() ?? 0,
      effectiveMtu: (json['effective_mtu'] as num?)?.toInt(),
    );
  }
}

class ActiveSessionEntry {
  const ActiveSessionEntry({
    required this.sessionId,
    this.roomId,
    required this.label,
    this.isEphemeral = false,
    this.session = const ActiveSessionInfo(),
    this.peers = const [],
  });

  final String sessionId;
  final String? roomId;
  final String label;
  final bool isEphemeral;
  final ActiveSessionInfo session;
  final List<PeerInfo> peers;

  List<PeerInfo> get playerPeers =>
      peers.where((p) => !p.isPublicServer).toList();

  factory ActiveSessionEntry.fromJson(Map<String, dynamic> json) {
    final entrySessionId = (json['session_id'] as String?) ?? '';
    final rawSession = json['session'] is Map<String, dynamic>
        ? Map<String, dynamic>.from(json['session'] as Map<String, dynamic>)
        : <String, dynamic>{};
    if ((rawSession['session_id'] as String? ?? '').isEmpty &&
        entrySessionId.isNotEmpty) {
      rawSession['session_id'] = entrySessionId;
    }
    return ActiveSessionEntry(
      sessionId: entrySessionId,
      roomId: json['room_id'] as String?,
      label: (json['label'] as String?) ?? '',
      isEphemeral: (json['is_ephemeral'] as bool?) ?? false,
      session: rawSession.isNotEmpty
          ? ActiveSessionInfo.fromJson(rawSession)
          : const ActiveSessionInfo(),
      peers: ((json['peers'] as List?) ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(PeerInfo.fromJson)
          .toList(),
    );
  }
}

class RoomProfile {
  const RoomProfile({
    required this.id,
    required this.label,
    required this.role,
    required this.mode,
    required this.roomName,
    required this.roomSecret,
    this.peerUris = const [],
    this.usePublicRelays = true,
    this.civ6Addon = false,
    this.broadcastRelay = false,
    this.broadcastPorts = const [],
    this.gamePresets = const [],
    this.hostVirtualIp,
    this.localVirtualIp,
    this.proxyNetworks = const [],
    this.acceptRoutes = const [],
    this.allowWolRelay = false,
    this.wolWhitelistOnly = false,
    this.wolDevices = const [],
    this.updatedAt = '',
  });

  final String id;
  final String label;
  final String role;
  final String mode;
  final String roomName;
  final String roomSecret;
  final List<String> peerUris;
  final bool usePublicRelays;
  final bool civ6Addon;
  final bool broadcastRelay;
  final List<int> broadcastPorts;
  final List<String> gamePresets;
  final String? hostVirtualIp;
  final String? localVirtualIp;
  final List<ProxyNetworkRule> proxyNetworks;
  final List<String> acceptRoutes;
  final bool allowWolRelay;
  final bool wolWhitelistOnly;
  final List<WolDevice> wolDevices;
  final String updatedAt;

  RoomProfile copyWith({
    bool? civ6Addon,
    bool? broadcastRelay,
    List<int>? broadcastPorts,
    String? localVirtualIp,
    List<ProxyNetworkRule>? proxyNetworks,
    List<String>? acceptRoutes,
    bool? allowWolRelay,
    bool? wolWhitelistOnly,
    List<WolDevice>? wolDevices,
  }) {
    return RoomProfile(
      id: id,
      label: label,
      role: role,
      mode: mode,
      roomName: roomName,
      roomSecret: roomSecret,
      peerUris: peerUris,
      usePublicRelays: usePublicRelays,
      civ6Addon: civ6Addon ?? this.civ6Addon,
      broadcastRelay: broadcastRelay ?? this.broadcastRelay,
      broadcastPorts: broadcastPorts ?? this.broadcastPorts,
      gamePresets: gamePresets,
      hostVirtualIp: hostVirtualIp,
      localVirtualIp: localVirtualIp ?? this.localVirtualIp,
      proxyNetworks: proxyNetworks ?? this.proxyNetworks,
      acceptRoutes: acceptRoutes ?? this.acceptRoutes,
      allowWolRelay: allowWolRelay ?? this.allowWolRelay,
      wolWhitelistOnly: wolWhitelistOnly ?? this.wolWhitelistOnly,
      wolDevices: wolDevices ?? this.wolDevices,
      updatedAt: updatedAt,
    );
  }

  factory RoomProfile.fromJson(Map<String, dynamic> json) {
    return RoomProfile(
      id: (json['id'] as String?) ?? '',
      label: (json['label'] as String?) ?? '',
      role: (json['role'] as String?) ?? 'host',
      mode: (json['mode'] as String?) ?? 'tun',
      roomName: (json['room_name'] as String?) ?? '',
      roomSecret: (json['room_secret'] as String?) ?? '',
      peerUris: ((json['peer_uris'] as List?) ?? const [])
          .map((e) => e.toString())
          .toList(),
      usePublicRelays: (json['use_public_relays'] as bool?) ?? true,
      civ6Addon: (json['civ6_addon'] as bool?) ?? false,
      broadcastRelay: (json['broadcast_relay'] as bool?) ?? false,
      broadcastPorts: ((json['broadcast_ports'] as List?) ?? const [])
          .whereType<num>()
          .map((e) => e.toInt())
          .where((p) => p >= 1 && p <= 65535)
          .toList(),
      gamePresets: ((json['game_presets'] as List?) ?? const [])
          .map((e) => e.toString())
          .toList(),
      hostVirtualIp: json['host_virtual_ip'] as String?,
      localVirtualIp: json['local_virtual_ip'] as String?,
      proxyNetworks: ((json['proxy_networks'] as List?) ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(ProxyNetworkRule.fromJson)
          .toList(),
      acceptRoutes: ((json['accept_routes'] as List?) ?? const [])
          .map((e) => e.toString())
          .where((s) => s.isNotEmpty)
          .toList(),
      allowWolRelay: (json['allow_wol_relay'] as bool?) ?? false,
      wolWhitelistOnly: (json['wol_whitelist_only'] as bool?) ?? false,
      wolDevices: ((json['wol_devices'] as List?) ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(WolDevice.fromJson)
          .toList(),
      updatedAt: (json['updated_at'] as String?) ?? '',
    );
  }
}

class RotateRoomSecretResult {
  const RotateRoomSecretResult({
    required this.room,
    required this.inviteCode,
    required this.reloaded,
  });

  final RoomProfile room;
  final String inviteCode;
  final bool reloaded;

  factory RotateRoomSecretResult.fromJson(Map<String, dynamic> json) {
    return RotateRoomSecretResult(
      room: RoomProfile.fromJson(
        (json['room'] as Map<String, dynamic>?) ?? const {},
      ),
      inviteCode: (json['invite_code'] as String?) ?? '',
      reloaded: (json['reloaded'] as bool?) ?? false,
    );
  }
}

class PeerInfo {
  const PeerInfo({
    required this.id,
    required this.hostname,
    required this.virtualIp,
    required this.routeType,
    required this.tunnelProto,
    this.latencyMs,
    this.lossRate,
    this.rxBytes = 0,
    this.txBytes = 0,
    this.natType = 'Unknown',
    this.isSelf = false,
    this.isPublicServer = false,
    this.proxyCidrs = const [],
  });

  final String id;
  final String hostname;
  final String virtualIp;
  final String routeType;
  final String tunnelProto;
  final double? latencyMs;
  final double? lossRate;
  final int rxBytes;
  final int txBytes;
  final String natType;
  final bool isSelf;
  final bool isPublicServer;
  final List<String> proxyCidrs;

  factory PeerInfo.fromJson(Map<String, dynamic> json) {
    return PeerInfo(
      id: (json['id'] as String?) ?? '',
      hostname: (json['hostname'] as String?) ?? 'Player',
      virtualIp: (json['virtual_ip'] as String?) ?? '',
      routeType: (json['route_type'] as String?) ?? 'unknown',
      tunnelProto: (json['tunnel_proto'] as String?) ?? '-',
      latencyMs: (json['latency_ms'] as num?)?.toDouble(),
      lossRate: (json['loss_rate'] as num?)?.toDouble(),
      rxBytes: (json['rx_bytes'] as num?)?.toInt() ?? 0,
      txBytes: (json['tx_bytes'] as num?)?.toInt() ?? 0,
      natType: (json['nat_type'] as String?) ?? 'Unknown',
      isSelf: (json['is_self'] as bool?) ?? false,
      isPublicServer: (json['is_public_server'] as bool?) ?? false,
      proxyCidrs: ((json['proxy_cidrs'] as List?) ?? const [])
          .map((e) => e.toString())
          .where((s) => s.isNotEmpty)
          .toList(),
    );
  }
}

class RelayNode {
  const RelayNode({
    required this.id,
    required this.name,
    required this.uri,
    this.notes = '',
    this.isPublic = false,
    this.isBuiltin = false,
    this.enabled = true,
    this.lastRttMs,
    this.reachable,
  });

  final String id;
  final String name;
  final String uri;
  final String notes;
  final bool isPublic;
  final bool isBuiltin;
  final bool enabled;
  final double? lastRttMs;
  final bool? reachable;

  bool get isUdpLike {
    final lower = uri.toLowerCase();
    return lower.startsWith('udp://') ||
        lower.startsWith('wg://') ||
        lower.startsWith('quic://');
  }

  RelayNode copyWith({
    bool? enabled,
    double? lastRttMs,
    bool? reachable,
  }) {
    return RelayNode(
      id: id,
      name: name,
      uri: uri,
      notes: notes,
      isPublic: isPublic,
      isBuiltin: isBuiltin,
      enabled: enabled ?? this.enabled,
      lastRttMs: lastRttMs ?? this.lastRttMs,
      reachable: reachable ?? this.reachable,
    );
  }

  factory RelayNode.fromJson(Map<String, dynamic> json) {
    return RelayNode(
      id: (json['id'] as String?) ?? '',
      name: (json['name'] as String?) ?? '',
      uri: (json['uri'] as String?) ?? '',
      notes: (json['notes'] as String?) ?? '',
      isPublic: (json['is_public'] as bool?) ?? false,
      isBuiltin: (json['is_builtin'] as bool?) ?? false,
      enabled: (json['enabled'] as bool?) ?? true,
      lastRttMs: (json['last_rtt_ms'] as num?)?.toDouble(),
      reachable: json['reachable'] as bool?,
    );
  }
}

class PortForwardRule {
  const PortForwardRule({
    required this.id,
    required this.name,
    required this.protocol,
    required this.localPort,
    required this.remotePort,
    this.enabled = true,
    this.presetId,
    this.roomId,
    this.remoteIp,
  });

  final String id;
  final String name;
  final String protocol;
  final int localPort;
  final int remotePort;
  final bool enabled;
  final String? presetId;
  final String? roomId;
  final String? remoteIp;

  factory PortForwardRule.fromJson(Map<String, dynamic> json) {
    final rip = json['remote_ip'] as String?;
    return PortForwardRule(
      id: (json['id'] as String?) ?? '',
      name: (json['name'] as String?) ?? '',
      protocol: (json['protocol'] as String?) ?? 'tcp',
      localPort: (json['local_port'] as num?)?.toInt() ?? 0,
      remotePort: (json['remote_port'] as num?)?.toInt() ?? 0,
      enabled: (json['enabled'] as bool?) ?? true,
      presetId: json['preset_id'] as String?,
      roomId: json['room_id'] as String?,
      remoteIp: rip != null && rip.trim().isNotEmpty ? rip.trim() : null,
    );
  }
}

class PresetPort {
  const PresetPort({
    required this.protocol,
    required this.port,
    required this.label,
  });

  final String protocol;
  final int port;
  final String label;

  factory PresetPort.fromJson(Map<String, dynamic> json) {
    return PresetPort(
      protocol: (json['protocol'] as String?) ?? 'tcp',
      port: (json['port'] as num?)?.toInt() ?? 0,
      label: (json['label'] as String?) ?? '',
    );
  }
}

class GamePreset {
  const GamePreset({
    required this.id,
    required this.nameZh,
    required this.nameEn,
    required this.descriptionZh,
    required this.descriptionEn,
    required this.category,
    this.ports = const [],
    this.broadcastPort,
    this.requiresSpecialAdapter = false,
    this.isExternalPlugin = false,
  });

  final String id;
  final String nameZh;
  final String nameEn;
  final String descriptionZh;
  final String descriptionEn;
  final String category;
  final List<PresetPort> ports;
  final int? broadcastPort;
  final bool requiresSpecialAdapter;
  final bool isExternalPlugin;

  factory GamePreset.fromJson(Map<String, dynamic> json) {
    return GamePreset(
      id: (json['id'] as String?) ?? '',
      nameZh: (json['name_zh'] as String?) ?? '',
      nameEn: (json['name_en'] as String?) ?? '',
      descriptionZh: (json['description_zh'] as String?) ?? '',
      descriptionEn: (json['description_en'] as String?) ?? '',
      category: (json['category'] as String?) ?? 'other',
      ports: ((json['ports'] as List?) ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(PresetPort.fromJson)
          .toList(),
      broadcastPort: (json['broadcast_port'] as num?)?.toInt(),
      requiresSpecialAdapter:
          (json['requires_special_adapter'] as bool?) ?? false,
      isExternalPlugin: (json['is_external_plugin'] as bool?) ?? false,
    );
  }
}

class AdapterActionSpec {
  const AdapterActionSpec({
    required this.id,
    required this.labelZh,
    required this.labelEn,
  });

  final String id;
  final String labelZh;
  final String labelEn;

  factory AdapterActionSpec.fromJson(Map<String, dynamic> json) {
    return AdapterActionSpec(
      id: (json['id'] as String?) ?? '',
      labelZh: (json['label_zh'] as String?) ?? '',
      labelEn: (json['label_en'] as String?) ?? '',
    );
  }
}

class AdapterSummary {
  const AdapterSummary({
    required this.id,
    required this.nameZh,
    required this.nameEn,
    required this.descriptionZh,
    required this.descriptionEn,
    this.enabled = false,
    this.activeMode = 'inactive',
    this.statusText = '',
    this.actions = const [],
    this.ownerSessionId,
  });

  final String id;
  final String nameZh;
  final String nameEn;
  final String descriptionZh;
  final String descriptionEn;
  final bool enabled;
  final String activeMode;
  final String statusText;
  final List<AdapterActionSpec> actions;
  final String? ownerSessionId;

  AdapterSummary copyWith({
    bool? enabled,
    String? ownerSessionId,
    bool clearOwnerSessionId = false,
  }) {
    return AdapterSummary(
      id: id,
      nameZh: nameZh,
      nameEn: nameEn,
      descriptionZh: descriptionZh,
      descriptionEn: descriptionEn,
      enabled: enabled ?? this.enabled,
      activeMode: activeMode,
      statusText: statusText,
      actions: actions,
      ownerSessionId: clearOwnerSessionId
          ? null
          : (ownerSessionId ?? this.ownerSessionId),
    );
  }

  factory AdapterSummary.fromJson(Map<String, dynamic> json) {
    return AdapterSummary(
      id: (json['id'] as String?) ?? '',
      nameZh: (json['name_zh'] as String?) ?? '',
      nameEn: (json['name_en'] as String?) ?? '',
      descriptionZh: (json['description_zh'] as String?) ?? '',
      descriptionEn: (json['description_en'] as String?) ?? '',
      enabled: (json['enabled'] as bool?) ?? false,
      activeMode: (json['active_mode'] as String?) ?? 'inactive',
      statusText: (json['status_text'] as String?) ?? '',
      actions: ((json['actions'] as List?) ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(AdapterActionSpec.fromJson)
          .toList(),
      ownerSessionId: json['owner_session_id'] as String?,
    );
  }
}

class PortTestResult {
  const PortTestResult({
    required this.reachable,
    this.status = '',
    this.latencyMs,
    required this.detail,
  });

  final bool reachable;
  final String status;
  final double? latencyMs;
  final String detail;

  bool get isUnknown => status == 'unknown';

  factory PortTestResult.fromJson(Map<String, dynamic> json) {
    final reachable = (json['reachable'] as bool?) ?? false;
    final rawStatus = (json['status'] as String?) ?? '';
    return PortTestResult(
      reachable: reachable,
      status: rawStatus.isNotEmpty
          ? rawStatus
          : (reachable ? 'reachable' : 'unreachable'),
      latencyMs: (json['latency_ms'] as num?)?.toDouble(),
      detail: (json['detail'] as String?) ?? '',
    );
  }
}

class DetectedLanGame {
  const DetectedLanGame({
    required this.game,
    required this.motd,
    required this.hostIp,
    required this.remotePort,
    this.localProxyPort,
    this.isLocal = false,
  });

  final String game;
  final String motd;
  final String hostIp;
  final int remotePort;
  final int? localProxyPort;
  final bool isLocal;

  factory DetectedLanGame.fromJson(Map<String, dynamic> json) {
    return DetectedLanGame(
      game: (json['game'] as String?) ?? 'LAN Game',
      motd: (json['motd'] as String?) ?? 'LAN World',
      hostIp: (json['host_ip'] as String?) ?? '',
      remotePort: (json['remote_port'] as num?)?.toInt() ?? 0,
      localProxyPort: (json['local_proxy_port'] as num?)?.toInt(),
      isLocal: (json['is_local'] as bool?) ?? false,
    );
  }
}

class BroadcastRelayStatus {
  const BroadcastRelayStatus({
    this.enabled = false,
    this.ports = const [4445],
    this.boundPorts = const [],
    this.failedPorts = const [],
    this.forwardedPackets = 0,
    this.lastActivity = '未启用',
    this.detectedGames = const [],
    this.ownerSessionId,
  });

  final bool enabled;
  final List<int> ports;
  final List<int> boundPorts;
  final List<int> failedPorts;
  final int forwardedPackets;
  final String lastActivity;
  final List<DetectedLanGame> detectedGames;
  final String? ownerSessionId;

  BroadcastRelayStatus copyWith({
    bool? enabled,
    String? ownerSessionId,
    bool clearOwnerSessionId = false,
  }) {
    return BroadcastRelayStatus(
      enabled: enabled ?? this.enabled,
      ports: ports,
      boundPorts: boundPorts,
      failedPorts: failedPorts,
      forwardedPackets: forwardedPackets,
      lastActivity: lastActivity,
      detectedGames: detectedGames,
      ownerSessionId: clearOwnerSessionId
          ? null
          : (ownerSessionId ?? this.ownerSessionId),
    );
  }

  factory BroadcastRelayStatus.fromJson(Map<String, dynamic> json) {
    return BroadcastRelayStatus(
      enabled: (json['enabled'] as bool?) ?? false,
      ports: ((json['ports'] as List?) ?? const [4445])
          .whereType<num>()
          .map((e) => e.toInt())
          .toList(),
      boundPorts: ((json['bound_ports'] as List?) ?? const [])
          .whereType<num>()
          .map((e) => e.toInt())
          .toList(),
      failedPorts: ((json['failed_ports'] as List?) ?? const [])
          .whereType<num>()
          .map((e) => e.toInt())
          .toList(),
      forwardedPackets: (json['forwarded_packets'] as num?)?.toInt() ?? 0,
      lastActivity: (json['last_activity'] as String?) ?? '',
      detectedGames: ((json['detected_games'] as List?) ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(DetectedLanGame.fromJson)
          .toList(),
      ownerSessionId: json['owner_session_id'] as String?,
    );
  }
}

class UpdateProgress {
  const UpdateProgress({
    this.downloadedBytes = 0,
    this.totalBytes,
    this.mirror = '',
    this.stage = 'connecting',
    this.speedBps,
  });

  final int downloadedBytes;
  final int? totalBytes;
  final String mirror;
  final String stage;
  final int? speedBps;

  double? get fraction {
    final total = totalBytes;
    if (total == null || total <= 0) return null;
    return (downloadedBytes / total).clamp(0.0, 1.0);
  }

  factory UpdateProgress.fromJson(Map<String, dynamic> json) {
    return UpdateProgress(
      downloadedBytes: (json['downloaded_bytes'] as num?)?.toInt() ?? 0,
      totalBytes: (json['total_bytes'] as num?)?.toInt(),
      mirror: json['mirror'] is String ? json['mirror'] as String : '',
      stage: json['stage'] is String ? json['stage'] as String : 'downloading',
      speedBps: (json['speed_bps'] as num?)?.toInt(),
    );
  }
}

class UpdateInfo {
  const UpdateInfo({
    this.currentVersion = '0.10.0',
    this.latestVersion = '0.10.0',
    this.hasUpdate = false,
    this.releaseNotes = '',
    this.downloadUrl = '',
    this.releaseUrl = '',
    this.assetName = 'LanLink.exe',
    this.sha256,
    this.sigUrl,
    this.publishedAt,
    this.checkedVia = '',
  });

  final String currentVersion;
  final String latestVersion;
  final bool hasUpdate;
  final String releaseNotes;
  final String downloadUrl;
  final String releaseUrl;
  final String assetName;
  final String? sha256;
  final String? sigUrl;
  final String? publishedAt;
  final String checkedVia;

  factory UpdateInfo.fromJson(Map<String, dynamic> json) {
    return UpdateInfo(
      currentVersion: json['current_version'] is String
          ? json['current_version'] as String
          : '0.10.0',
      latestVersion: json['latest_version'] is String
          ? json['latest_version'] as String
          : '0.10.0',
      hasUpdate: (json['has_update'] as bool?) ?? false,
      releaseNotes:
          json['release_notes'] is String ? json['release_notes'] as String : '',
      downloadUrl:
          json['download_url'] is String ? json['download_url'] as String : '',
      releaseUrl:
          json['release_url'] is String ? json['release_url'] as String : '',
      assetName: json['asset_name'] is String
          ? json['asset_name'] as String
          : 'LanLink.exe',
      sha256: json['sha256'] is String ? json['sha256'] as String : null,
      sigUrl: json['sig_url'] is String ? json['sig_url'] as String : null,
      publishedAt:
          json['published_at'] is String ? json['published_at'] as String : null,
      checkedVia:
          json['checked_via'] is String ? json['checked_via'] as String : '',
    );
  }
}

class ApplyUpdateResponse {
  const ApplyUpdateResponse({
    required this.ok,
    required this.willRestart,
    required this.downloadedPath,
    required this.mirrorUsed,
    required this.message,
  });

  final bool ok;
  final bool willRestart;
  final String downloadedPath;
  final String mirrorUsed;
  final String message;

  factory ApplyUpdateResponse.fromJson(Map<String, dynamic> json) {
    return ApplyUpdateResponse(
      ok: (json['ok'] as bool?) ?? false,
      willRestart: (json['will_restart'] as bool?) ?? false,
      downloadedPath: (json['downloaded_path'] as String?) ?? '',
      mirrorUsed: (json['mirror_used'] as String?) ?? '',
      message: (json['message'] as String?) ?? '',
    );
  }
}

class Civ6AdapterState {
  const Civ6AdapterState({
    this.enabled = false,
    this.activeMode = 'inactive',
    this.gameRunning = false,
    this.processes = const [],
    this.roomPort62900Ready = false,
    this.sessionPort62056Ready = false,
    this.ephemeralPortCount = 0,
    this.targetHostIp = '10.144.144.1',
    this.fakeHostIp = '127.0.127.1',
    this.discoveryRequests = 0,
    this.discoveryResponses = 0,
    this.sessionTxPackets = 0,
    this.sessionRxPackets = 0,
    this.lastActivity = '未启用（可选插件）',
    this.ownerSessionId,
  });

  final bool enabled;
  final String activeMode;
  final bool gameRunning;
  final List<String> processes;
  final bool roomPort62900Ready;
  final bool sessionPort62056Ready;
  final int ephemeralPortCount;
  final String targetHostIp;
  final String fakeHostIp;
  final int discoveryRequests;
  final int discoveryResponses;
  final int sessionTxPackets;
  final int sessionRxPackets;
  final String lastActivity;
  final String? ownerSessionId;

  Civ6AdapterState copyWith({
    bool? enabled,
    String? ownerSessionId,
    bool clearOwnerSessionId = false,
  }) {
    return Civ6AdapterState(
      enabled: enabled ?? this.enabled,
      activeMode: activeMode,
      gameRunning: gameRunning,
      processes: processes,
      roomPort62900Ready: roomPort62900Ready,
      sessionPort62056Ready: sessionPort62056Ready,
      ephemeralPortCount: ephemeralPortCount,
      targetHostIp: targetHostIp,
      fakeHostIp: fakeHostIp,
      discoveryRequests: discoveryRequests,
      discoveryResponses: discoveryResponses,
      sessionTxPackets: sessionTxPackets,
      sessionRxPackets: sessionRxPackets,
      lastActivity: lastActivity,
      ownerSessionId: clearOwnerSessionId
          ? null
          : (ownerSessionId ?? this.ownerSessionId),
    );
  }

  factory Civ6AdapterState.fromJson(Map<String, dynamic> json) {
    return Civ6AdapterState(
      enabled: (json['enabled'] as bool?) ?? false,
      activeMode: (json['active_mode'] as String?) ?? 'inactive',
      gameRunning: (json['game_running'] as bool?) ?? false,
      processes: ((json['processes'] as List?) ?? const [])
          .map((e) => e.toString())
          .toList(),
      roomPort62900Ready: (json['room_port_62900_ready'] as bool?) ?? false,
      sessionPort62056Ready:
          (json['session_port_62056_ready'] as bool?) ?? false,
      ephemeralPortCount: (json['ephemeral_port_count'] as num?)?.toInt() ?? 0,
      targetHostIp: (json['target_host_ip'] as String?) ?? '10.144.144.1',
      fakeHostIp: (json['fake_host_ip'] as String?) ?? '127.0.127.1',
      discoveryRequests: (json['discovery_requests'] as num?)?.toInt() ?? 0,
      discoveryResponses: (json['discovery_responses'] as num?)?.toInt() ?? 0,
      sessionTxPackets: (json['session_tx_packets'] as num?)?.toInt() ?? 0,
      sessionRxPackets: (json['session_rx_packets'] as num?)?.toInt() ?? 0,
      lastActivity: (json['last_activity'] as String?) ?? '',
      ownerSessionId: json['owner_session_id'] as String?,
    );
  }
}

class DiagnosticReport {
  const DiagnosticReport({
    this.checkedAt,
    this.hasPublicIpv6 = false,
    this.localIpv4s = const [],
    this.localIpv6s = const [],
    this.stunPublicAddr,
    this.natHint = '',
    this.easytierFound = false,
    this.easytierPath,
    this.easytierCliFound = false,
    this.isElevatedAdmin = false,
    this.proxyTunDetected = false,
    this.routerFakeIpDetected = false,
    this.occupiedSubnets = const [],
    this.logFilePath,
    this.notes = const [],
  });

  final String? checkedAt;
  final bool hasPublicIpv6;
  final List<String> localIpv4s;
  final List<String> localIpv6s;
  final String? stunPublicAddr;
  final String natHint;
  final bool easytierFound;
  final String? easytierPath;
  final bool easytierCliFound;
  final bool isElevatedAdmin;
  final bool proxyTunDetected;
  final bool routerFakeIpDetected;
  final List<String> occupiedSubnets;
  final String? logFilePath;
  final List<String> notes;

  factory DiagnosticReport.fromJson(Map<String, dynamic> json) {
    return DiagnosticReport(
      checkedAt: json['checked_at'] as String?,
      hasPublicIpv6: (json['has_public_ipv6'] as bool?) ?? false,
      localIpv4s: ((json['local_ipv4s'] as List?) ?? const [])
          .map((e) => e.toString())
          .toList(),
      localIpv6s: ((json['local_ipv6s'] as List?) ?? const [])
          .map((e) => e.toString())
          .toList(),
      stunPublicAddr: json['stun_public_addr'] as String?,
      natHint: (json['nat_hint'] as String?) ?? '',
      easytierFound: (json['easytier_found'] as bool?) ?? false,
      easytierPath: json['easytier_path'] as String?,
      easytierCliFound: (json['easytier_cli_found'] as bool?) ?? false,
      isElevatedAdmin: (json['is_elevated_admin'] as bool?) ?? false,
      proxyTunDetected: (json['proxy_tun_detected'] as bool?) ?? false,
      routerFakeIpDetected: (json['router_fake_ip_detected'] as bool?) ?? false,
      occupiedSubnets: ((json['occupied_subnets'] as List?) ?? const [])
          .map((e) => e.toString())
          .toList(),
      logFilePath: json['log_file_path'] as String?,
      notes: ((json['notes'] as List?) ?? const [])
          .map((e) => e.toString())
          .toList(),
    );
  }
}

class AutoStartStatus {
  const AutoStartStatus({
    this.supported = false,
    this.enabled = false,
    this.mode = 'none',
    this.headless = false,
    this.registeredExe,
    this.currentExe,
    this.pathMismatch = false,
    this.needsElevationForTun = false,
  });

  final bool supported;
  final bool enabled;
  final String mode; // 'none', 'registry', 'task_scheduler'
  final bool headless;
  final String? registeredExe;
  final String? currentExe;
  final bool pathMismatch;
  final bool needsElevationForTun;

  bool get isTaskScheduler => mode == 'task_scheduler';

  factory AutoStartStatus.fromJson(Map<String, dynamic> json) {
    return AutoStartStatus(
      supported: (json['supported'] as bool?) ?? false,
      enabled: (json['enabled'] as bool?) ?? false,
      mode: (json['mode'] as String?) ?? 'none',
      headless: (json['headless'] as bool?) ?? false,
      registeredExe: json['registered_exe'] as String?,
      currentExe: json['current_exe'] as String?,
      pathMismatch: (json['path_mismatch'] as bool?) ?? false,
      needsElevationForTun:
          (json['needs_elevation_for_tun'] as bool?) ?? false,
    );
  }
}

class WindowsServiceStatus {
  const WindowsServiceStatus({
    this.supported = false,
    this.installed = false,
    this.running = false,
    this.activeInThisCore = false,
    this.runMode = 'managed',
    this.installedVersion,
    this.versionMismatch = false,
    this.needsRepair = false,
    this.missingFiles = const [],
  });

  final bool supported;
  final bool installed;
  final bool running;
  final bool activeInThisCore;
  final String runMode; // 'managed', 'headless', 'service'
  final String? installedVersion;
  final bool versionMismatch;
  final bool needsRepair;
  final List<String> missingFiles;

  bool get isServiceActive => activeInThisCore || (installed && running);
  bool get isHeadlessMode => runMode == 'headless';

  factory WindowsServiceStatus.fromJson(Map<String, dynamic> json) {
    return WindowsServiceStatus(
      supported: (json['supported'] as bool?) ?? false,
      installed: (json['installed'] as bool?) ?? false,
      running: (json['running'] as bool?) ?? false,
      activeInThisCore: (json['active_in_this_core'] as bool?) ?? false,
      runMode: (json['run_mode'] as String?) ?? 'managed',
      installedVersion: json['installed_version'] as String?,
      versionMismatch: (json['version_mismatch'] as bool?) ?? false,
      needsRepair: (json['needs_repair'] as bool?) ?? false,
      missingFiles: (json['missing_files'] as List<dynamic>?)
              ?.map((e) => e.toString())
              .toList() ??
          const [],
    );
  }
}

class UserSettings {
  const UserSettings({
    this.nickname = 'Player',
    this.preferredMode = 'tun',
    this.enableKcp = false,
    this.themeMode = 'system',
    this.seedColorHex = '#1A73E8',
    this.language = 'zh',
    this.relayFeedUrl = '',
    this.nicknameCustomized = false,
    this.closeToTray = true,
    this.uiScale = 1.0,
    this.broadcastRelayEnabled = false,
    this.autoStartOnBoot = false,
    this.autoStartSilent = true,
    this.autoStartHeadless = false,
    this.autoStartRoomIds = const [],
    this.proMode = false,
    this.enableQuicProxy = false,
    this.latencyFirst = true,
    this.useSmoltcp = false,
    this.listenPort,
    this.mtu,
  });

  final String nickname;
  final String preferredMode;
  final bool enableKcp;
  final String themeMode;
  final String seedColorHex;
  final String language;
  final String relayFeedUrl;
  final bool nicknameCustomized;
  final bool closeToTray;
  final double uiScale;
  final bool broadcastRelayEnabled;
  final bool autoStartOnBoot;
  final bool autoStartSilent;
  final bool autoStartHeadless;
  final List<String> autoStartRoomIds;
  final bool proMode;
  final bool enableQuicProxy;
  final bool latencyFirst;
  final bool useSmoltcp;
  final int? listenPort;
  final int? mtu;

  UserSettings copyWith({
    String? nickname,
    String? preferredMode,
    bool? enableKcp,
    String? themeMode,
    String? seedColorHex,
    String? language,
    String? relayFeedUrl,
    bool? nicknameCustomized,
    bool? closeToTray,
    double? uiScale,
    bool? broadcastRelayEnabled,
    bool? autoStartOnBoot,
    bool? autoStartSilent,
    bool? autoStartHeadless,
    List<String>? autoStartRoomIds,
    bool? proMode,
    bool? enableQuicProxy,
    bool? latencyFirst,
    bool? useSmoltcp,
    int? listenPort,
    bool clearListenPort = false,
    int? mtu,
    bool clearMtu = false,
  }) {
    return UserSettings(
      nickname: nickname ?? this.nickname,
      preferredMode: preferredMode ?? this.preferredMode,
      enableKcp: enableKcp ?? this.enableKcp,
      themeMode: themeMode ?? this.themeMode,
      seedColorHex: seedColorHex ?? this.seedColorHex,
      language: language ?? this.language,
      relayFeedUrl: relayFeedUrl ?? this.relayFeedUrl,
      nicknameCustomized: nicknameCustomized ?? this.nicknameCustomized,
      closeToTray: closeToTray ?? this.closeToTray,
      uiScale: uiScale ?? this.uiScale,
      broadcastRelayEnabled:
          broadcastRelayEnabled ?? this.broadcastRelayEnabled,
      autoStartOnBoot: autoStartOnBoot ?? this.autoStartOnBoot,
      autoStartSilent: autoStartSilent ?? this.autoStartSilent,
      autoStartHeadless: autoStartHeadless ?? this.autoStartHeadless,
      autoStartRoomIds: autoStartRoomIds ?? this.autoStartRoomIds,
      proMode: proMode ?? this.proMode,
      enableQuicProxy: enableQuicProxy ?? this.enableQuicProxy,
      latencyFirst: latencyFirst ?? this.latencyFirst,
      useSmoltcp: useSmoltcp ?? this.useSmoltcp,
      listenPort: clearListenPort ? null : (listenPort ?? this.listenPort),
      mtu: clearMtu ? null : (mtu ?? this.mtu),
    );
  }

  Map<String, dynamic> toJson() => {
        'nickname': nickname,
        'preferred_mode': preferredMode,
        'enable_kcp': enableKcp,
        'theme_mode': themeMode,
        'seed_color_hex': seedColorHex,
        'language': language,
        'relay_feed_url': relayFeedUrl,
        'nickname_customized': nicknameCustomized,
        'close_to_tray': closeToTray,
        'ui_scale': uiScale,
        'broadcast_relay_enabled': broadcastRelayEnabled,
        'auto_start_on_boot': autoStartOnBoot,
        'auto_start_silent': autoStartSilent,
        'auto_start_headless': autoStartHeadless,
        'auto_start_room_ids': autoStartRoomIds,
        'pro_mode': proMode,
        'enable_quic_proxy': enableQuicProxy,
        'latency_first': latencyFirst,
        'use_smoltcp': useSmoltcp,
        if (listenPort != null) 'listen_port': listenPort,
        if (mtu != null) 'mtu': mtu,
      };

  factory UserSettings.fromJson(Map<String, dynamic> json) {
    final rawScale = (json['ui_scale'] as num?)?.toDouble() ?? 1.0;
    return UserSettings(
      nickname: (json['nickname'] as String?) ?? 'Player',
      preferredMode: (json['preferred_mode'] as String?) ?? 'tun',
      enableKcp: (json['enable_kcp'] as bool?) ?? false,
      themeMode: (json['theme_mode'] as String?) ?? 'system',
      seedColorHex: (json['seed_color_hex'] as String?) ?? '#1A73E8',
      language: (json['language'] as String?) ?? 'zh',
      relayFeedUrl: (json['relay_feed_url'] as String?) ?? '',
      nicknameCustomized: (json['nickname_customized'] as bool?) ?? false,
      closeToTray: (json['close_to_tray'] as bool?) ?? true,
      uiScale: rawScale.clamp(0.85, 1.25),
      broadcastRelayEnabled: (json['broadcast_relay_enabled'] as bool?) ?? false,
      autoStartOnBoot: (json['auto_start_on_boot'] as bool?) ?? false,
      autoStartSilent: (json['auto_start_silent'] as bool?) ?? true,
      autoStartHeadless: (json['auto_start_headless'] as bool?) ?? false,
      autoStartRoomIds: ((json['auto_start_room_ids'] as List?) ?? const [])
          .map((e) => e.toString())
          .where((e) => e.trim().isNotEmpty)
          .toList(),
      proMode: (json['pro_mode'] as bool?) ?? false,
      enableQuicProxy: (json['enable_quic_proxy'] as bool?) ?? false,
      latencyFirst: (json['latency_first'] as bool?) ?? true,
      useSmoltcp: (json['use_smoltcp'] as bool?) ?? false,
      listenPort: (json['listen_port'] as num?)?.toInt(),
      mtu: (json['mtu'] as num?)?.toInt(),
    );
  }
}

class LogEntry {
  const LogEntry({
    required this.id,
    required this.timestamp,
    required this.level,
    required this.source,
    required this.message,
    this.repeatCount = 1,
  });

  final int id;
  final String timestamp;
  final String level;
  final String source;
  final String message;
  final int repeatCount;

  factory LogEntry.fromJson(Map<String, dynamic> json) {
    final rc = (json['repeat_count'] as num?)?.toInt() ?? 1;
    return LogEntry(
      id: (json['id'] as num?)?.toInt() ?? 0,
      timestamp: (json['timestamp'] as String?) ?? '',
      level: (json['level'] as String?) ?? 'info',
      source: (json['source'] as String?) ?? 'core',
      message: (json['message'] as String?) ?? '',
      repeatCount: rc < 1 ? 1 : rc,
    );
  }
}

class InvitePortForward {
  const InvitePortForward({
    required this.name,
    required this.protocol,
    required this.localPort,
    required this.remotePort,
  });

  final String name;
  final String protocol;
  final int localPort;
  final int remotePort;

  Map<String, dynamic> toJson() => {
        'name': name,
        'protocol': protocol,
        'local_port': localPort,
        'remote_port': remotePort,
      };

  factory InvitePortForward.fromJson(Map<String, dynamic> json) {
    return InvitePortForward(
      name: (json['name'] as String?) ?? '',
      protocol: (json['protocol'] as String?) ?? 'tcp',
      localPort: (json['local_port'] as num?)?.toInt() ?? 0,
      remotePort: (json['remote_port'] as num?)?.toInt() ?? 0,
    );
  }
}

class InvitePayload {
  const InvitePayload({
    this.version = 1,
    required this.roomName,
    this.roomSecret,
    this.label,
    this.peerUris = const [],
    this.usePublicRelays = true,
    this.recommendedMode = 'tun',
    this.hostVirtualIp = '10.144.144.1',
    this.gamePresets = const [],
    this.customPortForwards = const [],
    this.broadcastRelay = false,
    this.broadcastPorts = const [],
    this.civ6AddonSuggested = false,
  });

  final int version;
  final String roomName;
  final String? roomSecret;
  final String? label;
  final List<String> peerUris;
  final bool usePublicRelays;
  final String recommendedMode;
  final String hostVirtualIp;
  final List<String> gamePresets;
  final List<InvitePortForward> customPortForwards;
  final bool broadcastRelay;
  final List<int> broadcastPorts;
  final bool civ6AddonSuggested;

  String get displayLabel =>
      (label != null && label!.trim().isNotEmpty) ? label!.trim() : roomName;

  factory InvitePayload.fromJson(Map<String, dynamic> json) {
    return InvitePayload(
      version: (json['version'] as num?)?.toInt() ?? 1,
      roomName: (json['room_name'] as String?) ?? '',
      roomSecret: json['room_secret'] as String?,
      label: json['label'] as String?,
      peerUris: ((json['peer_uris'] as List?) ?? const [])
          .map((e) => e.toString())
          .toList(),
      usePublicRelays: (json['use_public_relays'] as bool?) ?? true,
      recommendedMode: (json['recommended_mode'] as String?) ?? 'tun',
      hostVirtualIp: (json['host_virtual_ip'] as String?) ?? '10.144.144.1',
      gamePresets: ((json['game_presets'] as List?) ?? const [])
          .map((e) => e.toString())
          .toList(),
      customPortForwards: ((json['custom_port_forwards'] as List?) ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(InvitePortForward.fromJson)
          .where((e) => e.localPort >= 1 && e.remotePort >= 1)
          .toList(),
      broadcastRelay: (json['broadcast_relay'] as bool?) ?? false,
      broadcastPorts: ((json['broadcast_ports'] as List?) ?? const [])
          .whereType<num>()
          .map((e) => e.toInt())
          .where((p) => p >= 1 && p <= 65535)
          .toList(),
      civ6AddonSuggested: (json['civ6_addon_suggested'] as bool?) ?? false,
    );
  }
}

class PokeEvent {
  const PokeEvent({
    required this.sessionId,
    required this.roomLabel,
    required this.fromNickname,
    required this.fromIp,
    this.timestamp = '',
  });

  final String sessionId;
  final String roomLabel;
  final String fromNickname;
  final String fromIp;
  final String timestamp;

  factory PokeEvent.fromJson(Map<String, dynamic> json) {
    return PokeEvent(
      sessionId: (json['session_id'] as String?) ?? '',
      roomLabel: (json['room_label'] as String?) ?? '',
      fromNickname: (json['from_nickname'] as String?) ?? '',
      fromIp: (json['from_ip'] as String?) ?? '',
      timestamp: (json['timestamp'] as String?) ?? '',
    );
  }
}

class AppSnapshot {
  const AppSnapshot({
    this.coreVersion = '0.10.0',
    this.session = const ActiveSessionInfo(),
    this.peers = const [],
    this.sessions = const [],
    this.focusedSessionId,
    this.supportsMultiSession = false,
    this.relays = const [],
    this.rooms = const [],
    this.activeRoomId,
    this.portForwards = const [],
    this.broadcastRelay = const BroadcastRelayStatus(),
    this.civ6 = const Civ6AdapterState(),
    this.adapters = const [],
    this.diagnostics = const DiagnosticReport(),
    this.autoStart = const AutoStartStatus(),
    this.serviceStatus = const WindowsServiceStatus(),
    this.settings = const UserSettings(),
    this.updateInfo,
    this.recentLogs = const [],
  });

  final String coreVersion;
  final ActiveSessionInfo session;
  final List<PeerInfo> peers;
  final List<ActiveSessionEntry> sessions;
  final String? focusedSessionId;
  final bool supportsMultiSession;
  final List<RelayNode> relays;
  final List<RoomProfile> rooms;
  final String? activeRoomId;
  final List<PortForwardRule> portForwards;
  final BroadcastRelayStatus broadcastRelay;
  final Civ6AdapterState civ6;
  final List<AdapterSummary> adapters;
  final DiagnosticReport diagnostics;
  final AutoStartStatus autoStart;
  final WindowsServiceStatus serviceStatus;
  final UserSettings settings;
  final UpdateInfo? updateInfo;
  final List<LogEntry> recentLogs;

  /// Number of currently active (connected or starting) sessions.
  int get activeSessionCount {
    if (sessions.isNotEmpty) {
      return sessions.where((e) => e.session.isActive).length;
    }
    return session.isActive ? 1 : 0;
  }

  /// Find an active session entry matching a saved RoomProfile (prefer exact `roomId`,
  /// never matching explicit ephemeral/temporary sessions by `roomName` alone).
  ActiveSessionEntry? findRunningSessionForRoom(RoomProfile r) {
    for (final e in sessions) {
      if (e.session.isActive && e.roomId == r.id) {
        return e;
      }
    }
    for (final e in sessions) {
      if (e.session.isActive &&
          !e.isEphemeral &&
          (e.roomId == null || e.roomId!.isEmpty) &&
          e.session.roomName == r.roomName) {
        return e;
      }
    }
    return null;
  }

  bool isRoomRunning(RoomProfile r) {
    if (sessions.isNotEmpty) {
      final entry = findRunningSessionForRoom(r);
      return entry != null && entry.session.isConnected;
    }
    return session.isConnected && session.roomName == r.roomName;
  }

  bool isRoomStarting(RoomProfile r) {
    if (sessions.isNotEmpty) {
      final entry = findRunningSessionForRoom(r);
      return entry != null && entry.session.isStarting;
    }
    return session.isStarting && session.roomName == r.roomName;
  }

  RoomProfile? get activeRoom {
    if (rooms.isEmpty) return null;
    if (activeRoomId != null) {
      for (final r in rooms) {
        if (r.id == activeRoomId) return r;
      }
    }
    return rooms.first;
  }

  /// The saved RoomProfile matching the currently focused running session, or `null` when
  /// running a temporary (ephemeral) invite/quick room.
  RoomProfile? get runningSavedRoom {
    if (!session.isActive || session.roomName.isEmpty) return null;
    ActiveSessionEntry? focusedEntry;
    if (focusedSessionId != null && focusedSessionId!.isNotEmpty) {
      for (final e in sessions) {
        if (e.sessionId == focusedSessionId) {
          focusedEntry = e;
          break;
        }
      }
    }
    final focusedRoomId = focusedEntry?.roomId;
    if (focusedRoomId != null && focusedRoomId.isNotEmpty) {
      for (final r in rooms) {
        if (r.id == focusedRoomId) return r;
      }
      return null;
    }
    if (focusedEntry != null && focusedEntry.isEphemeral) {
      return null;
    }
    for (final r in rooms) {
      if (r.roomName == session.roomName) return r;
    }
    return null;
  }

  bool get isRunningTemporaryRoom =>
      session.isActive && session.roomName.isNotEmpty && runningSavedRoom == null;

  /// Actual human players in the focused virtual room (filters out EasyTier PublicServer_* relays).
  List<PeerInfo> get playerPeers =>
      peers.where((p) => !p.isPublicServer).toList();

  AppSnapshot copyWith({
    String? coreVersion,
    ActiveSessionInfo? session,
    List<PeerInfo>? peers,
    List<ActiveSessionEntry>? sessions,
    String? focusedSessionId,
    bool clearFocusedSessionId = false,
    bool? supportsMultiSession,
    List<RelayNode>? relays,
    List<RoomProfile>? rooms,
    String? activeRoomId,
    bool clearActiveRoomId = false,
    List<PortForwardRule>? portForwards,
    BroadcastRelayStatus? broadcastRelay,
    Civ6AdapterState? civ6,
    List<AdapterSummary>? adapters,
    DiagnosticReport? diagnostics,
    AutoStartStatus? autoStart,
    WindowsServiceStatus? serviceStatus,
    UserSettings? settings,
    UpdateInfo? updateInfo,
    bool clearUpdateInfo = false,
    List<LogEntry>? recentLogs,
  }) {
    return AppSnapshot(
      coreVersion: coreVersion ?? this.coreVersion,
      session: session ?? this.session,
      peers: peers ?? this.peers,
      sessions: sessions ?? this.sessions,
      focusedSessionId: clearFocusedSessionId
          ? null
          : (focusedSessionId ?? this.focusedSessionId),
      supportsMultiSession: supportsMultiSession ?? this.supportsMultiSession,
      relays: relays ?? this.relays,
      rooms: rooms ?? this.rooms,
      activeRoomId:
          clearActiveRoomId ? null : (activeRoomId ?? this.activeRoomId),
      portForwards: portForwards ?? this.portForwards,
      broadcastRelay: broadcastRelay ?? this.broadcastRelay,
      civ6: civ6 ?? this.civ6,
      adapters: adapters ?? this.adapters,
      diagnostics: diagnostics ?? this.diagnostics,
      autoStart: autoStart ?? this.autoStart,
      serviceStatus: serviceStatus ?? this.serviceStatus,
      settings: settings ?? this.settings,
      updateInfo: clearUpdateInfo ? null : (updateInfo ?? this.updateInfo),
      recentLogs: recentLogs ?? this.recentLogs,
    );
  }

  factory AppSnapshot.fromJson(Map<String, dynamic> json) {
    return AppSnapshot(
      coreVersion: json['core_version'] is String
          ? json['core_version'] as String
          : '0.10.0',
      session: json['session'] is Map<String, dynamic>
          ? ActiveSessionInfo.fromJson(json['session'] as Map<String, dynamic>)
          : const ActiveSessionInfo(),
      peers: ((json['peers'] as List?) ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(PeerInfo.fromJson)
          .toList(),
      sessions: ((json['sessions'] as List?) ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(ActiveSessionEntry.fromJson)
          .toList(),
      focusedSessionId: json['focused_session_id'] as String?,
      supportsMultiSession: (json['supports_multi_session'] as bool?) ?? false,
      relays: ((json['relays'] as List?) ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(RelayNode.fromJson)
          .toList(),
      rooms: ((json['rooms'] as List?) ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(RoomProfile.fromJson)
          .toList(),
      activeRoomId: json['active_room_id'] as String?,
      portForwards: ((json['port_forwards'] as List?) ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(PortForwardRule.fromJson)
          .toList(),
      broadcastRelay: json['broadcast_relay'] is Map<String, dynamic>
          ? BroadcastRelayStatus.fromJson(
              json['broadcast_relay'] as Map<String, dynamic>,
            )
          : const BroadcastRelayStatus(),
      civ6: json['civ6'] is Map<String, dynamic>
          ? Civ6AdapterState.fromJson(json['civ6'] as Map<String, dynamic>)
          : const Civ6AdapterState(),
      adapters: ((json['adapters'] as List?) ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(AdapterSummary.fromJson)
          .toList(),
      diagnostics: json['diagnostics'] is Map<String, dynamic>
          ? DiagnosticReport.fromJson(
              json['diagnostics'] as Map<String, dynamic>,
            )
          : const DiagnosticReport(),
      autoStart: json['auto_start'] is Map<String, dynamic>
          ? AutoStartStatus.fromJson(
              json['auto_start'] as Map<String, dynamic>,
            )
          : const AutoStartStatus(),
      serviceStatus: json['service_status'] is Map<String, dynamic>
          ? WindowsServiceStatus.fromJson(
              json['service_status'] as Map<String, dynamic>,
            )
          : const WindowsServiceStatus(),
      settings: json['settings'] is Map<String, dynamic>
          ? UserSettings.fromJson(json['settings'] as Map<String, dynamic>)
          : const UserSettings(),
      updateInfo: json['update_info'] is Map<String, dynamic>
          ? UpdateInfo.fromJson(json['update_info'] as Map<String, dynamic>)
          : null,
      recentLogs: ((json['recent_logs'] as List?) ?? const [])
          .whereType<Map<String, dynamic>>()
          .map(LogEntry.fromJson)
          .toList(),
    );
  }
}

class BackupExportResult {
  const BackupExportResult({
    required this.format,
    required this.filename,
    required this.blob,
    this.roomsCount = 0,
    this.customRelaysCount = 0,
    this.portForwardsCount = 0,
  });

  final String format;
  final String filename;
  final String blob;
  final int roomsCount;
  final int customRelaysCount;
  final int portForwardsCount;

  factory BackupExportResult.fromJson(Map<String, dynamic> json) {
    return BackupExportResult(
      format: (json['format'] as String?) ?? 'lanlink-backup-v1',
      filename: (json['filename'] as String?) ?? 'LanLink-backup.llbak',
      blob: (json['blob'] as String?) ?? '',
      roomsCount: (json['rooms_count'] as num?)?.toInt() ?? 0,
      customRelaysCount: (json['custom_relays_count'] as num?)?.toInt() ?? 0,
      portForwardsCount: (json['port_forwards_count'] as num?)?.toInt() ?? 0,
    );
  }
}

class BackupImportResult {
  const BackupImportResult({
    required this.mode,
    this.importedRooms = 0,
    this.skippedRooms = 0,
    this.importedRelays = 0,
    this.importedForwards = 0,
    this.settingsApplied = false,
  });

  final String mode;
  final int importedRooms;
  final int skippedRooms;
  final int importedRelays;
  final int importedForwards;
  final bool settingsApplied;

  factory BackupImportResult.fromJson(Map<String, dynamic> json) {
    return BackupImportResult(
      mode: (json['mode'] as String?) ?? 'merge',
      importedRooms: (json['imported_rooms'] as num?)?.toInt() ?? 0,
      skippedRooms: (json['skipped_rooms'] as num?)?.toInt() ?? 0,
      importedRelays: (json['imported_relays'] as num?)?.toInt() ?? 0,
      importedForwards: (json['imported_forwards'] as num?)?.toInt() ?? 0,
      settingsApplied: (json['settings_applied'] as bool?) ?? false,
    );
  }
}

/// Legacy alias kept so any existing helper call continues working cleanly.
String formatBytes(int bytes) {
  if (bytes < 1024) return '$bytes B';
  if (bytes < 1024 * 1024) return '${(bytes / 1024).toStringAsFixed(1)} KB';
  if (bytes < 1024 * 1024 * 1024) {
    return '${(bytes / (1024 * 1024)).toStringAsFixed(1)} MB';
  }
  return '${(bytes / (1024 * 1024 * 1024)).toStringAsFixed(2)} GB';
}
