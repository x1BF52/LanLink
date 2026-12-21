package com.lanlink.app

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.drawable.Icon
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.VpnService
import android.net.wifi.WifiManager
import android.os.Build
import android.os.ParcelFileDescriptor
import android.util.Log
import java.net.Inet4Address
import java.net.NetworkInterface
import java.util.concurrent.Executors
import java.util.concurrent.RejectedExecutionException
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong

class LanLinkVpnService : VpnService() {
    companion object {
        private const val TAG = "LanLinkVpnService"
        private const val CHANNEL_ID = "lanlink_vpn_channel"
        private const val NOTIF_ID = 17890

        const val ACTION_START = "com.lanlink.app.action.START_VPN"
        const val ACTION_STOP = "com.lanlink.app.action.STOP_VPN"
        const val ACTION_DISCONNECT_NOTIFICATION = "com.lanlink.app.action.DISCONNECT_NOTIFICATION"

        const val EXTRA_VIRTUAL_IP = "virtual_ip"
        const val EXTRA_ROOM_NAME = "room_name"
        const val EXTRA_SUBTITLE = "subtitle"
        const val EXTRA_IS_TUN = "is_tun"
        const val EXTRA_ACCEPT_ROUTES = "accept_routes"
        const val EXTRA_MTU = "mtu"
        const val EXTRA_ENGINE_GENERATION = "engine_generation"

        /// Monotonic highest EasyTier engine generation observed across Service instance lifetimes.
        private val latestEngineGen = AtomicLong(0L)

        private fun recordLatestEngineGen(gen: Long) {
            if (gen <= 0L) return
            while (true) {
                val cur = latestEngineGen.get()
                if (gen <= cur) return
                if (latestEngineGen.compareAndSet(cur, gen)) return
            }
        }

        @Volatile
        private var activeInstance: LanLinkVpnService? = null

        @Volatile
        private var foregroundActive: Boolean = false

        fun isServiceActive(): Boolean = activeInstance != null && foregroundActive

        fun isInstancePresent(): Boolean = activeInstance != null

        fun isTunActive(): Boolean = activeInstance?.vpnInterface != null

        /// Safe in-process notification refresh: never calls `startService` when app is backgrounded
        /// (avoids Android 12+ `BackgroundServiceStartNotAllowedException`).
        fun updateNotificationIfRunning(
            roomName: String,
            virtualIp: String,
            subtitle: String,
            isTun: Boolean,
        ): Boolean {
            val svc = activeInstance ?: return false
            if (!foregroundActive) return false
            return try {
                val notif = svc.buildNotification(roomName, virtualIp, subtitle, isTun)
                val nm = svc.getSystemService(NotificationManager::class.java)
                nm?.notify(NOTIF_ID, notif)
                true
            } catch (t: Throwable) {
                Log.w(TAG, "updateNotificationIfRunning skipped: ${t.message}")
                false
            }
        }

        /// Safe in-process stop request (falls back silently if service is not running or shutting down).
        fun requestStopIfRunning(): Boolean {
            val svc = activeInstance ?: return false
            return svc.enqueueStop(notifyCore = false, eventName = null)
        }
    }

    private val vpnExecutor = Executors.newSingleThreadExecutor { r ->
        Thread(r, "lanlink-vpn-worker").apply { isDaemon = true }
    }
    private val sessionGen = AtomicInteger(0)
    private val activeEngineGen = AtomicLong(0L)
    private val latestStartId = AtomicInteger(-1)

    @Volatile
    private var vpnInterface: ParcelFileDescriptor? = null

    @Volatile
    private var activeTunConfigKey: String? = null

    @Volatile
    private var stopPending: Boolean = false

    // All deferred reaper state is synchronized via `teardownMutex` so `onDestroy()` can upgrade
    // an already-running reaper's `allowAfterDestroy` flag instead of losing handoff to CAS.
    private var deferredReaperActive: Boolean = false
    private var deferredReaperAllowAfterDestroy: Boolean = false
    private var deferredReaperExpectedGen: Int = 0
    private var deferredReaperExpectedEngineGen: Long = 0L

    private val teardownMutex = Any()
    private val deferredClosePfds = mutableListOf<ParcelFileDescriptor>()

    @Volatile
    private var multicastLock: WifiManager.MulticastLock? = null

