package dev.caracal.app

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.hardware.display.DisplayManager
import android.net.Uri
import android.os.Handler
import android.provider.DocumentsContract
import android.util.Log
import android.view.Display
import dev.caracal.backend.tracebox.RootfsSlotManager
import dev.caracal.protocol.CaracalHostNative
import dev.caracal.protocol.CaracalProto
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.security.MessageDigest
import kotlin.math.roundToInt

internal object DisplayScalePolicy {
    const val SCALE_1X_FIXED16 = 65_536
    const val QUARTER_SCALE_FIXED16 = SCALE_1X_FIXED16 / 4
    private const val HIDPI_THRESHOLD = 1.75f
    private const val SCALE_HIDPI = 2
    private const val MIN_FRACTIONAL_SCALE = 1.0f
    private const val MAX_FRACTIONAL_SCALE = 3.0f
    private const val FRACTIONAL_STEPS_PER_UNIT = 4f

    fun computeScaleFactor(density: Float): Int = if (density >= HIDPI_THRESHOLD) SCALE_HIDPI else 1

    fun logicalDimension(physicalPx: Int, scaleFactor: Int): Int =
        if (physicalPx <= 0) 0 else (physicalPx / scaleFactor.coerceAtLeast(1)).coerceAtLeast(1)

    fun scaleFixed16(scaleFactor: Int): Int = scaleFactor.coerceAtLeast(1) * SCALE_1X_FIXED16

    fun computeFractionalScaleFixed16(density: Float): Int {
        val clamped = density.coerceIn(MIN_FRACTIONAL_SCALE, MAX_FRACTIONAL_SCALE)
        val steps = (clamped * FRACTIONAL_STEPS_PER_UNIT).roundToInt()
        return steps * QUARTER_SCALE_FIXED16
    }

    fun logicalDimensionFixed16(physicalPx: Int, scaleFixed16: Int): Int {
        if (physicalPx <= 0) return 0
        val denom = scaleFixed16.coerceAtLeast(SCALE_1X_FIXED16).toLong()
        return ((physicalPx.toLong() * SCALE_1X_FIXED16.toLong() + denom / 2L) / denom)
            .toInt()
            .coerceAtLeast(1)
    }
}

