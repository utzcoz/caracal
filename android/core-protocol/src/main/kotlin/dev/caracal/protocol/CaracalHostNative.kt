package dev.caracal.protocol

import android.view.Surface
import java.nio.ByteBuffer

@Suppress("TooManyFunctions")
object CaracalHostNative {
    interface FrameUpscaler {
        @Suppress("LongParameterList")
        fun upscaleRgba(
            src: ByteBuffer,
            srcWidth: Int,
            srcHeight: Int,
            srcStrideBytes: Int,
            dst: ByteBuffer,
            dstWidth: Int,
            dstHeight: Int,
            dstStrideBytes: Int,
        ): Boolean
    }

    interface WindowCallback {
        fun onWindowCreated(token: Long, width: Int, height: Int, title: String)

        fun onWindowDestroyed(token: Long)

        fun onClipboardChanged(mime: String, data: ByteArray) {
            // Optional callback for older implementations.
        }

        fun onCursorShapeChanged(token: Long, shape: Int) {
            // Optional callback for hardware mouse cursor shapes.
        }

        fun onPointerLockChanged(token: Long, mode: Int) {
            // Optional callback for zwp_pointer_constraints_v1 lock/confine updates.
        }

        fun onWindowIconChanged(
            token: Long,
            width: Int,
            height: Int,
            rgba: ByteArray?,
            iconName: String?,
        ) {
            // Optional callback for xdg_toplevel_icon_v1 updates.
        }

        fun onDragOutRequested(token: Long, mime: String, data: ByteArray) {
            // Optional callback for Linux-to-Android drag-and-drop.
        }
    }

    init {
        System.loadLibrary("caracal_host")
    }

    @JvmStatic external fun nativeStartBroker(sessionDir: String, callback: WindowCallback?): Int

    @JvmStatic external fun nativeStopBroker()

    @JvmStatic external fun nativeSetWindowSurface(token: Long, surface: Surface?): Int

    @JvmStatic external fun nativeSendResize(token: Long, width: Int, height: Int, scaleFixed16: Int): Int

    @JvmStatic external fun nativeSendActivate(token: Long): Int

    @JvmStatic
    external fun nativeSendInput(
        type: Int,
        code: Int,
        valueX: Int,
        valueY: Int,
        flags: Int,
        aux0: Int,
        aux1: Int,
    ): Int

    @JvmStatic external fun nativeGetFrameCount(token: Long): Long

    @JvmStatic external fun nativeGetLastPixelRgba(token: Long): Int

    @JvmStatic external fun nativeGetWindowCount(): Int

    @JvmStatic external fun nativeIsCtrlConnected(): Boolean

    @JvmStatic
    external fun nativeSendDisplayMetrics(
        width: Int,
        height: Int,
        dpi: Int,
        scaleFixed16: Int,
        refreshMhz: Int,
        displayId: Int,
    ): Int

    @JvmStatic external fun nativeSendClipboard(mime: String, data: ByteArray): Int

    @JvmStatic external fun nativeSendImeCommit(text: String): Int

    @JvmStatic external fun nativeSendImePreedit(text: String, cursorBegin: Int, cursorEnd: Int): Int

    @JvmStatic external fun nativeSendImeDeleteSurrounding(beforeBytes: Int, afterBytes: Int): Int

    @JvmStatic external fun nativeSendDndDrop(token: Long, x: Int, y: Int, mime: String, data: ByteArray): Int

    @JvmStatic external fun nativeGetPresentMode(token: Long): Int

    @JvmStatic external fun nativeSetUpscaleEnabled(enabled: Boolean)

    @JvmStatic external fun nativeIsUpscaleEnabled(): Boolean

    @JvmStatic external fun nativeSetWindowOutputSize(token: Long, width: Int, height: Int)

    @JvmStatic external fun nativeGetWindowContentSize(token: Long): Long

    @JvmStatic external fun nativeSetFrameUpscaler(upscaler: FrameUpscaler?)
}