    @Volatile
    private var networkCallback: ConnectivityManager.NetworkCallback? = null

    private val underlyingNetworks = java.util.concurrent.CopyOnWriteArraySet<Network>()

    @Volatile
    private var destroyed: Boolean = false

    @Volatile
    private var lastAcceptRoutes: List<String> = emptyList()

    override fun onCreate() {
        super.onCreate()
        destroyed = false
        activeInstance = this
        ensureNotificationChannel()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        // Null intent can happen only if Android tried to redeliver; satisfy FGS contract then stop.
        if (intent == null) {
            try {
                startAsForeground(buildNotification("", "", "", true))
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
                    stopForeground(STOP_FOREGROUND_REMOVE)
                } else {
                    @Suppress("DEPRECATION")
                    stopForeground(true)
                }
            } catch (_: Throwable) {
            }
            stopSelf(startId)
            return START_NOT_STICKY
        }
        latestStartId.set(startId)
        val action = intent.action ?: ACTION_START
        when (action) {
            ACTION_STOP -> {
                if (!enqueueStop(notifyCore = false, eventName = null, stopStartId = startId)) {
                    stopSelfResult(startId)
                }
                return START_NOT_STICKY
            }
            ACTION_DISCONNECT_NOTIFICATION -> {
                if (!enqueueStop(notifyCore = true, eventName = "vpn_stopped", stopStartId = startId)) {
                    stopSelfResult(startId)
                }
                return START_NOT_STICKY
            }
        }

        val virtualIp = intent.getStringExtra(EXTRA_VIRTUAL_IP)?.trim().orEmpty()
        val roomName = intent.getStringExtra(EXTRA_ROOM_NAME)?.trim().orEmpty()
        val subtitle = intent.getStringExtra(EXTRA_SUBTITLE)?.trim().orEmpty()
        val isTun = intent.getBooleanExtra(EXTRA_IS_TUN, true)
        val rawMtu = intent.getIntExtra(EXTRA_MTU, 0)
        val effectiveMtu = if (rawMtu in 1200..1420) rawMtu else 1380
        val reqEngineGen = intent.getLongExtra(EXTRA_ENGINE_GENERATION, 0L)
        if (reqEngineGen > 0L) {
            activeEngineGen.set(reqEngineGen)
            recordLatestEngineGen(reqEngineGen)
        } else {
            // Reset generation so an unversioned intent can never emit stale generation tags.
            activeEngineGen.set(0L)
        }
        val acceptRoutes = if (intent.hasExtra(EXTRA_ACCEPT_ROUTES)) {
            val list = intent.getStringArrayListExtra(EXTRA_ACCEPT_ROUTES) ?: arrayListOf()
            lastAcceptRoutes = list.toList()
            list
        } else {
            lastAcceptRoutes
        }

        val myEngineGen = activeEngineGen.get()
        val requestedTunKey = if (isTun) {
            "$myEngineGen|$virtualIp|$effectiveMtu|${acceptRoutes.sorted().joinToString(",")}"
        } else {
            null
        }
        // If FlutterEngine recreated while the exact same live TUN interface is already stably
        // running (and NO stop task is queued in `vpnExecutor`), refresh notification in place
        // instead of tearing down and rebuilding the active tunnel.
        val canReuseTunInPlace = synchronized(teardownMutex) {
            isTun && !stopPending && vpnInterface != null && activeTunConfigKey == requestedTunKey
        }
        if (canReuseTunInPlace) {
            val notif = buildNotification(roomName, virtualIp, subtitle, true)
            try {
                startAsForeground(notif)
                foregroundActive = true
            } catch (t: Throwable) {
                Log.w(TAG, "refresh foreground skipped: ${t.message}")
            }
            return START_NOT_STICKY
        }

        // Increment generation BEFORE entering foreground so any queued stop task from an earlier
        // session cannot pass the generation guard and revoke the newly started foreground state.
        val myGen = synchronized(teardownMutex) {
            stopPending = false
            sessionGen.incrementAndGet()
        }
        val notif = buildNotification(roomName, virtualIp, subtitle, isTun)
        try {
            startAsForeground(notif)
            foregroundActive = true
        } catch (t: Throwable) {
            Log.e(TAG, "startForeground failed: ${t.message}", t)
            foregroundActive = false
            emitGenEvent("vpn_failed", myEngineGen)
            stopSelf(startId)
            return START_NOT_STICKY
        }

