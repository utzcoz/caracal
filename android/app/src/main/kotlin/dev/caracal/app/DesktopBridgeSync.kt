package dev.caracal.app

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.hardware.display.DisplayManager
import android.os.Handler
import android.util.Log
import android.view.Display
import dev.caracal.protocol.CaracalHostNative

internal object DisplayScalePolicy {
    const val SCALE_1X_FIXED16 = 65_536
    private const val HIDPI_THRESHOLD = 1.75f
    private const val SCALE_HIDPI = 2

    fun computeScaleFactor(density: Float): Int = if (density >= HIDPI_THRESHOLD) SCALE_HIDPI else 1

    fun logicalDimension(physicalPx: Int, scaleFactor: Int): Int =
        if (physicalPx <= 0) 0 else (physicalPx / scaleFactor.coerceAtLeast(1)).coerceAtLeast(1)

    fun scaleFixed16(scaleFactor: Int): Int = scaleFactor.coerceAtLeast(1) * SCALE_1X_FIXED16
}

internal class DesktopBridgeSync(
    private val context: Context,
    private val mainHandler: Handler,
) {
    private val displayManager = context.getSystemService(DisplayManager::class.java)
    private val clipboardManager = context.getSystemService(ClipboardManager::class.java)

    @Volatile private var lastSyncedGuestText: String? = null
    private var started = false

    private val displayListener =
        object : DisplayManager.DisplayListener {
            override fun onDisplayAdded(displayId: Int) {
                pushDisplayMetrics(displayId)
            }

            override fun onDisplayRemoved(displayId: Int) = Unit

            override fun onDisplayChanged(displayId: Int) {
                pushDisplayMetrics(displayId)
            }
        }

    private val clipListener = ClipboardManager.OnPrimaryClipChangedListener {
        forwardHostClipboardToGuest()
    }

    fun start() {
        if (started) return
        started = true
        try {
            displayManager?.registerDisplayListener(displayListener, mainHandler)
            clipboardManager?.addPrimaryClipChangedListener(clipListener)
            pushDisplayMetrics(CaracalHostService.activeTargetDisplayId ?: Display.DEFAULT_DISPLAY)
        } catch (e: SecurityException) {
            Log.w(TAG, "DesktopBridgeSync start security error: ${e.message}")
        } catch (e: IllegalStateException) {
            Log.w(TAG, "DesktopBridgeSync start illegal state: ${e.message}")
        }
    }

    fun stop() {
        if (!started) return
        started = false
        try {
            displayManager?.unregisterDisplayListener(displayListener)
            clipboardManager?.removePrimaryClipChangedListener(clipListener)
        } catch (e: IllegalStateException) {
            Log.w(TAG, "DesktopBridgeSync stop error: ${e.message}")
        }
    }

    fun applyGuestClipboard(mime: String, data: ByteArray) {
        if (!mime.startsWith(MIME_TEXT_PLAIN_PREFIX, ignoreCase = true)) {
            return
        }
        val text = String(data, Charsets.UTF_8)
        mainHandler.post {
            lastSyncedGuestText = text
            try {
                val clip = ClipData.newPlainText(CLIP_LABEL, text)
                clipboardManager?.setPrimaryClip(clip)
            } catch (e: SecurityException) {
                Log.w(TAG, "Failed to update host clipboard: ${e.message}")
            } catch (e: IllegalStateException) {
                Log.w(TAG, "ClipboardManager unavailable: ${e.message}")
            }
        }
    }

    internal fun pushDisplayMetrics(displayId: Int) {
        val display = displayManager?.getDisplay(displayId) ?: return
        val mode = display.mode
        val metrics = context.createDisplayContext(display).resources.displayMetrics
        val scaleFactor = DisplayScalePolicy.computeScaleFactor(metrics.density)
        val scaleFixed16 = DisplayScalePolicy.scaleFixed16(scaleFactor)
        val refreshMhz = (mode.refreshRate * MHZ_PER_HZ).toInt()
        try {
            CaracalHostNative.nativeSendDisplayMetrics(
                mode.physicalWidth,
                mode.physicalHeight,
                metrics.densityDpi,
                scaleFixed16,
                refreshMhz,
                displayId,
            )
        } catch (e: UnsatisfiedLinkError) {
            Log.w(TAG, "nativeSendDisplayMetrics unavailable: ${e.message}")
        } catch (e: IllegalStateException) {
            Log.w(TAG, "nativeSendDisplayMetrics failed: ${e.message}")
        }
    }

    private fun forwardHostClipboardToGuest() {
        val text = readPrimaryClipText()
        if (text != null) {
            if (text == lastSyncedGuestText) {
                lastSyncedGuestText = null
            } else {
                sendClipboardSafely(text)
            }
        }
    }

    private fun readPrimaryClipText(): String? {
        val clip =
            try {
                clipboardManager?.primaryClip
            } catch (e: SecurityException) {
                Log.w(TAG, "Reading host clipboard denied: ${e.message}")
                null
            }
        return if (clip != null && clip.itemCount > 0) {
            clip.getItemAt(0).coerceToText(context)?.toString()
        } else {
            null
        }
    }

    private fun sendClipboardSafely(text: String) {
        try {
            CaracalHostNative.nativeSendClipboard(MIME_TEXT_PLAIN_UTF8, text.toByteArray(Charsets.UTF_8))
        } catch (e: UnsatisfiedLinkError) {
            Log.w(TAG, "nativeSendClipboard unavailable: ${e.message}")
        } catch (e: IllegalStateException) {
            Log.w(TAG, "nativeSendClipboard failed: ${e.message}")
        }
    }

    companion object {
        private const val TAG = "Caracal"
        private const val CLIP_LABEL = "Caracal"
        private const val MIME_TEXT_PLAIN_PREFIX = "text/plain"
        private const val MIME_TEXT_PLAIN_UTF8 = "text/plain;charset=utf-8"
        private const val MHZ_PER_HZ = 1_000f
    }
}
