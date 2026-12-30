package dev.caracal.protocol

object CaracalBridgesNative {
    interface BridgeCallback {
        fun onCameraOpen(width: Int, height: Int, format: Int)

        fun onCameraClose()

        fun onUsbListDevices(): String

        fun onUsbRequest(op: Int, devId: Int, epOrReq: Int, payload: ByteArray): ByteArray? = null

        fun onPortalRequest(op: Int, payload: ByteArray): ByteArray

        fun onElevateAuthorize(
            flags: Int,
            cwd: String,
            argv: Array<String>,
            env: Array<String>,
        ): Array<String>? = null
    }

    init {
        System.loadLibrary("caracal_host")
    }

    @JvmStatic external fun nativeStartBridges(capsDir: String, callback: BridgeCallback): Int

    @JvmStatic external fun nativeStopBridges()

    @JvmStatic external fun nativePushCameraFrame(frame: ByteArray): Int

    @JvmStatic external fun nativeGetCameraSessionCount(): Int

    @JvmStatic external fun nativeGetActiveCameraClients(): Int

    @JvmStatic
    external fun nativeSendLateBind(
        sockPath: String,
        add: Boolean,
        hostPath: String,
        guestPath: String,
        readOnly: Boolean,
    ): Int
}
