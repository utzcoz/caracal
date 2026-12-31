# Caracal JNI entry points and host-to-Kotlin callbacks
-keep class dev.caracal.protocol.CaracalHostNative { *; }
-keep interface dev.caracal.protocol.CaracalHostNative$WindowCallback { *; }
-keep class * implements dev.caracal.protocol.CaracalHostNative$WindowCallback { *; }
-keep interface dev.caracal.protocol.CaracalHostNative$FrameUpscaler { *; }
-keep class * implements dev.caracal.protocol.CaracalHostNative$FrameUpscaler { *; }
-keep class dev.caracal.protocol.CaracalBridgesNative { *; }
-keep interface dev.caracal.protocol.CaracalBridgesNative$BridgeCallback { *; }
-keep class * implements dev.caracal.protocol.CaracalBridgesNative$BridgeCallback { *; }
-keep class dev.caracal.protocol.GuestPtyNative { *; }
-keep class dev.caracal.gpu.CaracalGpuNative { *; }

# Optional reflective runtime backends (Shizuku / AVF)
-dontwarn rikka.shizuku.**
-dontwarn android.system.virtualmachine.**

# LiteRT 2.5.0 native bindings
-keep class com.google.ai.edge.litert.** { *; }
-dontwarn com.google.ai.edge.litert.**