        try {
            vpnExecutor.execute {
                if (sessionGen.get() != myGen) return@execute
                acquireMulticastLock(myGen)
                if (isTun) {
                    val ok = establishTunAndBind(
                        virtualIp,
                        roomName,
                        acceptRoutes,
                        effectiveMtu,
                        myGen,
                    )
                    if (ok && sessionGen.get() == myGen) {
                        activeTunConfigKey = requestedTunKey
                    } else if (!ok && sessionGen.get() == myGen) {
                        activeTunConfigKey = null
                        emitGenEvent("vpn_failed", myEngineGen)
                        teardownLocked(
                            notifyCore = true,
                            eventName = null,
                            expectedGen = myGen,
                            expectedEngineGen = myEngineGen,
                        )
                        stopSelfResult(startId)
                    }
                } else {
                    // No-TUN keep-alive foreground mode: close any previous TUN fd cleanly.
                    activeTunConfigKey = null
                    closeTunInterface()
                }
            }
        } catch (e: RejectedExecutionException) {
            Log.w(TAG, "vpnExecutor rejected start task: ${e.message}")
            foregroundActive = false
            emitGenEvent("vpn_failed", myEngineGen)
            stopSelfResult(startId)
        }

        return START_NOT_STICKY
    }

    private fun enqueueStop(
        notifyCore: Boolean,
        eventName: String?,
        stopStartId: Int? = null,
    ): Boolean {
        val myGen = synchronized(teardownMutex) {
            stopPending = true
            sessionGen.incrementAndGet()
        }
        val myEngineGen = activeEngineGen.get()
        val targetStartId = stopStartId ?: latestStartId.get()
        return try {
            vpnExecutor.execute {
                // If a newer ACTION_START arrived before this stop ran, abort stop so we never kill the new session!
                if (sessionGen.get() != myGen) return@execute
                teardownLocked(
                    notifyCore = notifyCore,
                    eventName = eventName,
                    expectedGen = myGen,
                    expectedEngineGen = myEngineGen,
                )
                synchronized(teardownMutex) {
                    if (sessionGen.get() == myGen) {
                        stopPending = false
                    }
                }
                if (targetStartId > 0) {
                    stopSelfResult(targetStartId)
                } else {
                    stopSelf()
                }
            }
            true
        } catch (_: RejectedExecutionException) {
            false
        }
    }

    override fun onRevoke() {
        Log.i(TAG, "Android revoked VPN permission")
        // Do NOT call super.onRevoke() immediately because AOSP's default implementation calls
        // stopSelf() synchronously -> onDestroy() -> vpnExecutor.shutdownNow(), which would drop
        // the queued stopSession() JNI teardown and close the TUN fd under a still-running EasyTier.
        if (!enqueueStop(notifyCore = true, eventName = "vpn_revoked")) {
            val fallbackGen = sessionGen.get()
            val fallbackEngineGen = activeEngineGen.get()
            Thread({
                teardownLocked(
                    notifyCore = true,
                    eventName = "vpn_revoked",
                    expectedGen = fallbackGen,
                    expectedEngineGen = fallbackEngineGen,
                )
                stopSelf()
            }, "lanlink-vpn-revoke-fallback").start()
        }
    }

    override fun onDestroy() {
        val wasActive = foregroundActive || vpnInterface != null
        destroyed = true
        sessionGen.incrementAndGet()
        foregroundActive = false
        vpnExecutor.shutdownNow()
        val expectedGen = sessionGen.get()
        val expectedEngineGen = activeEngineGen.get()
        if (wasActive) {
            emitGenEvent("vpn_stopped", expectedEngineGen)
        }
        // Detach TUN fd and perform generational JNI stop + fd close entirely off the main thread
        // (serialized via teardownMutex) so an in-flight worker JNI stop can never ANR onDestroy().
        Thread({
            val (fdToClose, hasDeferred) = synchronized(teardownMutex) {
                val cur = vpnInterface
                vpnInterface = null
                activeTunConfigKey = null
                cur to deferredClosePfds.isNotEmpty()
            }
            if (fdToClose != null || hasDeferred) {
                stopSessionAndClosePfd(fdToClose, "onDestroy", expectedGen, expectedEngineGen)
            }
        }, "lanlink-vpn-destroy").start()
        releaseMulticastLock()
        unregisterUnderlyingNetworkCallback()
        if (activeInstance === this) {
            activeInstance = null
        }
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

    private fun isAllowedPrivateIpv4(octets: List<Int>): Boolean {
        if (octets.size != 4 || octets.any { it !in 0..255 }) return false
        val a = octets[0]
        val b = octets[1]
        return a == 10 || (a == 172 && b in 16..31) || (a == 192 && b == 168)
    }

    private fun parseAllowedPrivateCidr(raw: String): Triple<String, Int, Int>? {
        val trimmed = raw.trim()
        val normalized = if (!trimmed.contains('/')) "$trimmed/32" else trimmed
        val parts = normalized.split('/')
        if (parts.size != 2) return null
        val prefix = parts[1].toIntOrNull() ?: return null
        if (prefix !in 12..32) return null
        val octets = parts[0].split('.').mapNotNull { it.toIntOrNull() }
        if (octets.size != 4 || octets.any { it !in 0..255 }) return null
        val ipInt = (octets[0] shl 24) or (octets[1] shl 16) or (octets[2] shl 8) or octets[3]
        val mask = (-1) shl (32 - prefix)
        val netInt = ipInt and mask
        val bcastInt = netInt or mask.inv()
        val netOctets = listOf(
            (netInt ushr 24) and 0xFF,
            (netInt ushr 16) and 0xFF,
            (netInt ushr 8) and 0xFF,
            netInt and 0xFF,
        )
        val bcastOctets = listOf(
            (bcastInt ushr 24) and 0xFF,
            (bcastInt ushr 16) and 0xFF,
            (bcastInt ushr 8) and 0xFF,
            bcastInt and 0xFF,
        )
        if (!isAllowedPrivateIpv4(netOctets) || !isAllowedPrivateIpv4(bcastOctets)) return null
        if (netOctets[0] != bcastOctets[0]) return null
        return Triple("${netOctets[0]}.${netOctets[1]}.${netOctets[2]}.${netOctets[3]}", prefix, netInt)
    }

    private fun cidrsOverlap(net1: Int, p1: Int, net2: Int, p2: Int): Boolean {
        val minP = minOf(p1, p2)
        val mask = if (minP >= 32) -1 else (-1) shl (32 - minP)
        return (net1 and mask) == (net2 and mask)
    }

    private fun detectLocalPhysicalPrivateCidrs(virtualSubnet: List<Int>): List<Pair<Int, Int>> {
        val out = mutableListOf<Pair<Int, Int>>()
        val ifaces = try {
            NetworkInterface.getNetworkInterfaces()
        } catch (_: Throwable) {
            null
        } ?: return out
        while (ifaces.hasMoreElements()) {
            try {
                val iface = ifaces.nextElement()
                val name = iface.name?.lowercase() ?: continue
                if (!iface.isUp ||
                    iface.isLoopback ||
                    name.startsWith("tun") ||
                    name.startsWith("utun") ||
                    name.startsWith("rmnet") ||
                    name.startsWith("v4-rmnet") ||
                    name.startsWith("ccmni") ||
                    name.startsWith("pdp") ||
                    name.startsWith("wwan") ||
                    name.startsWith("clat")
                ) {
                    continue
                }
                for (ia in iface.interfaceAddresses) {
                    val addr = ia.address as? Inet4Address ?: continue
                    val p = ia.networkPrefixLength.toInt()
                    if (p !in 8..30) continue
                    val bytes = addr.address
                    val octets = listOf(
                        bytes[0].toInt() and 0xFF,
                        bytes[1].toInt() and 0xFF,
                        bytes[2].toInt() and 0xFF,
                        bytes[3].toInt() and 0xFF,
                    )
                    if (!isAllowedPrivateIpv4(octets)) continue
                    if (p == 24 && virtualSubnet.size >= 3 &&
                        octets[0] == virtualSubnet[0] &&
                        octets[1] == virtualSubnet[1] &&
                        octets[2] == virtualSubnet[2]
                    ) {
                        continue
                    }
                    val ipInt = (octets[0] shl 24) or (octets[1] shl 16) or (octets[2] shl 8) or octets[3]
                    val mask = (-1) shl (32 - p)
                    out.add((ipInt and mask) to p)
                }
            } catch (_: Throwable) {
                // Skip individual unreadable interfaces without aborting remaining NICs (e.g. wlan0)
            }
        }
        return out
    }

    private fun establishTunAndBind(
        virtualIp: String,
        roomName: String,
        acceptRoutes: List<String>,
        effectiveMtu: Int,
        myGen: Int,
    ): Boolean {
        val cleanIp = virtualIp.substringBefore('/').trim()
        val parsed = cleanIp.split('.').mapNotNull { it.toIntOrNull() }
        if (!isAllowedPrivateIpv4(parsed)) {
            Log.e(TAG, "Invalid or non-private virtual IP for TUN: $virtualIp")
            return false
        }
        val subnet = "${parsed[0]}.${parsed[1]}.${parsed[2]}.0"
        val localPhysicalCidrs = detectLocalPhysicalPrivateCidrs(parsed)

        // Do NOT close the previous `vpnInterface` BEFORE `builder.establish()` + `setTunFd(newFd)`!
        // Closing it early while EasyTier's tun thread is still reading/writing the old fd risks
        // reading a closed/reused fd. Swap in the new pfd first and close the old pfd only after
        // EasyTier switches to the new fd (or queue it on deferredClosePfds for teardown).
        var previousPfd: ParcelFileDescriptor? = null
        var pendingPfd: ParcelFileDescriptor? = null

        return try {
            val sessionLabel = if (roomName.isNotEmpty()) "LanLink · $roomName" else "LanLink"
            val builder = Builder()
                .setSession(sessionLabel)
                .addAddress(cleanIp, 24)
                .addRoute(subnet, 24)
                .setMtu(effectiveMtu)

            val virtualNetInt =
                ((parsed[0] and 0xFF) shl 24) or
                    ((parsed[1] and 0xFF) shl 16) or
                    ((parsed[2] and 0xFF) shl 8)
            val addedRoutes = hashSetOf("$subnet/24")
            for (rawRoute in acceptRoutes.take(16)) {
                val validated = parseAllowedPrivateCidr(rawRoute) ?: continue
                val (routeNetStr, routePrefix, routeNetInt) = validated
                if (cidrsOverlap(routeNetInt, routePrefix, virtualNetInt, 24)) {
                    Log.w(TAG, "Skipping acceptRoute $routeNetStr/$routePrefix overlapping virtual subnet $subnet/24")
                    continue
                }
                if (localPhysicalCidrs.any { (lNet, lP) -> cidrsOverlap(routeNetInt, routePrefix, lNet, lP) }) {
                    Log.w(TAG, "Skipping acceptRoute $routeNetStr/$routePrefix overlapping local Wi-Fi/LAN subnet")
                    continue
                }
                val key = "$routeNetStr/$routePrefix"
                if (addedRoutes.add(key)) {
                    builder.addRoute(routeNetStr, routePrefix)
                }
            }

            // Note: Do NOT call `addDisallowedApplication(packageName)` here!
            // Because we strictly route ONLY the single private virtual /24 subnet (`addRoute(subnet, 24)`)
            // and never hijack `0.0.0.0/0`, EasyTier's public/physical-LAN sockets already bypass TUN
            // naturally — whereas excluding `packageName` would block LanLink's own virtual-LAN port tester,
            // LAN broadcast relay, and peer poke UDP sockets from reaching `10.144.x.y` peers over TUN.

            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                builder.setMetered(false)
            }

            if (sessionGen.get() != myGen) return false

            val pfd = builder.establish()
            if (pfd == null) {
                Log.e(TAG, "VpnService.Builder.establish() returned null (VPN permission missing?)")
                return false
            }
            pendingPfd = pfd
            val fd = pfd.fd

            LanLinkCoreJni.ensureLoaded()
            // Retry briefly in case EasyTier's virtual NIC task is still spinning up.
            // Keep `pfd` unpublished until `setTunFd(fd)` succeeds inside `teardownMutex` so
            // `onDestroy()` / `closeTunInterface()` can NEVER close `fd` out from under JNI,
            // and never touch the previous live `vpnInterface` if establishing/binding fails.
            var rc = -1
            for (attempt in 0 until 10) {
                var aborted = false
                synchronized(teardownMutex) {
                    if (sessionGen.get() != myGen || destroyed) {
                        aborted = true
                    } else {
                        rc = LanLinkCoreJni.setTunFd(fd)
                        if (rc == 0) {
                            previousPfd = vpnInterface
                            vpnInterface = pfd
                            pendingPfd = null
                        }
                    }
                }
                if (aborted) {
                    try {
                        pendingPfd?.close()
                    } catch (_: Throwable) {
                    }
                    pendingPfd = null
                    return false
                }
                if (rc == 0) break
                try {
                    Thread.sleep(150)
                } catch (_: InterruptedException) {
                    try {
                        pendingPfd?.close()
                    } catch (_: Throwable) {
                    }
                    pendingPfd = null
                    return false
                }
            }
            if (rc != 0) {
                Log.e(TAG, "LanLinkCoreJni.setTunFd($fd) failed with rc=$rc")
                try {
                    pendingPfd?.close()
                } catch (_: Throwable) {
                }
                pendingPfd = null
                return false
            }
            try {
                previousPfd?.close()
            } catch (_: Throwable) {
            }
            registerUnderlyingNetworkCallback(myGen)
            Log.i(TAG, "LanLink TUN established: ip=$cleanIp/24 route=$subnet/24 fd=$fd")
            true
        } catch (t: Throwable) {
            Log.e(TAG, "Failed to establish LanLink TUN interface", t)
            try {
                pendingPfd?.close()
            } catch (_: Throwable) {
            }
            false
        }
    }

    private fun stopSessionAndClosePfd(
        pfd: ParcelFileDescriptor?,
        origin: String,
        expectedGen: Int,
        expectedEngineGen: Long,
    ) {
        // Step 1: Under short lock, check whether a newer session has already superseded us
        // without EVER holding `teardownMutex` across a blocking 2.5s JNI call (prevents
        // main-thread ANR in `onStartCommand` / `enqueueStop`).
        var callIfGen = false
        var callLegacy = false
        synchronized(teardownMutex) {
            val latest = latestEngineGen.get()
            val supersededByNewerInstance =
                (expectedEngineGen > 0L && latest > expectedEngineGen) ||
                    (expectedEngineGen <= 0L && latest > 0L)
            if (sessionGen.get() != expectedGen || supersededByNewerInstance) {
                // A newer session (on this or a recreated Service instance) has already started;
                // NEVER stop it. Close our stale fds cleanly and return.
                try {
                    pfd?.close()
                } catch (_: Throwable) {
                }
                drainDeferredPfdsLocked()
                return
            }
            if (expectedEngineGen > 0L) {
                callIfGen = true
            } else if (latest == 0L) {
                callLegacy = true
            }
        }

        // Step 2: Execute blocking JNI teardown OUTSIDE `teardownMutex`.
        var timedOut = false
        try {
            if (LanLinkCoreJni.ensureLoaded()) {
                if (callIfGen) {
                    val rc = LanLinkCoreJni.stopSessionIfGen(expectedEngineGen)
                    if (rc != 0 && rc != -1) {
                        Log.w(TAG, "stopSessionIfGen JNI returned $rc in $origin; deferring TUN fd close")
                        timedOut = true
                    }
                } else if (callLegacy) {
                    // Safe fallback only for unversioned sessions when no versioned session exists.
                    val rc = LanLinkCoreJni.stopSession()
                    if (rc != 0 && rc != -1) {
                        Log.w(TAG, "stopSession JNI returned $rc in $origin; deferring TUN fd close")
                        timedOut = true
                    }
                }
            }
        } catch (t: Throwable) {
            Log.w(TAG, "stopSession JNI warning in $origin: ${t.message}")
        }

        // Step 3: Under short lock, close `pfd` or enqueue it for deferred reaping.
        synchronized(teardownMutex) {
            if (!timedOut) {
                try {
                    pfd?.close()
                } catch (_: Throwable) {
                }
                drainDeferredPfdsLocked()
            } else {
                if (pfd != null) {
                    deferredClosePfds.add(pfd)
                }
                if (deferredClosePfds.isNotEmpty()) {
                    scheduleDeferredPfdRetry(
                        expectedGen,
                        expectedEngineGen,
                        allowRetryAfterDestroy = (origin == "onDestroy"),
                    )
                }
            }
        }
    }

    private fun drainDeferredPfdsLocked() {
        if (deferredClosePfds.isEmpty()) return
        for (stale in deferredClosePfds) {
            try {
                stale.close()
            } catch (_: Throwable) {
            }
        }
        deferredClosePfds.clear()
    }

    private fun scheduleDeferredPfdRetry(
        expectedGen: Int,
        expectedEngineGen: Long,
        allowRetryAfterDestroy: Boolean = false,
    ) {
        val shouldSpawn = synchronized(teardownMutex) {
            deferredReaperExpectedGen = expectedGen
            if (expectedEngineGen > deferredReaperExpectedEngineGen) {
                deferredReaperExpectedEngineGen = expectedEngineGen
            }
            if (allowRetryAfterDestroy) {
                deferredReaperAllowAfterDestroy = true
            }
            if (deferredReaperActive) {
                false
            } else {
                deferredReaperActive = true
                true
            }
        }
        if (!shouldSpawn) {
            return
        }
        Thread({
            try {
                // Capped exponential backoff (~2 minutes total) so a slow JNI teardown is reliably
                // reaped without stranding deferred TUN fds or closing them under a live EasyTier.
                val maxAttempts = 24
                for (attempt in 0 until maxAttempts) {
                    val delayMs = when (attempt) {
                        0 -> 2000L
                        1 -> 3000L
                        2 -> 4000L
                        else -> 5000L
                    }
                    try {
                        Thread.sleep(delayMs)
                    } catch (_: InterruptedException) {
                        return@Thread
                    }
                    var done = false
                    synchronized(teardownMutex) {
                        val targetGen = deferredReaperExpectedGen
                        val targetEngineGen = deferredReaperExpectedEngineGen
                        val allowAfterDestroy = deferredReaperAllowAfterDestroy
                        val latest = latestEngineGen.get()
                        val supersededByNewerInstance =
                            (targetEngineGen > 0L && latest > targetEngineGen) ||
                                (targetEngineGen <= 0L && latest > 0L)
                        if (deferredClosePfds.isEmpty()) {
                            done = true
                        } else if (destroyed && !allowAfterDestroy) {
                            // Keep waiting for onDestroy's teardown thread to upgrade allowAfterDestroy
                            // or drain deferred fds directly; do not strand fds by exiting early.
                            done = false
                        } else if (sessionGen.get() != targetGen || supersededByNewerInstance) {
                            // A newer session has started: NEVER call stopSession() (would kill the
                            // fresh session). Old deferred fds are no longer owned by it, so close them.
                            drainDeferredPfdsLocked()
                            done = true
                        } else {
                            try {
                                if (LanLinkCoreJni.ensureLoaded()) {
                                    val rc = if (targetEngineGen > 0L) {
                                        LanLinkCoreJni.stopSessionIfGen(targetEngineGen)
                                    } else {
                                        LanLinkCoreJni.stopSession()
                                    }
                                    if (rc == 0 || rc == -1) {
                                        drainDeferredPfdsLocked()
                                        done = true
                                    }
                                }
                            } catch (_: Throwable) {
                            }
                        }
                    }
                    if (done) return@Thread
                }
                Log.w(
                    TAG,
                    "Deferred TUN fd reaper exhausted $maxAttempts attempts; keeping fds deferred to avoid use-after-close"
                )
            } finally {
                synchronized(teardownMutex) {
                    deferredReaperActive = false
                    if (deferredClosePfds.isEmpty()) {
                        deferredReaperAllowAfterDestroy = false
                    }
                }
            }
        }, "lanlink-vpn-fd-reaper").start()
    }

    private fun emitGenEvent(baseEvent: String, engineGen: Long) {
        val payload = if (engineGen > 0L) "$baseEvent:$engineGen" else baseEvent
        MainActivity.emitAndroidEvent(payload)
    }

    private fun teardownLocked(
        notifyCore: Boolean,
        eventName: String?,
        expectedGen: Int = sessionGen.get(),
        expectedEngineGen: Long = activeEngineGen.get(),
    ) {
        val detachedPfd = synchronized(teardownMutex) {
            if (sessionGen.get() != expectedGen) return
            val cur = vpnInterface
            vpnInterface = null
            activeTunConfigKey = null
            cur
        }
        if (notifyCore) {
            stopSessionAndClosePfd(detachedPfd, "teardownLocked", expectedGen, expectedEngineGen)
        } else {
            synchronized(teardownMutex) {
                try {
                    detachedPfd?.close()
                } catch (_: Throwable) {
                }
                drainDeferredPfdsLocked()
            }
        }
        // Re-check generation AFTER the up-to-2.5s JNI stop wait: if a newer ACTION_START
        // has already promoted this Service to foreground, NEVER undo its foreground/locks/events!
        if (sessionGen.get() != expectedGen) {
            return
        }
        foregroundActive = false
        releaseMulticastLock()
        unregisterUnderlyingNetworkCallback()
        if (eventName != null) {
            emitGenEvent(eventName, expectedEngineGen)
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

    private fun orderedUnderlyingNetworks(cm: ConnectivityManager): Array<Network>? {
        if (underlyingNetworks.isEmpty()) return null
        val active = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            try {
                cm.activeNetwork
            } catch (_: Throwable) {
                null
            }
        } else {
            null
        }
        val sorted = underlyingNetworks.sortedByDescending { net ->
            val caps = try {
                cm.getNetworkCapabilities(net)
            } catch (_: Throwable) {
                null
            }
            var score = 0
            if (net == active) score += 10
            if (caps?.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) == true) score += 6
            if (caps?.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) == true) score += 4
            score
        }
        return sorted.toTypedArray()
    }

    @Synchronized
    private fun registerUnderlyingNetworkCallback(expectedGen: Int) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.M) return
        if (destroyed || sessionGen.get() != expectedGen) return
        unregisterUnderlyingNetworkCallback()
        try {
            val cm = getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager ?: return
            val req = NetworkRequest.Builder()
                .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
                .addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
                .build()
            val cb = object : ConnectivityManager.NetworkCallback() {
                override fun onAvailable(network: Network) {
                    if (destroyed || sessionGen.get() != expectedGen) return
                    underlyingNetworks.add(network)
                    try {
                        setUnderlyingNetworks(orderedUnderlyingNetworks(cm))
                        Log.i(TAG, "Updated VPN underlying networks (+1, total=${underlyingNetworks.size})")
                    } catch (t: Throwable) {
                        Log.w(TAG, "setUnderlyingNetworks failed: ${t.message}")
                    }
                }

                override fun onLost(network: Network) {
                    if (destroyed || sessionGen.get() != expectedGen) return
                    underlyingNetworks.remove(network)
                    try {
                        setUnderlyingNetworks(orderedUnderlyingNetworks(cm))
                    } catch (_: Throwable) {
                    }
                }
            }
            networkCallback = cb
            cm.registerNetworkCallback(req, cb)
        } catch (t: Throwable) {
            networkCallback = null
            underlyingNetworks.clear()
            Log.w(TAG, "registerUnderlyingNetworkCallback skipped: ${t.message}")
        }
    }

    @Synchronized
    private fun unregisterUnderlyingNetworkCallback() {
        val cb = networkCallback ?: return
        networkCallback = null
        underlyingNetworks.clear()
        try {
            val cm = getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
            cm?.unregisterNetworkCallback(cb)
        } catch (_: Throwable) {
        }
    }

    private fun closeTunInterface() {
        synchronized(teardownMutex) {
            try {
                vpnInterface?.close()
            } catch (_: Throwable) {
            }
            vpnInterface = null
            activeTunConfigKey = null
        }
    }

    @Synchronized
    private fun acquireMulticastLock(expectedGen: Int) {
        if (sessionGen.get() != expectedGen) return
        if (multicastLock?.isHeld == true) return
        try {
            val wifi = applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager
            val lock = wifi?.createMulticastLock("LanLinkMulticast")
            lock?.setReferenceCounted(false)
            lock?.acquire()
            if (sessionGen.get() != expectedGen) {
                try {
                    if (lock?.isHeld == true) lock.release()
                } catch (_: Throwable) {
                }
                return
            }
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
        val piFlags = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        } else {
            PendingIntent.FLAG_UPDATE_CURRENT
        }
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

        val disconnectAction = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            Notification.Action.Builder(
                null as Icon?,
                "断开联机",
                stopPi
            ).build()
        } else {
            @Suppress("DEPRECATION")
            Notification.Action.Builder(
                0,
                "断开联机",
                stopPi
            ).build()
        }

        return builder
            .setSmallIcon(R.drawable.ic_stat_lanlink)
            .setContentTitle(title)
            .setContentText(text)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setCategory(Notification.CATEGORY_SERVICE)
            .setContentIntent(contentPi)
            .addAction(disconnectAction)
            .build()
    }
}
