package com.lanlink.app

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.drawable.Icon
import android.net.VpnService
import android.net.wifi.WifiManager
import android.os.Build
import android.os.ParcelFileDescriptor
import android.util.Log
import kotlin.concurrent.thread

class LanLinkVpnService : VpnService() {
    companion object {
        private const val TAG = "LanLinkVpnService"
        private const val CHANNEL_ID = "lanlink_vpn_channel"
        private const val NOTIF_ID = 17890

        const val ACTION_START = "com.lanlink.app.action.START_VPN"
        const val ACTION_STOP = "com.lanlink.app.action.STOP_VPN"
        const val ACTION_UPDATE_NOTIFICATION = "com.lanlink.app.action.UPDATE_NOTIFICATION"
        const val ACTION_DISCONNECT_NOTIFICATION = "com.lanlink.app.action.DISCONNECT_NOTIFICATION"

        const val EXTRA_VIRTUAL_IP = "virtual_ip"
        const val EXTRA_ROOM_NAME = "room_name"
        const val EXTRA_SUBTITLE = "subtitle"
        const val EXTRA_IS_TUN = "is_tun"
    }

    @Volatile
    private var vpnInterface: ParcelFileDescriptor? = null

    @Volatile
    private var multicastLock: WifiManager.MulticastLock? = null

    override fun onCreate() {
        super.onCreate()
        ensureNotificationChannel()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val action = intent?.action ?: ACTION_START
        when (action) {
            ACTION_STOP -> {
                teardown(notifyCore = false, eventName = null)
                stopSelf()
                return START_NOT_STICKY
            }
            ACTION_DISCONNECT_NOTIFICATION -> {
                thread(name = "lanlink-vpn-stop") {
                    teardown(notifyCore = true, eventName = "vpn_stopped")
                    stopSelf()
                }
                return START_NOT_STICKY
            }
            ACTION_UPDATE_NOTIFICATION -> {
                val virtualIp = intent?.getStringExtra(EXTRA_VIRTUAL_IP)?.trim().orEmpty()
                val roomName = intent?.getStringExtra(EXTRA_ROOM_NAME)?.trim().orEmpty()
                val subtitle = intent?.getStringExtra(EXTRA_SUBTITLE)?.trim().orEmpty()
                val isTun = intent?.getBooleanExtra(EXTRA_IS_TUN, true) ?: true
                val notif = buildNotification(roomName, virtualIp, subtitle, isTun)
                val nm = getSystemService(NotificationManager::class.java)
                nm?.notify(NOTIF_ID, notif)
                return START_STICKY
            }
        }

        val virtualIp = intent?.getStringExtra(EXTRA_VIRTUAL_IP)?.trim().orEmpty()
        val roomName = intent?.getStringExtra(EXTRA_ROOM_NAME)?.trim().orEmpty()
        val subtitle = intent?.getStringExtra(EXTRA_SUBTITLE)?.trim().orEmpty()
        val isTun = intent?.getBooleanExtra(EXTRA_IS_TUN, true) ?: true

        val notif = buildNotification(roomName, virtualIp, subtitle, isTun)
        startAsForeground(notif)

        thread(name = "lanlink-vpn-setup") {
            acquireMulticastLock()
            if (isTun) {
                val ok = establishTunAndBind(virtualIp, roomName)
                if (!ok) {
                    MainActivity.emitAndroidEvent("vpn_failed")
                    teardown(notifyCore = true, eventName = null)
                    stopSelf()
                }
            } else {
                // No-TUN keep-alive foreground mode: close any previous TUN fd cleanly.
                closeTunInterface()
            }
        }

        return START_STICKY
    }

    override fun onRevoke() {
        Log.i(TAG, "Android revoked VPN permission")
        thread(name = "lanlink-vpn-revoke") {
            teardown(notifyCore = true, eventName = "vpn_revoked")
            stopSelf()
        }
        super.onRevoke()
    }

    override fun onDestroy() {
        closeTunInterface()
        releaseMulticastLock()
        super.onDestroy()
    }

