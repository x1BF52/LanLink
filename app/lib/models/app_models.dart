// Strongly typed Dart models mirroring `lanlink-core` v0.9 JSON schema.

// Type-safe JSON readers: core updates, cached settings, or malformed payloads must never
// crash model decoding via unchecked `as` casts or non-finite `num.toInt()` conversions.
String? _asStrOrNull(Object? value) => value is String ? value : null;

String _asStr(Object? value, [String fallback = '']) =>
    value is String ? value : fallback;

bool? _asBoolOrNull(Object? value) => value is bool ? value : null;

bool _asBool(Object? value, [bool fallback = false]) =>
    value is bool ? value : fallback;

int? _asIntOrNull(Object? value) =>
    value is num && value.isFinite ? value.toInt() : null;

int _asInt(Object? value, [int fallback = 0]) =>
    _asIntOrNull(value) ?? fallback;

double? _asDoubleOrNull(Object? value) =>
    value is num && value.isFinite ? value.toDouble() : null;

double _asDouble(Object? value, [double fallback = 0.0]) =>
    _asDoubleOrNull(value) ?? fallback;

List<Object?> _asList(Object? value) =>
    value is List<Object?> ? value : const <Object?>[];

List<String> _asStrList(Object? value) =>
    _asList(value).whereType<String>().toList();

Map<String, dynamic>? _asMap(Object? value) {
  if (value is! Map<Object?, Object?>) return null;
  final out = <String, dynamic>{};
  for (final entry in value.entries) {
    final key = entry.key;
    if (key is String) out[key] = entry.value;
  }
  return out;
}

List<Map<String, dynamic>> _asMapList(Object? value) =>
    _asList(value)
        .map(_asMap)
        .whereType<Map<String, dynamic>>()
        .toList();

