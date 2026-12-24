package com.lanlink.app

object LanLinkCoreJni {
    @Volatile
    private var loaded: Boolean = false

    @Synchronized
    fun ensureLoaded(): Boolean {
        if (loaded) return true
        return try {
            // Preload EasyTier FFI library into the process namespace before lanlink_core dlopens it.
            try {
                System.loadLibrary("easytier_ffi")
            } catch (e: UnsatisfiedLinkError) {
                // Allow lanlink_core to still start and surface a clear diagnostic if missing.
                android.util.Log.w("LanLinkCoreJni", "Failed to preload easytier_ffi library", e)
            }
            System.loadLibrary("lanlink_core")
            loaded = true
            true
        } catch (e: UnsatisfiedLinkError) {
            android.util.Log.e("LanLinkCoreJni", "Failed to load native libraries", e)
            false
        }
    }

    @JvmStatic
    external fun startCore(dataDir: String, authToken: String, port: Int): Int

    @JvmStatic
    external fun setTunFd(fd: Int): Int

    @JvmStatic
    external fun stopSession(): Int

    @JvmStatic
    external fun stopSessionIfGen(expectedGen: Long): Int

    @JvmStatic
    external fun stopCore(): Int
}
