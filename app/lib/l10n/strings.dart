/// Lightweight bilingual localization helper (Chinese & English).
class S {
  const S(this.lang);

  final String lang;
  bool get isZh => lang != 'en';

  String t(String zh, String en) => isZh ? zh : en;

  String get appTitle => 'LanLink';
  String get appSubtitle =>
      t('通用局域网游戏联机工具 · EasyTier', 'Universal LAN Gaming · EasyTier');

  // Navigation destinations
  String get navLobby => t('联机大厅', 'Lobby');
  String get navGames => t('游戏增强', 'Games');
  String get navRelays => t('中继节点', 'Relays');
  String get navSettings => t('诊断与设置', 'Settings');

  // Connection status
  String get statusDisconnected => t('未连接房间', 'Disconnected');
  String get statusStarting => t('正在建立加密通道...', 'Connecting...');
  String get statusConnected => t('局域网已就绪', 'LAN Ready');
  String get statusError => t('连接异常', 'Connection Error');

  // Modes
  String get modeTun => t('虚拟局域网 (TUN)', 'Virtual LAN (TUN)');
  String get modeTunDesc => t(
        '分配虚拟内网 IP，通吃 95% 局域网游戏（需管理员权限）',
        'Assigns virtual LAN IP, works with ~95% of LAN games (Admin required)',
      );
  String get modeNoTun => t('免权限端口隧道', 'Driver-free Tunnel');
  String get modeNoTunDesc => t(
        '无需管理员与虚拟网卡，按游戏端口映射到本机',
        'No admin or virtual driver needed; forwards game ports to localhost',
      );
}