List<int> _asPortList(Object? value) =>
    _asList(value)
        .map(_asIntOrNull)
        .whereType<int>()
        .where((p) => p >= 1 && p <= 65535)
        .toList();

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
    final mapped = _asStrOrNull(json['mapped_cidr']);
    return ProxyNetworkRule(
      cidr: _asStr(json['cidr']),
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
    final relay = _asStrOrNull(json['relay_ip']);
    return WolDevice(
      id: _asStr(json['id']),
      name: _asStr(json['name']),
      mac: _asStr(json['mac']),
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
      cidr: _asStr(json['cidr']),
      peerHostname: _asStr(json['peer_hostname']),
      peerIp: _asStr(json['peer_ip']),
      conflictsLocal: _asBool(json['conflicts_local']),
      accepted: _asBool(json['accepted']),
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
      ip: _asStr(json['ip']),
      mac: _asStr(json['mac']),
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
      targetIp: _asStr(json['target_ip']),
      method: _asStr(json['method']),
      samplesMs: _asList(json['samples_ms']).map(_asDoubleOrNull).toList(),
      sent: _asInt(json['sent']),
      received: _asInt(json['received']),
      lossPct: _asDouble(json['loss_pct']),
      minMs: _asDoubleOrNull(json['min_ms']),
      avgMs: _asDoubleOrNull(json['avg_ms']),
      maxMs: _asDoubleOrNull(json['max_ms']),
      jitterMs: _asDoubleOrNull(json['jitter_ms']),
      routeType: _asStrOrNull(json['route_type']),
      tunnelProto: _asStrOrNull(json['tunnel_proto']),
      detail: _asStr(json['detail']),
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
      sessionId: _asStr(json['session_id']),
      roomId: _asStrOrNull(json['room_id']),
      label: _asStr(json['label']),
      devName: _asStr(json['dev_name'], 'LanLink'),
      broadcastRelay: _asBool(json['broadcast_relay']),
      civ6Addon: _asBool(json['civ6_addon']),
      proxyNetworks: _asMapList(json['proxy_networks'])
          .map(ProxyNetworkRule.fromJson)
          .toList(),
      acceptRoutes: _asStrList(json['accept_routes'])
          .where((s) => s.isNotEmpty)
          .toList(),
      allowWolRelay: _asBool(json['allow_wol_relay']),
      discoveredRoutes: _asMapList(json['discovered_routes'])
          .map(DiscoveredRoute.fromJson)
          .where((r) => r.cidr.isNotEmpty)
          .toList(),
      status: _asStr(json['status'], 'disconnected'),
      role: _asStr(json['role'], 'host'),
      mode: _asStr(json['mode'], 'tun'),
      nickname: _asStr(json['nickname']),
      roomName: _asStr(json['room_name']),
      virtualIp: _asStr(json['virtual_ip']),
      hostVirtualIp: _asStr(json['host_virtual_ip'], '10.144.144.1'),
      peerUris: _asStrList(json['peer_uris']),
      enableKcp: _asBool(json['enable_kcp'], true),
      startedAt: _asStrOrNull(json['started_at']),
      errorMessage: _asStrOrNull(json['error_message']),
      connectedRelayName: _asStrOrNull(json['connected_relay_name']),
      connectedRelayRttMs: _asDoubleOrNull(json['connected_relay_rtt_ms']),
      totalRxBytes: _asInt(json['total_rx_bytes']),
      totalTxBytes: _asInt(json['total_tx_bytes']),
      subnetAvoidedConflict: _asBool(json['subnet_avoided_conflict']),
      configDirtyReason: _asStrOrNull(json['config_dirty_reason']),
      ipConflictWarning: _asStrOrNull(json['ip_conflict_warning']),
      forceRelay: _asBool(json['force_relay']),
      forceRelayReason: _asStrOrNull(json['force_relay_reason']),
      engineGeneration: _asInt(json['engine_generation']),
      effectiveMtu: _asIntOrNull(json['effective_mtu']),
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
    final entrySessionId = _asStr(json['session_id']);
    final rawSession = _asMap(json['session']) ?? <String, dynamic>{};
    if (_asStr(rawSession['session_id']).isEmpty &&
        entrySessionId.isNotEmpty) {
      rawSession['session_id'] = entrySessionId;
    }
    return ActiveSessionEntry(
      sessionId: entrySessionId,
      roomId: _asStrOrNull(json['room_id']),
      label: _asStr(json['label']),
      isEphemeral: _asBool(json['is_ephemeral']),
      session: rawSession.isNotEmpty
          ? ActiveSessionInfo.fromJson(rawSession)
          : const ActiveSessionInfo(),
      peers: _asMapList(json['peers']).map(PeerInfo.fromJson).toList(),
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
      id: _asStr(json['id']),
      label: _asStr(json['label']),
      role: _asStr(json['role'], 'host'),
      mode: _asStr(json['mode'], 'tun'),
      roomName: _asStr(json['room_name']),
      roomSecret: _asStr(json['room_secret']),
      peerUris: _asStrList(json['peer_uris']),
      usePublicRelays: _asBool(json['use_public_relays'], true),
      civ6Addon: _asBool(json['civ6_addon']),
      broadcastRelay: _asBool(json['broadcast_relay']),
      broadcastPorts: _asPortList(json['broadcast_ports']),
      gamePresets: _asStrList(json['game_presets']),
      hostVirtualIp: _asStrOrNull(json['host_virtual_ip']),
      localVirtualIp: _asStrOrNull(json['local_virtual_ip']),
      proxyNetworks: _asMapList(json['proxy_networks'])
          .map(ProxyNetworkRule.fromJson)
          .toList(),
      acceptRoutes: _asStrList(json['accept_routes'])
          .where((s) => s.isNotEmpty)
          .toList(),
      allowWolRelay: _asBool(json['allow_wol_relay']),
      wolWhitelistOnly: _asBool(json['wol_whitelist_only']),
      wolDevices: _asMapList(json['wol_devices'])
          .map(WolDevice.fromJson)
          .toList(),
      updatedAt: _asStr(json['updated_at']),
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
        _asMap(json['room']) ?? const <String, dynamic>{},
      ),
      inviteCode: _asStr(json['invite_code']),
      reloaded: _asBool(json['reloaded']),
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
      id: _asStr(json['id']),
      hostname: _asStr(json['hostname'], 'Player'),
      virtualIp: _asStr(json['virtual_ip']),
      routeType: _asStr(json['route_type'], 'unknown'),
      tunnelProto: _asStr(json['tunnel_proto'], '-'),
      latencyMs: _asDoubleOrNull(json['latency_ms']),
      lossRate: _asDoubleOrNull(json['loss_rate']),
      rxBytes: _asInt(json['rx_bytes']),
      txBytes: _asInt(json['tx_bytes']),
      natType: _asStr(json['nat_type'], 'Unknown'),
      isSelf: _asBool(json['is_self']),
      isPublicServer: _asBool(json['is_public_server']),
      proxyCidrs: _asStrList(json['proxy_cidrs'])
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
      id: _asStr(json['id']),
      name: _asStr(json['name']),
      uri: _asStr(json['uri']),
      notes: _asStr(json['notes']),
      isPublic: _asBool(json['is_public']),
      isBuiltin: _asBool(json['is_builtin']),
      enabled: _asBool(json['enabled'], true),
      lastRttMs: _asDoubleOrNull(json['last_rtt_ms']),
      reachable: _asBoolOrNull(json['reachable']),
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
    final rip = _asStrOrNull(json['remote_ip']);
    return PortForwardRule(
      id: _asStr(json['id']),
      name: _asStr(json['name']),
      protocol: _asStr(json['protocol'], 'tcp'),
      localPort: _asInt(json['local_port']),
      remotePort: _asInt(json['remote_port']),
      enabled: _asBool(json['enabled'], true),
      presetId: _asStrOrNull(json['preset_id']),
      roomId: _asStrOrNull(json['room_id']),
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
      protocol: _asStr(json['protocol'], 'tcp'),
      port: _asInt(json['port']),
      label: _asStr(json['label']),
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
      id: _asStr(json['id']),
      nameZh: _asStr(json['name_zh']),
      nameEn: _asStr(json['name_en']),
      descriptionZh: _asStr(json['description_zh']),
      descriptionEn: _asStr(json['description_en']),
      category: _asStr(json['category'], 'other'),
      ports: _asMapList(json['ports'])
          .map(PresetPort.fromJson)
          .toList(),
      broadcastPort: _asIntOrNull(json['broadcast_port']),
      requiresSpecialAdapter: _asBool(json['requires_special_adapter']),
      isExternalPlugin: _asBool(json['is_external_plugin']),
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
      id: _asStr(json['id']),
      labelZh: _asStr(json['label_zh']),
      labelEn: _asStr(json['label_en']),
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
      id: _asStr(json['id']),
      nameZh: _asStr(json['name_zh']),
      nameEn: _asStr(json['name_en']),
      descriptionZh: _asStr(json['description_zh']),
      descriptionEn: _asStr(json['description_en']),
      enabled: _asBool(json['enabled']),
      activeMode: _asStr(json['active_mode'], 'inactive'),
      statusText: _asStr(json['status_text']),
      actions: _asMapList(json['actions'])
          .map(AdapterActionSpec.fromJson)
          .toList(),
      ownerSessionId: _asStrOrNull(json['owner_session_id']),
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
    final reachable = _asBool(json['reachable']);
    final rawStatus = _asStr(json['status']);
    return PortTestResult(
      reachable: reachable,
      status: rawStatus.isNotEmpty
          ? rawStatus
          : (reachable ? 'reachable' : 'unreachable'),
      latencyMs: _asDoubleOrNull(json['latency_ms']),
      detail: _asStr(json['detail']),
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
      game: _asStr(json['game'], 'LAN Game'),
      motd: _asStr(json['motd'], 'LAN World'),
      hostIp: _asStr(json['host_ip']),
      remotePort: _asInt(json['remote_port']),
      localProxyPort: _asIntOrNull(json['local_proxy_port']),
      isLocal: _asBool(json['is_local']),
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
    final rawPorts = json['ports'];
    return BroadcastRelayStatus(
      enabled: _asBool(json['enabled']),
      ports: rawPorts is List<Object?> ? _asPortList(rawPorts) : const [4445],
      boundPorts: _asPortList(json['bound_ports']),
      failedPorts: _asPortList(json['failed_ports']),
      forwardedPackets: _asInt(json['forwarded_packets']),
      lastActivity: _asStr(json['last_activity']),
      detectedGames: _asMapList(json['detected_games'])
          .map(DetectedLanGame.fromJson)
          .toList(),
      ownerSessionId: _asStrOrNull(json['owner_session_id']),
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
      downloadedBytes: _asInt(json['downloaded_bytes']),
      totalBytes: _asIntOrNull(json['total_bytes']),
      mirror: _asStr(json['mirror']),
      stage: _asStr(json['stage'], 'downloading'),
      speedBps: _asIntOrNull(json['speed_bps']),
    );
  }
}

class UpdateInfo {
  const UpdateInfo({
    this.currentVersion = '0.10.1',
    this.latestVersion = '0.10.1',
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
      currentVersion: _asStr(json['current_version'], '0.10.1'),
      latestVersion: _asStr(json['latest_version'], '0.10.1'),
      hasUpdate: _asBool(json['has_update']),
      releaseNotes: _asStr(json['release_notes']),
      downloadUrl: _asStr(json['download_url']),
      releaseUrl: _asStr(json['release_url']),
      assetName: _asStr(json['asset_name'], 'LanLink.exe'),
      sha256: _asStrOrNull(json['sha256']),
      sigUrl: _asStrOrNull(json['sig_url']),
      publishedAt: _asStrOrNull(json['published_at']),
      checkedVia: _asStr(json['checked_via']),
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
      ok: _asBool(json['ok']),
      willRestart: _asBool(json['will_restart']),
      downloadedPath: _asStr(json['downloaded_path']),
      mirrorUsed: _asStr(json['mirror_used']),
      message: _asStr(json['message']),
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
      enabled: _asBool(json['enabled']),
      activeMode: _asStr(json['active_mode'], 'inactive'),
      gameRunning: _asBool(json['game_running']),
      processes: _asStrList(json['processes']),
      roomPort62900Ready: _asBool(json['room_port_62900_ready']),
      sessionPort62056Ready: _asBool(json['session_port_62056_ready']),
      ephemeralPortCount: _asInt(json['ephemeral_port_count']),
      targetHostIp: _asStr(json['target_host_ip'], '10.144.144.1'),
      fakeHostIp: _asStr(json['fake_host_ip'], '127.0.127.1'),
      discoveryRequests: _asInt(json['discovery_requests']),
      discoveryResponses: _asInt(json['discovery_responses']),
      sessionTxPackets: _asInt(json['session_tx_packets']),
      sessionRxPackets: _asInt(json['session_rx_packets']),
      lastActivity: _asStr(json['last_activity']),
      ownerSessionId: _asStrOrNull(json['owner_session_id']),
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
      checkedAt: _asStrOrNull(json['checked_at']),
      hasPublicIpv6: _asBool(json['has_public_ipv6']),
      localIpv4s: _asStrList(json['local_ipv4s']),
      localIpv6s: _asStrList(json['local_ipv6s']),
      stunPublicAddr: _asStrOrNull(json['stun_public_addr']),
      natHint: _asStr(json['nat_hint']),
      easytierFound: _asBool(json['easytier_found']),
      easytierPath: _asStrOrNull(json['easytier_path']),
      easytierCliFound: _asBool(json['easytier_cli_found']),
      isElevatedAdmin: _asBool(json['is_elevated_admin']),
      proxyTunDetected: _asBool(json['proxy_tun_detected']),
      routerFakeIpDetected: _asBool(json['router_fake_ip_detected']),
      occupiedSubnets: _asStrList(json['occupied_subnets']),
      logFilePath: _asStrOrNull(json['log_file_path']),
      notes: _asStrList(json['notes']),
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
      supported: _asBool(json['supported']),
      enabled: _asBool(json['enabled']),
      mode: _asStr(json['mode'], 'none'),
      headless: _asBool(json['headless']),
      registeredExe: _asStrOrNull(json['registered_exe']),
      currentExe: _asStrOrNull(json['current_exe']),
      pathMismatch: _asBool(json['path_mismatch']),
      needsElevationForTun: _asBool(json['needs_elevation_for_tun']),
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
      supported: _asBool(json['supported']),
      installed: _asBool(json['installed']),
      running: _asBool(json['running']),
      activeInThisCore: _asBool(json['active_in_this_core']),
      runMode: _asStr(json['run_mode'], 'managed'),
      installedVersion: _asStrOrNull(json['installed_version']),
      versionMismatch: _asBool(json['version_mismatch']),
      needsRepair: _asBool(json['needs_repair']),
      missingFiles: _asStrList(json['missing_files']),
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
    final rawScale = _asDouble(json['ui_scale'], 1.0);
    return UserSettings(
      nickname: _asStr(json['nickname'], 'Player'),
      preferredMode: _asStr(json['preferred_mode'], 'tun'),
      enableKcp: _asBool(json['enable_kcp']),
      themeMode: _asStr(json['theme_mode'], 'system'),
      seedColorHex: _asStr(json['seed_color_hex'], '#1A73E8'),
      language: _asStr(json['language'], 'zh'),
      relayFeedUrl: _asStr(json['relay_feed_url']),
      nicknameCustomized: _asBool(json['nickname_customized']),
      closeToTray: _asBool(json['close_to_tray'], true),
      uiScale: rawScale.isFinite ? rawScale.clamp(0.85, 1.25) : 1.0,
      broadcastRelayEnabled: _asBool(json['broadcast_relay_enabled']),
      autoStartOnBoot: _asBool(json['auto_start_on_boot']),
      autoStartSilent: _asBool(json['auto_start_silent'], true),
      autoStartHeadless: _asBool(json['auto_start_headless']),
      autoStartRoomIds: _asStrList(json['auto_start_room_ids'])
          .where((e) => e.trim().isNotEmpty)
          .toList(),
      proMode: _asBool(json['pro_mode']),
      enableQuicProxy: _asBool(json['enable_quic_proxy']),
      latencyFirst: _asBool(json['latency_first'], true),
      useSmoltcp: _asBool(json['use_smoltcp']),
      listenPort: _asIntOrNull(json['listen_port']),
      mtu: _asIntOrNull(json['mtu']),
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
    final rc = _asInt(json['repeat_count'], 1);
    return LogEntry(
      id: _asInt(json['id']),
      timestamp: _asStr(json['timestamp']),
      level: _asStr(json['level'], 'info'),
      source: _asStr(json['source'], 'core'),
      message: _asStr(json['message']),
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
      name: _asStr(json['name']),
      protocol: _asStr(json['protocol'], 'tcp'),
      localPort: _asInt(json['local_port']),
      remotePort: _asInt(json['remote_port']),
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
      version: _asInt(json['version'], 1),
      roomName: _asStr(json['room_name']),
      roomSecret: _asStrOrNull(json['room_secret']),
      label: _asStrOrNull(json['label']),
      peerUris: _asStrList(json['peer_uris']),
      usePublicRelays: _asBool(json['use_public_relays'], true),
      recommendedMode: _asStr(json['recommended_mode'], 'tun'),
      hostVirtualIp: _asStr(json['host_virtual_ip'], '10.144.144.1'),
      gamePresets: _asStrList(json['game_presets']),
      customPortForwards: _asMapList(json['custom_port_forwards'])
          .map(InvitePortForward.fromJson)
          .where((e) => e.localPort >= 1 && e.remotePort >= 1)
          .toList(),
      broadcastRelay: _asBool(json['broadcast_relay']),
      broadcastPorts: _asPortList(json['broadcast_ports']),
      civ6AddonSuggested: _asBool(json['civ6_addon_suggested']),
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
      sessionId: _asStr(json['session_id']),
      roomLabel: _asStr(json['room_label']),
      fromNickname: _asStr(json['from_nickname']),
      fromIp: _asStr(json['from_ip']),
      timestamp: _asStr(json['timestamp']),
    );
  }
}

class AppSnapshot {
  const AppSnapshot({
    this.coreVersion = '0.10.1',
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
    final sessionMap = _asMap(json['session']);
    final broadcastMap = _asMap(json['broadcast_relay']);
    final civ6Map = _asMap(json['civ6']);
    final diagnosticsMap = _asMap(json['diagnostics']);
    final autoStartMap = _asMap(json['auto_start']);
    final serviceStatusMap = _asMap(json['service_status']);
    final settingsMap = _asMap(json['settings']);
    final updateInfoMap = _asMap(json['update_info']);
    return AppSnapshot(
      coreVersion: _asStr(json['core_version'], '0.10.1'),
      session: sessionMap != null
          ? ActiveSessionInfo.fromJson(sessionMap)
          : const ActiveSessionInfo(),
      peers: _asMapList(json['peers']).map(PeerInfo.fromJson).toList(),
      sessions:
          _asMapList(json['sessions'])
              .map(ActiveSessionEntry.fromJson)
              .toList(),
      focusedSessionId: _asStrOrNull(json['focused_session_id']),
      supportsMultiSession: _asBool(json['supports_multi_session']),
      relays: _asMapList(json['relays']).map(RelayNode.fromJson).toList(),
      rooms: _asMapList(json['rooms']).map(RoomProfile.fromJson).toList(),
      activeRoomId: _asStrOrNull(json['active_room_id']),
      portForwards:
          _asMapList(json['port_forwards'])
              .map(PortForwardRule.fromJson)
              .toList(),
      broadcastRelay: broadcastMap != null
          ? BroadcastRelayStatus.fromJson(broadcastMap)
          : const BroadcastRelayStatus(),
      civ6: civ6Map != null
          ? Civ6AdapterState.fromJson(civ6Map)
          : const Civ6AdapterState(),
      adapters:
          _asMapList(json['adapters'])
              .map(AdapterSummary.fromJson)
              .toList(),
      diagnostics: diagnosticsMap != null
          ? DiagnosticReport.fromJson(diagnosticsMap)
          : const DiagnosticReport(),
      autoStart: autoStartMap != null
          ? AutoStartStatus.fromJson(autoStartMap)
          : const AutoStartStatus(),
      serviceStatus: serviceStatusMap != null
          ? WindowsServiceStatus.fromJson(serviceStatusMap)
          : const WindowsServiceStatus(),
      settings: settingsMap != null
          ? UserSettings.fromJson(settingsMap)
          : const UserSettings(),
      updateInfo:
          updateInfoMap != null ? UpdateInfo.fromJson(updateInfoMap) : null,
      recentLogs: _asMapList(json['recent_logs'])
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
      format: _asStr(json['format'], 'lanlink-backup-v1'),
      filename: _asStr(json['filename'], 'LanLink-backup.llbak'),
      blob: _asStr(json['blob']),
      roomsCount: _asInt(json['rooms_count']),
      customRelaysCount: _asInt(json['custom_relays_count']),
      portForwardsCount: _asInt(json['port_forwards_count']),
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
      mode: _asStr(json['mode'], 'merge'),
      importedRooms: _asInt(json['imported_rooms']),
      skippedRooms: _asInt(json['skipped_rooms']),
      importedRelays: _asInt(json['imported_relays']),
      importedForwards: _asInt(json['imported_forwards']),
      settingsApplied: _asBool(json['settings_applied']),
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
