package dev.caracal.gpu

object CaracalGpuNative {
    init {
        System.loadLibrary("caracal_gpu")
    }

    @JvmStatic external fun nativeStartGpuServer(capsDir: String): Int

    @JvmStatic external fun nativeStopGpuServer()

    @JvmStatic external fun nativeGetGpuSummary(): String

    @JvmStatic external fun nativeGetActiveClients(): Int

    @JvmStatic external fun nativeGetRequestCount(): Long
}
