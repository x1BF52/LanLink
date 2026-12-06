/// Lightweight bilingual localization helper (Chinese & English).
class S {
  const S(this.lang);

  final String lang;
  bool get isZh => lang != 'en';

  String t(String zh, String en) => isZh ? zh : en;

  String get appTitle => 'LanLink';
  String get appSubtitle =>
      t('通用局域网互联与联机工具 · EasyTier', 'Universal LAN & Multiplayer · EasyTier');

  // Streamlined navigation destinations (+ dynamic live Room tab when connected)
  String get navConnect => t('联机', 'Connect');
  String get navLiveRoom => t('房间', 'Room');
  String get navGames => t('应用', 'Apps');
  String get navRelays => t('节点', 'Nodes');
  String get navSettings => t('设置', 'Settings');

  // Connection status
  String get statusDisconnected => t('未连接', 'Disconnected');
  String get statusStarting => t('正在握手...', 'Connecting...');
  String get statusConnected => t('联机已就绪', 'Connected');
  String get statusError => t('连接异常', 'Error');

  // Modes
  String get modeTun => t('虚拟局域网 (TUN)', 'Virtual LAN (TUN)');
  String get modeTunShort => t('TUN 虚拟网卡', 'TUN Virtual LAN');
  String get modeNoTun => t('免权限端口隧道', 'Driver-free Tunnel');
  String get modeNoTunShort => t('免权限隧道', 'No-TUN Tunnel');
}