    private fun startAsForeground(notification: Notification) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startForeground(
                NOTIF_ID,
                notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE
            )
        } else {
            startForeground(NOTIF_ID, notification)
        }
    }

    private fun establishTunAndBind(virtualIp: String, roomName: String): Boolean {
        val cleanIp = virtualIp.substringBefore('/').trim()
        val octets = cleanIp.split('.')
        if (octets.size != 4 || octets.any { it.toIntOrNull() !in 0..255 }) {
            Log.e(TAG, "Invalid virtual IP for TUN: $virtualIp")
            return false
        }
        val subnet = "${octets[0]}.${octets[1]}.${octets[2]}.0"

        closeTunInterface()

        return try {
            val sessionLabel = if (roomName.isNotEmpty()) "LanLink · $roomName" else "LanLink"
            val builder = Builder()
                .setSession(sessionLabel)
                .addAddress(cleanIp, 24)
                .addRoute(subnet, 24)
                .setMtu(1380)

            // Exclude LanLink itself so EasyTier's external P2P/relay sockets never loop into TUN.
            try {
                builder.addDisallowedApplication(packageName)
            } catch (e: Exception) {
                Log.w(TAG, "addDisallowedApplication skipped: ${e.message}")
            }

            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                builder.setMetered(false)
            }

            val pfd = builder.establish()
            if (pfd == null) {
                Log.e(TAG, "VpnService.Builder.establish() returned null (VPN permission missing?)")
                return false
            }
            vpnInterface = pfd
            val fd = pfd.fd

            LanLinkCoreJni.ensureLoaded()
            // Retry briefly in case EasyTier's virtual NIC task is still spinning up.
            var rc = -1
            for (attempt in 0 until 10) {
                rc = LanLinkCoreJni.setTunFd(fd)
                if (rc == 0) break
                Thread.sleep(150)
            }
            if (rc != 0) {
                Log.e(TAG, "LanLinkCoreJni.setTunFd($fd) failed with rc=$rc")
                closeTunInterface()
                return false
            }
            Log.i(TAG, "LanLink TUN established: ip=$cleanIp/24 route=$subnet/24 fd=$fd")
            true
        } catch (t: Throwable) {
            Log.e(TAG, "Failed to establish LanLink TUN interface", t)
            closeTunInterface()
            false
        }
    }

    private fun teardown(notifyCore: Boolean, eventName: String?) {
        if (notifyCore) {
            try {
                if (LanLinkCoreJni.ensureLoaded()) {
                    LanLinkCoreJni.stopSession()
                }
            } catch (t: Throwable) {
                Log.w(TAG, "stopSession JNI warning: ${t.message}")
            }
            try {
                Thread.sleep(180)
            } catch (_: InterruptedException) {
            }
        }
        closeTunInterface()
        releaseMulticastLock()
        if (eventName != null) {
            MainActivity.emitAndroidEvent(eventName)
        }
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
                stopForeground(STOP_FOREGROUND_REMOVE)
            } else {
                @Suppress("DEPRECATION")
                stopForeground(true)
            }
        } catch (_: Throwable) {
        }
    }

    @Synchronized
    private fun closeTunInterface() {
        try {
            vpnInterface?.close()
        } catch (_: Throwable) {
        }
        vpnInterface = null
    }

    @Synchronized
    private fun acquireMulticastLock() {
        if (multicastLock?.isHeld == true) return
        try {
            val wifi = applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager
            val lock = wifi?.createMulticastLock("LanLinkMulticast")
            lock?.setReferenceCounted(false)
            lock?.acquire()
            multicastLock = lock
        } catch (t: Throwable) {
            Log.w(TAG, "MulticastLock unavailable: ${t.message}")
        }
    }

    @Synchronized
    private fun releaseMulticastLock() {
        try {
            if (multicastLock?.isHeld == true) {
                multicastLock?.release()
            }
        } catch (_: Throwable) {
        }
        multicastLock = null
    }

    private fun ensureNotificationChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val nm = getSystemService(NotificationManager::class.java) ?: return
            val channel = NotificationChannel(
                CHANNEL_ID,
                "LanLink 虚拟局域网",
                NotificationManager.IMPORTANCE_LOW
            ).apply {
                description = "保持局域网联机在后台稳定运行"
                setShowBadge(false)
            }
            nm.createNotificationChannel(channel)
        }
    }

    private fun buildNotification(
        roomName: String,
        virtualIp: String,
        subtitle: String,
        isTun: Boolean,
    ): Notification {
        val openIntent = Intent(this, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
        }
        val piFlags = PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        val contentPi = PendingIntent.getActivity(this, 0, openIntent, piFlags)

        val stopIntent = Intent(this, LanLinkVpnService::class.java).apply {
            action = ACTION_DISCONNECT_NOTIFICATION
        }
        val stopPi = PendingIntent.getService(this, 1, stopIntent, piFlags)

        val modeLabel = if (isTun) "TUN 虚拟局域网" else "免 VPN 模式"
        val title = if (roomName.isNotEmpty()) "LanLink · $roomName" else "LanLink 联机运行中"
        val text = when {
            subtitle.isNotEmpty() -> subtitle
            virtualIp.isNotEmpty() -> "$modeLabel · $virtualIp"
            else -> modeLabel
        }

        val builder = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            Notification.Builder(this, CHANNEL_ID)
        } else {
            @Suppress("DEPRECATION")
            Notification.Builder(this)
        }

        val disconnectAction = Notification.Action.Builder(
            null as Icon?,
            "断开联机",
            stopPi
        ).build()

        return builder
            .setSmallIcon(R.drawable.ic_stat_lanlink)
            .setContentTitle(title)
            .setContentText(text)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setContentIntent(contentPi)
            .addAction(disconnectAction)
            .build()
    }
}
