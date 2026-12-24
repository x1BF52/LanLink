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

    /// Engine generation whose EasyTier session was bound to `vpnInterface` via `setTunFd`.
    /// Guarded by `teardownMutex`.
    private var vpnInterfaceEngineGen: Long = 0L

    @Volatile
    private var activeTunConfigKey: String? = null

    @Volatile
    private var stopPending: Boolean = false

    // All deferred reaper state is synchronized via `teardownMutex` so `onDestroy()` can upgrade
    // an already-running reaper's `allowAfterDestroy` flag instead of losing handoff to CAS.
    private var deferredReaperActive: Boolean = false
    private var deferredReaperAllowAfterDestroy: Boolean = false

    private val teardownMutex = Any()

    /// A detached TUN fd awaiting confirmed EasyTier stop of its owning engine generation.
    /// Every entry is only closed after `stopSessionIfGen(engineGen)` (or safe legacy equivalent)
    /// returns `0` or `-1` — never unconditionally on generation change or service stop.
    private data class DeferredTunFd(
        val pfd: ParcelFileDescriptor,
        val engineGen: Long,
    )

    private val deferredClosePfds = mutableListOf<DeferredTunFd>()

    /// Monotonic counter bumped whenever a new deferred fd is enqueued so the reaper only
    /// restarts after exhausting attempts when fresh work actually arrived.
    private var deferredAddSeq: Long = 0L

    private fun addDeferredPfdLocked(pfd: ParcelFileDescriptor, engineGen: Long) {
        if (deferredClosePfds.none { it.pfd === pfd }) {
            deferredClosePfds.add(DeferredTunFd(pfd, engineGen))
            deferredAddSeq++
        }
    }

    private data class TunStartContext(
        val canReuse: Boolean,
        val myGen: Int,
        val myEngineGen: Long,
        val acceptRoutes: List<String>,
        val requestedTunKey: String?,
    )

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
        val intentAcceptRoutes: List<String>? = if (intent.hasExtra(EXTRA_ACCEPT_ROUTES)) {
            (intent.getStringArrayListExtra(EXTRA_ACCEPT_ROUTES) ?: arrayListOf()).toList()
        } else {
            null
        }

        // Atomically update monotonic `activeEngineGen`, decide `canReuseTunInPlace`, and bump
        // `sessionGen` under `teardownMutex` so generation updates cannot race with stop/onDestroy.
        val startCtx = synchronized(teardownMutex) {
            val previousEngineGen = activeEngineGen.get()
            if (reqEngineGen > 0L) {
                // Monotonic non-zero generation: never clear on `reqEngineGen <= 0` and never roll back.
                if (reqEngineGen > previousEngineGen) {
                    activeEngineGen.set(reqEngineGen)
                }
                recordLatestEngineGen(reqEngineGen)
            }
            val myEngineGen = activeEngineGen.get()
            val reuseRoutes = intentAcceptRoutes ?: lastAcceptRoutes
            val reuseKey = if (isTun) {
                "$myEngineGen|$virtualIp|$effectiveMtu|${reuseRoutes.sorted().joinToString(",")}"
            } else {
                null
            }
            // If FlutterEngine recreated while the exact same live TUN interface is already stably
            // running (and NO stop task is queued in `vpnExecutor`), refresh notification in place
            // instead of tearing down and rebuilding the active tunnel.
            val canReuse = isTun && !stopPending && vpnInterface != null && activeTunConfigKey == reuseKey
            if (canReuse) {
                if (intentAcceptRoutes != null) {
                    lastAcceptRoutes = intentAcceptRoutes
                }
                TunStartContext(
                    canReuse = true,
                    myGen = sessionGen.get(),
                    myEngineGen = myEngineGen,
                    acceptRoutes = reuseRoutes,
                    requestedTunKey = reuseKey,
                )
            } else {
                // Fresh (non-reused) TUN setup: missing EXTRA_ACCEPT_ROUTES defaults to emptyList()
                // so routes from a previous room never leak into a new room's TUN interface.
                val freshRoutes = intentAcceptRoutes ?: emptyList()
                lastAcceptRoutes = freshRoutes
                val freshKey = if (isTun) {
                    "$myEngineGen|$virtualIp|$effectiveMtu|${freshRoutes.sorted().joinToString(",")}"
                } else {
                    null
                }
                // Increment generation BEFORE entering foreground so any queued stop task from an earlier
                // session cannot pass the generation guard and revoke the newly started foreground state.
                stopPending = false
                val nextGen = sessionGen.incrementAndGet()
                TunStartContext(
                    canReuse = false,
                    myGen = nextGen,
                    myEngineGen = myEngineGen,
                    acceptRoutes = freshRoutes,
                    requestedTunKey = freshKey,
                )
            }
        }

        if (startCtx.canReuse) {
            val notif = buildNotification(roomName, virtualIp, subtitle, true)
            try {
                startAsForeground(notif)
                foregroundActive = true
            } catch (t: Throwable) {
                Log.w(TAG, "refresh foreground skipped: ${t.message}")
            }
            return START_NOT_STICKY
        }

        val myGen = startCtx.myGen
        val myEngineGen = startCtx.myEngineGen
        val acceptRoutes = startCtx.acceptRoutes
        val requestedTunKey = startCtx.requestedTunKey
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
                        myEngineGen,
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
                    // No-TUN ("免 VPN") keep-alive foreground mode: if a previous TUN interface
                    // existed, confirm its owning old engine session stopped BEFORE closing its fd
                    // (never close a TUN fd out from under a live EasyTier reader).
                    val detachedPair = synchronized(teardownMutex) {
                        if (sessionGen.get() != myGen) {
                            null
                        } else {
                            activeTunConfigKey = null
                            val cur = vpnInterface
                            val curEngine = vpnInterfaceEngineGen
                            vpnInterface = null
                            vpnInterfaceEngineGen = 0L
                            cur to curEngine
                        }
                    } ?: return@execute
                    val detachedPfd = detachedPair.first
                    val detachedEngineGen = detachedPair.second
                    if (detachedPfd != null) {
                        val shouldStop = detachedEngineGen > 0L &&
                            (reqEngineGen <= 0L || detachedEngineGen < reqEngineGen)
                        if (shouldStop) {
                            stopSessionAndClosePfd(
                                pfd = detachedPfd,
                                origin = "switchToNoTun",
                                expectedEngineGen = detachedEngineGen,
                                pfdEngineGen = detachedEngineGen,
                            )
                        } else {
                            // Extreme same-generation switch or unversioned fd: NEVER risk stopping
                            // the currently live no-VPN session. Defer the fd so the reaper closes it
                            // only after confirmed stop of its own engine generation.
                            Log.w(
                                TAG,
                                "switchToNoTun deferring detached TUN fd " +
                                    "(detachedEngineGen=$detachedEngineGen, reqEngineGen=$reqEngineGen)"
                            )
                            val shouldScheduleRetry = synchronized(teardownMutex) {
                                addDeferredPfdLocked(detachedPfd, detachedEngineGen)
                                deferredClosePfds.isNotEmpty()
                            }
                            if (shouldScheduleRetry) {
                                scheduleDeferredPfdRetry(allowRetryAfterDestroy = destroyed)
                            }
                        }
                    }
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
        val (myGen, myEngineGen) = synchronized(teardownMutex) {
            stopPending = true
            sessionGen.incrementAndGet() to activeEngineGen.get()
        }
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
        val (fdToClose, fdEngineGen, hasDeferred) = synchronized(teardownMutex) {
            destroyed = true
            // Unconditionally allow any current or future deferred fd reaper to keep running after
            // destroy. Fixes the race where teardownLocked nulls vpnInterface and blocks 2.5s in JNI
            // before deferring its pfd, while onDestroy sees vpnInterface == null and leaves
            // deferredReaperAllowAfterDestroy = false — stranding the fd for 2 minutes.
            deferredReaperAllowAfterDestroy = true
            sessionGen.incrementAndGet()
            foregroundActive = false
            val cur = vpnInterface
            val curEngine = vpnInterfaceEngineGen
            vpnInterface = null
            vpnInterfaceEngineGen = 0L
            activeTunConfigKey = null
            Triple(cur, curEngine, deferredClosePfds.isNotEmpty())
        }
        vpnExecutor.shutdownNow()
        val expectedEngineGen = activeEngineGen.get()
        if (wasActive) {
            emitGenEvent("vpn_stopped", expectedEngineGen)
        }
        // Detach TUN fd and perform generational JNI stop + fd close entirely off the main thread
        // so an in-flight worker JNI stop can never ANR onDestroy().
        Thread({
            if (fdToClose != null || hasDeferred) {
                stopSessionAndClosePfd(
                    pfd = fdToClose,
                    origin = "onDestroy",
                    expectedEngineGen = if (fdEngineGen > 0L) fdEngineGen else expectedEngineGen,
                    pfdEngineGen = fdEngineGen,
                )
            }
            val stillDeferred = synchronized(teardownMutex) { deferredClosePfds.isNotEmpty() }
            if (stillDeferred) {
                scheduleDeferredPfdRetry(allowRetryAfterDestroy = true)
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
        myEngineGen: Long,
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
            // NEVER hold `teardownMutex` across JNI or Thread.sleep: `setTunFd` can block while
            // Core is busy, which would stall `onStartCommand` / `onDestroy` (ANR risk).
            // Publish `vpnInterface = pfd` under a short lock only after `setTunFd(fd)` returns 0,
            // re-checking `sessionGen`/`destroyed` and rolling back (closing pfd) if already stale.
            var rc = -1
            for (attempt in 0 until 10) {
                val aborted = synchronized(teardownMutex) {
                    sessionGen.get() != myGen || destroyed
                }
                if (aborted) {
                    try {
                        pendingPfd?.close()
                    } catch (_: Throwable) {
                    }
                    pendingPfd = null
                    return false
                }
                rc = try {
                    LanLinkCoreJni.setTunFd(fd)
                } catch (t: Throwable) {
                    Log.w(TAG, "setTunFd JNI exception: ${t.message}")
                    -1
                }
                if (rc == 0) {
                    val committed = synchronized(teardownMutex) {
                        if (sessionGen.get() == myGen && !destroyed) {
                            previousPfd = vpnInterface
                            vpnInterface = pfd
                            vpnInterfaceEngineGen = myEngineGen
                            pendingPfd = null
                            true
                        } else {
                            false
                        }
                    }
                    if (!committed) {
                        // Session superseded or destroyed while JNI was running: EasyTier just
                        // accepted this fd via `setTunFd`, so NEVER close it directly. Route through
                        // generational stop confirmation (or defer for reaper if unconfirmed).
                        pendingPfd = null
                        stopSessionAndClosePfd(
                            pfd = pfd,
                            origin = "tunBindRollback",
                            expectedEngineGen = myEngineGen,
                            pfdEngineGen = myEngineGen,
                        )
                        return false
                    }
                    break
                }
                try {
                    Thread.sleep(150)
                } catch (_: InterruptedException) {
                    Thread.currentThread().interrupt()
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
        expectedEngineGen: Long,
        pfdEngineGen: Long = expectedEngineGen,
    ) {
        // Each TUN fd is bound to the specific EasyTier engine generation (`pfdEngineGen`) that
        // attached it via setTunFd. Generational `stopSessionIfGen` never touches newer sessions
        // (`gen > targetEngineGen`), so this confirmation is safe even if a user reconnected a
        // new session concurrently. Never hold `teardownMutex` across JNI (2.5s timeout -> ANR).
        val targetEngineGen = if (pfdEngineGen > 0L) pfdEngineGen else expectedEngineGen
        val latestAtStart = latestEngineGen.get()
        val callIfGen = targetEngineGen > 0L
        val callLegacy = !callIfGen && latestAtStart == 0L
        // Legacy unversioned pfd superseded by a newer versioned session: do NOT call legacy
        // `stopSession()` (it would kill the new session). Its old EasyTier instance was already
        // replaced via `run_instance`'s internal `stop_all()`, so its fd is no longer attached.
        val legacySupersededByVersioned = !callIfGen && latestAtStart > 0L

        var confirmed = legacySupersededByVersioned
        if (!confirmed) {
            try {
                if (LanLinkCoreJni.ensureLoaded()) {
                    val rc = when {
                        callIfGen -> LanLinkCoreJni.stopSessionIfGen(targetEngineGen)
                        callLegacy -> LanLinkCoreJni.stopSession()
                        else -> -3
                    }
                    confirmed = (rc == 0 || rc == -1)
                    if (!confirmed) {
                        Log.w(TAG, "stopSession JNI returned $rc in $origin; deferring TUN fd close")
                    }
                } else {
                    Log.w(TAG, "Native library unavailable in $origin; deferring TUN fd close")
                }
            } catch (t: Throwable) {
                Log.w(TAG, "stopSession JNI warning in $origin: ${t.message}")
                confirmed = false
            }
        }

        val shouldScheduleRetry = synchronized(teardownMutex) {
            if (confirmed) {
                if (pfd != null) {
                    deferredClosePfds.removeAll { it.pfd === pfd }
                    try {
                        pfd.close()
                    } catch (_: Throwable) {
                    }
                }
                // Also release any older deferred pfds that this confirmed stop already covered.
                closeCoveredDeferredPfdsLocked(
                    stoppedUpToEngineGen = if (callIfGen) targetEngineGen else 0L,
                    legacyConfirmed = legacySupersededByVersioned ||
                        (callLegacy && latestEngineGen.get() == 0L),
                )
            } else if (pfd != null) {
                addDeferredPfdLocked(pfd, targetEngineGen)
            }
            deferredClosePfds.isNotEmpty()
        }
        if (shouldScheduleRetry) {
            scheduleDeferredPfdRetry(allowRetryAfterDestroy = destroyed)
        }
    }

    private fun closeCoveredDeferredPfdsLocked(
        stoppedUpToEngineGen: Long,
        legacyConfirmed: Boolean,
    ) {
        if (deferredClosePfds.isEmpty()) return
        val iter = deferredClosePfds.iterator()
        while (iter.hasNext()) {
            val entry = iter.next()
            val covered = if (entry.engineGen > 0L) {
                stoppedUpToEngineGen > 0L && entry.engineGen <= stoppedUpToEngineGen
            } else {
                legacyConfirmed
            }
            if (covered) {
                iter.remove()
                try {
                    entry.pfd.close()
                } catch (_: Throwable) {
                }
            }
        }
    }

    private fun scheduleDeferredPfdRetry(allowRetryAfterDestroy: Boolean = false) {
        var reaperStartSeq = 0L
        val shouldSpawn = synchronized(teardownMutex) {
            if (allowRetryAfterDestroy || destroyed) {
                deferredReaperAllowAfterDestroy = true
            }
            if (deferredReaperActive || deferredClosePfds.isEmpty()) {
                false
            } else {
                deferredReaperActive = true
                reaperStartSeq = deferredAddSeq
                true
            }
        }
        if (!shouldSpawn) {
            return
        }
        val reaper = Thread({
            try {
                // Capped exponential backoff (~2 minutes per reaper pass) so a slow JNI teardown
                // is reliably reaped without holding `teardownMutex` across blocking JNI calls.
                val maxAttempts = 24
                var warnedUnversionedDeferred = false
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
                        Thread.currentThread().interrupt()
                        return@Thread
                    }

                    // 1. Snapshot under short lock ONLY — release before calling JNI.
                    //    Never block/skip on `destroyed`: `onDestroy()` sets `deferredReaperAllowAfterDestroy`
                    //    unconditionally AND `destroyed` itself means we should keep trying to stop old
                    //    engine generations and release deferred fds rather than spin.
                    val snapshot = synchronized(teardownMutex) {
                        deferredClosePfds.toList()
                    }
                    if (snapshot.isEmpty()) {
                        return@Thread
                    }

                    // 2. Confirm stop OUTSIDE `teardownMutex`, per deferred entry's bound engineGen.
                    //    When sessionGen != targetGen (user reconnected a new session), we still
                    //    call `stopSessionIfGen(oldEngineGen)` — NEVER blind-close unconfirmed fds
                    //    and NEVER call unversioned stopSession() while a newer versioned session exists.
                    val confirmedEngineGens = mutableSetOf<Long>()
                    for (engineGen in snapshot.map { it.engineGen }.toSet()) {
                        try {
                            if (LanLinkCoreJni.ensureLoaded()) {
                                if (engineGen > 0L) {
                                    val rc = LanLinkCoreJni.stopSessionIfGen(engineGen)
                                    if (rc == 0 || rc == -1) {
                                        confirmedEngineGens.add(engineGen)
                                    } else {
                                        Log.w(TAG, "Reaper stopSessionIfGen($engineGen) returned $rc")
                                    }
                                } else {
                                    val latest = latestEngineGen.get()
                                    if (latest > 0L) {
                                        // Unversioned fd cannot be safely matched to a specific engine
                                        // generation once a versioned session exists: NEVER mark it
                                        // confirmed and blind-close it; keep it deferred with a warning.
                                        if (!warnedUnversionedDeferred) {
                                            warnedUnversionedDeferred = true
                                            Log.w(
                                                TAG,
                                                "Reaper keeping unversioned deferred TUN fd unconfirmed " +
                                                    "(latestEngineGen=$latest)"
                                            )
                                        }
                                    } else {
                                        val rc = LanLinkCoreJni.stopSession()
                                        if (rc == 0 || rc == -1) {
                                            confirmedEngineGens.add(engineGen)
                                        } else {
                                            Log.w(TAG, "Reaper legacy stopSession() returned $rc")
                                        }
                                    }
                                }
                            }
                        } catch (t: Throwable) {
                            Log.w(TAG, "Reaper stopSession JNI warning: ${t.message}")
                        }
                    }

                    // 3. Short lock to close ONLY confirmed entries still present in the list.
                    val allClear = synchronized(teardownMutex) {
                        if (confirmedEngineGens.isNotEmpty()) {
                            val iter = deferredClosePfds.iterator()
                            while (iter.hasNext()) {
                                val entry = iter.next()
                                if (entry.engineGen in confirmedEngineGens) {
                                    iter.remove()
                                    try {
                                        entry.pfd.close()
                                    } catch (_: Throwable) {
                                    }
                                }
                            }
                        }
                        deferredClosePfds.isEmpty()
                    }
                    if (allClear) {
                        return@Thread
                    }
                }
                Log.w(
                    TAG,
                    "Deferred TUN fd reaper exhausted $maxAttempts attempts; keeping unconfirmed fds deferred"
                )
            } finally {
                val restartNeeded = synchronized(teardownMutex) {
                    deferredReaperActive = false
                    if (deferredClosePfds.isEmpty()) {
                        deferredReaperAllowAfterDestroy = false
                    }
                    if (deferredClosePfds.isNotEmpty() &&
                        (!destroyed || deferredReaperAllowAfterDestroy)
                    ) {
                        if (deferredAddSeq != reaperStartSeq) {
                            true
                        } else {
                            Log.w(
                                TAG,
                                "Deferred TUN fd reaper stopping after exhausting attempts with no new " +
                                    "deferred fds; waiting for next explicit wake"
                            )
                            false
                        }
                    } else {
                        false
                    }
                }
                if (restartNeeded) {
                    scheduleDeferredPfdRetry(allowRetryAfterDestroy = true)
                }
            }
        }, "lanlink-vpn-fd-reaper")
        reaper.isDaemon = true
        reaper.start()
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
        val detachResult = synchronized(teardownMutex) {
            if (sessionGen.get() != expectedGen) {
                null
            } else {
                val cur = vpnInterface
                val curEngine = vpnInterfaceEngineGen
                vpnInterface = null
                vpnInterfaceEngineGen = 0L
                activeTunConfigKey = null
                Triple(cur, curEngine, deferredClosePfds.isNotEmpty())
            }
        } ?: return
        val (detachedPfd, detachedEngineGen, hadDeferred) = detachResult
        if (notifyCore) {
            stopSessionAndClosePfd(
                pfd = detachedPfd,
                origin = "teardownLocked",
                expectedEngineGen = if (detachedEngineGen > 0L) detachedEngineGen else expectedEngineGen,
                pfdEngineGen = detachedEngineGen,
            )
        } else {
            // `stopVpn` / ACTION_STOP path (`notifyCore = false`): Flutter already stopped EasyTier
            // via Core HTTP API. Close the current active TUN fd, but NEVER unconditionally force-
            // close `deferredClosePfds` whose previous stopSession JNI timed out (still in use by
            // a stopping engine!). Let the confirmed reaper finish them safely.
            synchronized(teardownMutex) {
                try {
                    detachedPfd?.close()
                } catch (_: Throwable) {
                }
            }
            val hasDeferredLeft = synchronized(teardownMutex) { deferredClosePfds.isNotEmpty() }
            if (hadDeferred || hasDeferredLeft) {
                scheduleDeferredPfdRetry(allowRetryAfterDestroy = destroyed)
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