internal class DesktopBridgeSync(
    private val context: Context,
    private val mainHandler: Handler,
) {
    private val displayManager = context.getSystemService(DisplayManager::class.java)
    private val clipboardManager = context.getSystemService(ClipboardManager::class.java)

    @Volatile private var lastSyncedGuestDigest: String? = null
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
        if (data.isEmpty() || data.size > CaracalProto.CTRL_MAX_CLIP_BYTES) return
        val digest = computeClipDigest(mime, data)
        mainHandler.post {
            lastSyncedGuestDigest = digest
            try {
                val clip = buildHostClipData(mime, data) ?: return@post
                clipboardManager?.setPrimaryClip(clip)
            } catch (e: SecurityException) {
                Log.w(TAG, "Failed to update host clipboard: ${e.message}")
            } catch (e: IllegalStateException) {
                Log.w(TAG, "ClipboardManager unavailable: ${e.message}")
            }
        }
    }

    private fun buildHostClipData(mime: String, data: ByteArray): ClipData? =
        when {
            mime.startsWith(MIME_TEXT_PLAIN_PREFIX, ignoreCase = true) ->
                ClipData.newPlainText(CLIP_LABEL, String(data, Charsets.UTF_8))
            mime.startsWith(MIME_TEXT_HTML, ignoreCase = true) -> {
                val html = String(data, Charsets.UTF_8)
                val plain = html.replace(Regex("<[^>]+>"), "")
                ClipData.newHtmlText(CLIP_LABEL, plain, html)
            }
            mime.equals(MIME_IMAGE_PNG, ignoreCase = true) -> {
                val cacheFile =
                    File(RootfsSlotManager.resolveUserHomeDir(context.filesDir), ".cache/$CLIP_PNG_NAME")
                runCatching {
                    cacheFile.parentFile?.mkdirs()
                    cacheFile.writeBytes(data)
                    cacheFile.setReadable(true, false)
                    val uri =
                        DocumentsContract.buildDocumentUri(
                            "${context.packageName}.documents",
                            "${CaracalDocumentsProvider.ROOT_HOME}/.cache/$CLIP_PNG_NAME",
                        )
                    ClipData.newUri(context.contentResolver, CLIP_LABEL, uri)
                }
                    .getOrNull()
            }
            else -> null
        }

    internal fun pushDisplayMetrics(displayId: Int) {
        val display = displayManager?.getDisplay(displayId) ?: return
        val mode = display.mode
        val metrics = context.createDisplayContext(display).resources.displayMetrics
        val scaleFixed16 = DisplayScalePolicy.computeFractionalScaleFixed16(metrics.density)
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
        val (mime, data) = readPrimaryClipPayload() ?: return
        val digest = computeClipDigest(mime, data)
        if (digest == lastSyncedGuestDigest) {
            lastSyncedGuestDigest = null
        } else {
            sendClipboardSafely(mime, data)
        }
    }

    private fun readPrimaryClipPayload(): Pair<String, ByteArray>? {
        val clip =
            try {
                clipboardManager?.primaryClip
            } catch (e: SecurityException) {
                Log.w(TAG, "Reading host clipboard denied: ${e.message}")
                null
            }
        if (clip == null || clip.itemCount == 0) return null
        val item = clip.getItemAt(0)
        val desc = clip.description
        val uri = item.uri
        return when {
            uri != null && (desc.hasMimeType(MIME_IMAGE_PNG) || desc.hasMimeType("image/*")) ->
                readImageAsPng(uri)?.let { MIME_IMAGE_PNG to it }
            desc.hasMimeType(ClipDescription.MIMETYPE_TEXT_HTML) && !item.htmlText.isNullOrEmpty() ->
                MIME_TEXT_HTML to item.htmlText.toByteArray(Charsets.UTF_8)
            else ->
                item.coerceToText(context)?.toString()?.let {
                    MIME_TEXT_PLAIN_UTF8 to it.toByteArray(Charsets.UTF_8)
                }
        }
    }

    private fun readImageAsPng(uri: Uri): ByteArray? =
        try {
            val raw =
                context.contentResolver.openInputStream(uri)?.use { stream ->
                    stream.readNBytes(CaracalProto.CTRL_MAX_CLIP_BYTES + 1)
                } ?: return null
            if (raw.size in 1..CaracalProto.CTRL_MAX_CLIP_BYTES && isPngMagic(raw)) {
                raw
            } else {
                val bmp =
                    BitmapFactory.decodeByteArray(
                        raw,
                        0,
                        raw.size.coerceAtMost(CaracalProto.CTRL_MAX_CLIP_BYTES),
                    ) ?: return null
                val out = ByteArrayOutputStream()
                bmp.compress(Bitmap.CompressFormat.PNG, PNG_COMPRESS_QUALITY, out)
                bmp.recycle()
                out.toByteArray().takeIf { it.size <= CaracalProto.CTRL_MAX_CLIP_BYTES }
            }
        } catch (_: IOException) {
            null
        } catch (_: SecurityException) {
            null
        }

    private fun sendClipboardSafely(mime: String, data: ByteArray) {
        try {
            CaracalHostNative.nativeSendClipboard(mime, data)
        } catch (e: UnsatisfiedLinkError) {
            Log.w(TAG, "nativeSendClipboard unavailable: ${e.message}")
        } catch (e: IllegalStateException) {
            Log.w(TAG, "nativeSendClipboard failed: ${e.message}")
        }
    }

    companion object {
        private const val TAG = "Caracal"
        private const val CLIP_LABEL = "Caracal"
        private const val CLIP_PNG_NAME = "caracal-clipboard.png"
        private const val MIME_TEXT_PLAIN_PREFIX = "text/plain"
        private const val MIME_TEXT_PLAIN_UTF8 = "text/plain;charset=utf-8"
        private const val MIME_TEXT_HTML = "text/html"
        private const val MIME_IMAGE_PNG = "image/png"
        private const val MHZ_PER_HZ = 1_000f
        private const val PNG_COMPRESS_QUALITY = 100
        private const val PNG_MAGIC_MIN_BYTES = 8
        private val PNG_MAGIC = byteArrayOf(0x89.toByte(), 0x50, 0x4E, 0x47)

        internal fun computeClipDigest(mime: String, data: ByteArray): String {
            val md = MessageDigest.getInstance("SHA-256")
            md.update(mime.lowercase().toByteArray(Charsets.UTF_8))
            md.update(0)
            md.update(data)
            return md.digest().joinToString("") { "%02x".format(it) }
        }

        internal fun isPngMagic(bytes: ByteArray): Boolean =
            bytes.size >= PNG_MAGIC_MIN_BYTES && PNG_MAGIC.indices.all { bytes[it] == PNG_MAGIC[it] }
    }
}
