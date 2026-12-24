package com.lanlink.app

import android.Manifest
import android.app.Activity
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.Uri
import android.net.VpnService
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.EventChannel
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread

class MainActivity : FlutterActivity() {
    companion object {
        private const val METHOD_CHANNEL = "com.lanlink.app/android"
        private const val EVENT_CHANNEL = "com.lanlink.app/android_events"
        private const val REQ_VPN_PREPARE = 17891
        private const val REQ_POST_NOTIFICATIONS = 17892
        private const val POKE_CHANNEL_ID = "lanlink_poke_channel"
        private const val POKE_NOTIF_BASE_ID = 17910
        private val pokeNotifSeq = AtomicInteger(0)

        private val mainHandler = Handler(Looper.getMainLooper())

        @Volatile
        private var eventSink: EventChannel.EventSink? = null

        fun emitAndroidEvent(event: String) {
            mainHandler.post {
                try {
                    eventSink?.success(event)
                } catch (_: Throwable) {
                }
            }
        }
    }

    private var pendingVpnResult: MethodChannel.Result? = null
    private var pendingVpnNeedsPrepareAfterNotif: Boolean = false
    private var pendingVpnTimeoutRunnable: Runnable? = null
    private var localEventSink: EventChannel.EventSink? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Seamless edge-to-edge transparent system bars so status bar matches Flutter surface.
        @Suppress("DEPRECATION")
        window.statusBarColor = Color.TRANSPARENT
        @Suppress("DEPRECATION")
        window.navigationBarColor = Color.TRANSPARENT
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            window.isStatusBarContrastEnforced = false
            window.isNavigationBarContrastEnforced = false
        }
    }

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)

        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, METHOD_CHANNEL)
            .setMethodCallHandler { call, result -> handleMethodCall(call, result) }

        EventChannel(flutterEngine.dartExecutor.binaryMessenger, EVENT_CHANNEL)
            .setStreamHandler(object : EventChannel.StreamHandler {
                override fun onListen(arguments: Any?, events: EventChannel.EventSink?) {
                    localEventSink = events
                    eventSink = events
                }

                override fun onCancel(arguments: Any?) {
                    if (eventSink === localEventSink) {
                        eventSink = null
                    }
                    localEventSink = null
                }
            })
    }

    private fun handleMethodCall(call: MethodCall, result: MethodChannel.Result) {
        when (call.method) {
            "startCore" -> {
                val authToken = call.argument<String>("authToken") ?: ""
                val port = call.argument<Int>("port") ?: 17890
                val dataDir = filesDir.absolutePath
                thread(name = "lanlink-jni-start") {
                    try {
                        val loaded = LanLinkCoreJni.ensureLoaded()
                        if (!loaded) {
                            mainHandler.post {
                                try {
                                    result.success(
                                        mapOf(
                                            "ok" to false,
                                            "error" to "无法加载 liblanlink_core.so 原生库"
                                        )
                                    )
                                } catch (_: Throwable) {
                                    // FlutterEngine may have been destroyed before callback ran.
                                }
                            }
                            return@thread
                        }
                        val rc = LanLinkCoreJni.startCore(dataDir, authToken, port)
                        mainHandler.post {
                            try {
                                result.success(
                                    mapOf(
                                        "ok" to (rc == 0),
                                        "code" to rc,
                                        "dataDir" to dataDir
                                    )
                                )
                            } catch (_: Throwable) {
                                // FlutterEngine may have been destroyed before callback ran.
                            }
                        }
                    } catch (t: Throwable) {
                        mainHandler.post {
                            try {
                                result.success(
                                    mapOf(
                                        "ok" to false,
                                        "error" to (t.message ?: "startCore failed")
                                    )
                                )
                            } catch (_: Throwable) {
                            }
                        }
                    }
                }
            }

            "prepareVpn" -> {
                val prepareIntent = VpnService.prepare(this)
                if (prepareIntent == null) {
                    result.success(true)
                    // VPN consent already granted: safe to prompt notification permission now
                    // without stacking it on top of a VPN authorization dialog.
                    requestNotificationPermissionIfNeeded()
                } else if (pendingVpnResult != null) {
                    // Avoid clobbering an already-open system VPN consent dialog and stranding its Future.
                    result.success(false)
                } else {
                    pendingVpnResult = result
                    armPendingVpnWatchdog()
                    // On Android 13+, request POST_NOTIFICATIONS FIRST and only launch the system
                    // VPN consent activity in onRequestPermissionsResult — never show two dialogs at once.
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
                        checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
                    ) {
                        pendingVpnNeedsPrepareAfterNotif = true
                        try {
                            requestPermissions(
                                arrayOf(Manifest.permission.POST_NOTIFICATIONS),
                                REQ_POST_NOTIFICATIONS
                            )
                        } catch (_: Throwable) {
                            launchPendingVpnConsent()
                        }
                    } else {
                        launchPendingVpnConsent()
                    }
                }
            }

            "startVpn" -> {
                val virtualIp = call.argument<String>("virtualIp") ?: ""
                val roomName = call.argument<String>("roomName") ?: ""
                val subtitle = call.argument<String>("subtitle") ?: ""
                val isTun = call.argument<Boolean>("isTun") ?: true
                val acceptRoutesRaw = call.argument<List<*>>("acceptRoutes") ?: emptyList<Any>()
                val acceptRoutes = ArrayList(acceptRoutesRaw.mapNotNull { it as? String })
                val mtu = call.argument<Int>("mtu") ?: 0
                val engineGeneration = (call.argument<Number>("engineGeneration")?.toLong()) ?: 0L
                if (isTun && VpnService.prepare(this) != null) {
                    result.success(false)
                    return
                }
                val intent = Intent(this, LanLinkVpnService::class.java).apply {
                    action = LanLinkVpnService.ACTION_START
                    putExtra(LanLinkVpnService.EXTRA_VIRTUAL_IP, virtualIp)
                    putExtra(LanLinkVpnService.EXTRA_ROOM_NAME, roomName)
                    putExtra(LanLinkVpnService.EXTRA_SUBTITLE, subtitle)
                    putExtra(LanLinkVpnService.EXTRA_IS_TUN, isTun)
                    putExtra(LanLinkVpnService.EXTRA_MTU, mtu)
                    putExtra(LanLinkVpnService.EXTRA_ENGINE_GENERATION, engineGeneration)
                    putStringArrayListExtra(LanLinkVpnService.EXTRA_ACCEPT_ROUTES, acceptRoutes)
                }
                try {
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                        startForegroundService(intent)
                    } else {
                        startService(intent)
                    }
                    result.success(true)
                } catch (e: Exception) {
                    result.success(false)
                }
            }

            "updateVpnNotification" -> {
                val virtualIp = call.argument<String>("virtualIp") ?: ""
                val roomName = call.argument<String>("roomName") ?: ""
                val subtitle = call.argument<String>("subtitle") ?: ""
                val isTun = call.argument<Boolean>("isTun") ?: true
                val ok = LanLinkVpnService.updateNotificationIfRunning(
                    roomName = roomName,
                    virtualIp = virtualIp,
                    subtitle = subtitle,
                    isTun = isTun,
                )
                result.success(ok)
            }

            "stopVpn" -> {
                if (!LanLinkVpnService.requestStopIfRunning()) {
                    val intent = Intent(this, LanLinkVpnService::class.java).apply {
                        action = LanLinkVpnService.ACTION_STOP
                    }
                    try {
                        stopService(intent)
                    } catch (_: Exception) {
                    }
                }
                result.success(true)
            }

            "openUrl" -> {
                val url = call.argument<String>("url")?.trim().orEmpty()
                val uri = try {
                    Uri.parse(url)
                } catch (_: Exception) {
                    null
                }
                if (uri == null ||
                    !uri.scheme.equals("https", ignoreCase = true) ||
                    uri.host.isNullOrBlank() ||
                    uri.userInfo != null
                ) {
                    result.success(false)
                    return
                }
                try {
                    val intent = Intent(Intent.ACTION_VIEW, uri).apply {
                        addCategory(Intent.CATEGORY_BROWSABLE)
                        addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    }
                    startActivity(intent)
                    result.success(true)
                } catch (_: Exception) {
                    result.success(false)
                }
            }

            "shareText" -> {
                val text = call.argument<String>("text").orEmpty()
                val subject = call.argument<String>("subject") ?: "LanLink 诊断报告"
                try {
                    val shareIntent = Intent(Intent.ACTION_SEND).apply {
                        type = "text/plain"
                        putExtra(Intent.EXTRA_SUBJECT, subject)
                        putExtra(Intent.EXTRA_TEXT, text)
                    }
                    startActivity(Intent.createChooser(shareIntent, subject))
                    result.success(true)
                } catch (_: Exception) {
                    result.success(false)
                }
            }

            "getDeviceModel" -> {
                val brand = Build.MANUFACTURER?.trim().orEmpty()
                val model = Build.MODEL?.trim().orEmpty()
                val combined = when {
                    model.isEmpty() -> "Android"
                    brand.isNotEmpty() && !model.startsWith(brand, ignoreCase = true) -> "$brand $model"
                    else -> model
                }
                result.success(combined.take(28))
            }

            "showPokeNotification" -> {
                val title = call.argument<String>("title")?.trim().orEmpty().take(64)
                val body = call.argument<String>("body")?.trim().orEmpty().take(200)
                result.success(showPokeNotificationNative(title, body))
            }

            "hasExternalVpn" -> {
                result.success(detectExternalVpnActive())
            }

            else -> result.notImplemented()
        }
    }

    private fun armPendingVpnWatchdog() {
        cancelPendingVpnWatchdog()
        val watchdog = Runnable {
            pendingVpnTimeoutRunnable = null
            completePendingVpnResult(false)
        }
        pendingVpnTimeoutRunnable = watchdog
        mainHandler.postDelayed(watchdog, 35_000L)
    }

    private fun cancelPendingVpnWatchdog() {
        val watchdog = pendingVpnTimeoutRunnable ?: return
        pendingVpnTimeoutRunnable = null
        mainHandler.removeCallbacks(watchdog)
    }

    private fun completePendingVpnResult(value: Boolean) {
        pendingVpnNeedsPrepareAfterNotif = false
        cancelPendingVpnWatchdog()
        val pending = pendingVpnResult ?: return
        pendingVpnResult = null
        try {
            pending.success(value)
        } catch (_: Throwable) {
        }
    }

    private fun launchPendingVpnConsent() {
        pendingVpnNeedsPrepareAfterNotif = false
        if (pendingVpnResult == null) return
        val prepareIntent = VpnService.prepare(this)
        if (prepareIntent == null) {
            completePendingVpnResult(true)
            return
        }
        try {
            @Suppress("DEPRECATION")
            startActivityForResult(prepareIntent, REQ_VPN_PREPARE)
        } catch (_: Throwable) {
            completePendingVpnResult(false)
        }
    }

    override fun onRequestPermissionsResult(
        requestCode: Int,
        permissions: Array<out String>,
        grantResults: IntArray,
    ) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == REQ_POST_NOTIFICATIONS && pendingVpnNeedsPrepareAfterNotif) {
            launchPendingVpnConsent()
        }
    }

    private fun requestNotificationPermissionIfNeeded() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            if (checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
                requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), REQ_POST_NOTIFICATIONS)
            }
        }
    }

    private fun showPokeNotificationNative(title: String, body: String): Boolean {
        if (title.isEmpty() && body.isEmpty()) return false
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) {
            return false
        }
        return try {
            val nm = getSystemService(NotificationManager::class.java) ?: return false
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                val ch = NotificationChannel(
                    POKE_CHANNEL_ID,
                    "房间互动提醒",
                    NotificationManager.IMPORTANCE_HIGH
                ).apply {
                    description = "房间成员互动通知提醒"
                    enableVibration(true)
                }
                nm.createNotificationChannel(ch)
            }
            val launchIntent = Intent(this, MainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            }
            val piFlags = PendingIntent.FLAG_UPDATE_CURRENT or
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) PendingIntent.FLAG_IMMUTABLE else 0
            val contentIntent = PendingIntent.getActivity(this, 17901, launchIntent, piFlags)

            val builder = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                Notification.Builder(this, POKE_CHANNEL_ID)
            } else {
                @Suppress("DEPRECATION")
                Notification.Builder(this)
            }
            builder
                .setSmallIcon(R.drawable.ic_stat_lanlink)
                .setContentTitle(if (title.isNotEmpty()) title else "LanLink")
                .setContentText(body)
                .setAutoCancel(true)
                .setContentIntent(contentIntent)
                .setCategory(Notification.CATEGORY_MESSAGE)
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) {
                @Suppress("DEPRECATION")
                builder.setPriority(Notification.PRIORITY_HIGH)
            }
            val slot = Math.floorMod(pokeNotifSeq.getAndIncrement(), 8)
            nm.notify(POKE_NOTIF_BASE_ID + slot, builder.build())
            true
        } catch (_: Throwable) {
            false
        }
    }

    private fun detectExternalVpnActive(): Boolean {
        if (LanLinkVpnService.isTunActive()) {
            return false
        }
        return try {
            val cm = getSystemService(ConnectivityManager::class.java) ?: return false
            @Suppress("DEPRECATION")
            val networks = cm.allNetworks
            for (net in networks) {
                val caps = cm.getNetworkCapabilities(net) ?: continue
                if (caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) {
                    return true
                }
            }
            false
        } catch (_: Throwable) {
            false
        }
    }

    override fun cleanUpFlutterEngine(flutterEngine: FlutterEngine) {
        completePendingVpnResult(false)
        if (eventSink === localEventSink) {
            eventSink = null
        }
        localEventSink = null
        super.cleanUpFlutterEngine(flutterEngine)
    }

    override fun onDestroy() {
        completePendingVpnResult(false)
        super.onDestroy()
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        if (requestCode == REQ_VPN_PREPARE) {
            pendingVpnNeedsPrepareAfterNotif = false
            cancelPendingVpnWatchdog()
            val pending = pendingVpnResult
            pendingVpnResult = null
            try {
                pending?.success(resultCode == Activity.RESULT_OK)
            } catch (_: Throwable) {
            }
            return
        }
        @Suppress("DEPRECATION")
        super.onActivityResult(requestCode, resultCode, data)
    }
}
