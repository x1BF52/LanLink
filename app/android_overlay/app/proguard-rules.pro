# Preserve JNI entrypoints and Android VpnService classes under R8 shrinking
-keep class com.lanlink.app.LanLinkCoreJni { *; }
-keep class com.lanlink.app.LanLinkVpnService { *; }
-keep class com.lanlink.app.MainActivity { *; }
-keepclasseswithmembernames,includedescriptorclasses class * {
    native <methods>;
}
