package dev.caracal.app

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.hardware.camera2.CameraAccessException
import android.hardware.camera2.CameraManager
import android.hardware.usb.UsbManager
import android.net.Uri
import android.os.Bundle
import android.os.CancellationSignal
import android.os.ParcelFileDescriptor
import android.print.PageRange
import android.print.PrintAttributes
import android.print.PrintDocumentAdapter
import android.print.PrintDocumentInfo
import android.print.PrintManager
import android.util.Log
import androidx.core.net.toUri
import dev.caracal.protocol.CaracalBridgesNative
import dev.caracal.protocol.CaracalProto
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.IOException
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import org.json.JSONArray
import org.json.JSONObject

class CaracalBridgeManager(
    private val context: Context,
    private val secretStore: SecretStore = SecretStore(context),
    private val log: (String) -> Unit = { Log.i(TAG, it) },
) : CaracalBridgesNative.BridgeCallback {
    private val cameraActive = AtomicBoolean(false)
    private val cameraSessions = AtomicInteger(0)
    private val notifyId = AtomicInteger(NOTIFY_ID_BASE)
    private val cameraCapture = CameraBridgeCapture(context, log)
    private val usbHelper = UsbBridgeHelper(context)
    private val elevationBroker = CaracalElevationBroker(context)

    val isCameraActive: Boolean
        get() = cameraActive.get()

    val cameraSessionCount: Int
        get() = cameraSessions.get()

    override fun onCameraOpen(width: Int, height: Int, format: Int) {
        val count = queryCameraDeviceCount(context, log)
        val session = cameraSessions.incrementAndGet()
        cameraActive.set(true)
        val live = cameraCapture.start(width, height, format)
        val fmtHex = format.toString(HEX_RADIX)
        log("bridge: camera open session=$session ${width}x$height fmt=0x$fmtHex cams=$count live=$live")
    }

    override fun onCameraClose() {
        cameraCapture.stop()
        cameraActive.set(false)
        log("bridge: camera closed active=false sessions=${cameraSessions.get()}")
    }

    fun closeAll() {
        cameraCapture.stop()
        usbHelper.closeAll()
    }

    override fun onUsbListDevices(): String {
        val manager = context.getSystemService(UsbManager::class.java)
        val devices = manager?.deviceList?.values ?: emptyList()
        val array = JSONArray()
        for (device in devices) {
            val item =
                JSONObject()
                    .put("vendorId", device.vendorId)
                    .put("productId", device.productId)
                    .put("name", device.deviceName)
            array.put(item)
        }
        return array.toString()
    }

    override fun onUsbRequest(op: Int, devId: Int, epOrReq: Int, payload: ByteArray): ByteArray? =
        usbHelper.handleRequest(op, devId, epOrReq, payload)

    override fun onElevateAuthorize(
        flags: Int,
        cwd: String,
        argv: Array<String>,
        env: Array<String>,
    ): Array<String> = elevationBroker.authorize(flags, cwd, argv, env)

    override fun onPortalRequest(op: Int, payload: ByteArray): ByteArray =
        when (op) {
            CaracalProto.PORTAL_OP_NOTIFY -> handleNotify(payload)
            CaracalProto.PORTAL_OP_SECRET_PUT -> PortalSecretHelper.put(secretStore, payload)
            CaracalProto.PORTAL_OP_SECRET_GET -> PortalSecretHelper.get(secretStore, payload)
            CaracalProto.PORTAL_OP_SECRET_DEL -> PortalSecretHelper.delete(secretStore, payload)
            CaracalProto.PORTAL_OP_OPEN_URL -> handleOpenUrl(payload)
            CaracalProto.PORTAL_OP_PRINT_PDF -> PortalPrintHelper.printPdf(context, payload, log)
            CaracalProto.PORTAL_OP_SCREENCAST_START -> PortalFileChooserActivity.requestScreencast(context)
            CaracalProto.PORTAL_OP_SCREENCAST_STOP -> {
                ScreencastService.stop(context)
                OK_BYTES
            }
            CaracalProto.PORTAL_OP_OPEN_FILE ->
                PortalFileChooserActivity.requestOpenFile(context, decodeCleanUtf8(payload).ifBlank { "*/*" })
            CaracalProto.PORTAL_OP_SAVE_FILE -> {
                val (path, mime) = splitPair(decodeCleanUtf8(payload), '\n', "")
                PortalFileChooserActivity.requestSaveFile(
                    context,
                    path.ifBlank { mime },
                    if (path.isBlank()) "application/octet-stream" else mime.ifBlank { "*/*" },
                )
            }
            else -> errBytes("unsupported_op:$op")
        }

    private fun handleNotify(payload: ByteArray): ByteArray {
        if (!RuntimePermissionHelper.isGranted(context, RuntimePermissionHelper.PERM_NOTIFICATIONS)) {
            log("bridge: notify skipped (POST_NOTIFICATIONS not granted)")
            return errBytes("notify_denied")
        }
        val text = decodeCleanUtf8(payload)
        val (title, body) = splitPair(text, '\n', DEFAULT_NOTIFY_TITLE)
        val nm = context.getSystemService(NotificationManager::class.java)
        val channel =
            NotificationChannel(
                PORTAL_CHANNEL_ID,
                "Caracal Guest Notifications",
                NotificationManager.IMPORTANCE_DEFAULT,
            )
        nm.createNotificationChannel(channel)
        val notification =
            Notification.Builder(context, PORTAL_CHANNEL_ID)
                .setContentTitle(title)
                .setContentText(body)
                .setSmallIcon(android.R.drawable.stat_notify_more)
                .setAutoCancel(true)
                .build()
        return try {
            nm.notify(notifyId.getAndIncrement(), notification)
            OK_BYTES
        } catch (e: SecurityException) {
            log("bridge: notify denied: ${e.message}")
            errBytes("notify_denied")
        }
    }

    private fun handleOpenUrl(payload: ByteArray): ByteArray {
        val urlText = decodeCleanUtf8(payload).trim()
        val uri = parseAllowedWebUri(urlText) ?: return errBytes("blocked_url")
        val intent = Intent(Intent.ACTION_VIEW, uri).apply { addFlags(Intent.FLAG_ACTIVITY_NEW_TASK) }
        return try {
            context.startActivity(intent)
            OK_BYTES
        } catch (e: ActivityNotFoundException) {
            log("bridge: no handler for url: ${e.message}")
            errBytes("no_activity")
        } catch (e: SecurityException) {
            log("bridge: url launch denied: ${e.message}")
            errBytes("security_error")
        }
    }

    companion object {
        private const val TAG = "CaracalBridge"
        private const val PORTAL_CHANNEL_ID = "caracal_portal_notify"
        private const val DEFAULT_NOTIFY_TITLE = "Caracal"
        private const val NOTIFY_ID_BASE = 2000
        private const val HEX_RADIX = 16
        private val OK_BYTES = "ok".toByteArray(Charsets.UTF_8)

        private fun errBytes(code: String): ByteArray = "err:$code".toByteArray(Charsets.UTF_8)

        private fun decodeCleanUtf8(payload: ByteArray): String =
            String(payload, Charsets.UTF_8).trimEnd('\u0000')

        private fun splitPair(text: String, delimiter: Char, defaultFirst: String): Pair<String, String> {
            val idx = text.indexOf(delimiter)
            return if (idx >= 0) {
                text.substring(0, idx) to text.substring(idx + 1)
            } else {
                defaultFirst to text
            }
        }

        internal fun parseAllowedWebUri(rawUrl: String): Uri? {
            val lower = rawUrl.lowercase()
            val hasAllowedPrefix = lower.startsWith("http://") || lower.startsWith("https://")
            val parsed = if (hasAllowedPrefix) rawUrl.toUri() else null
            val scheme = parsed?.scheme?.lowercase()
            return if (scheme == "http" || scheme == "https") parsed else null
        }
    }
}

private fun queryCameraDeviceCount(context: Context, log: (String) -> Unit): Int {
    val manager = context.getSystemService(CameraManager::class.java) ?: return 0
    return try {
        manager.cameraIdList.size
    } catch (e: CameraAccessException) {
        log("bridge: CameraManager access error: ${e.message}")
        0
    } catch (e: SecurityException) {
        log("bridge: Camera permission unavailable: ${e.message}")
        0
    } catch (e: IllegalArgumentException) {
        log("bridge: CameraManager query error: ${e.message}")
        0
    }
}

private object PortalSecretHelper {
    private val OK_BYTES = "ok".toByteArray(Charsets.UTF_8)

    fun put(secretStore: SecretStore, payload: ByteArray): ByteArray {
        val raw = String(payload, Charsets.UTF_8).trimEnd('\u0000')
        val sep =
            raw.indexOf('\u0000').takeIf { it >= 0 }
                ?: raw.indexOf('\n').takeIf { it >= 0 }
                ?: raw.indexOf('=')
        return if (sep <= 0) {
            "err:invalid_secret_payload".toByteArray(Charsets.UTF_8)
        } else {
            secretStore.put(raw.substring(0, sep), raw.substring(sep + 1))
            OK_BYTES
        }
    }

    fun get(secretStore: SecretStore, payload: ByteArray): ByteArray {
        val key = String(payload, Charsets.UTF_8).trimEnd('\u0000')
        val value = if (key.isNotEmpty()) secretStore.get(key) else null
        return value?.toByteArray(Charsets.UTF_8) ?: ByteArray(0)
    }

    fun delete(secretStore: SecretStore, payload: ByteArray): ByteArray {
        val key = String(payload, Charsets.UTF_8).trimEnd('\u0000')
        return if (key.isNotEmpty() && secretStore.delete(key)) OK_BYTES else ByteArray(0)
    }
}

private object PortalPrintHelper {
    private val OK_BYTES = "ok".toByteArray(Charsets.UTF_8)

    fun printPdf(context: Context, payload: ByteArray, log: (String) -> Unit): ByteArray {
        val pdfFile =
            if (payload.isNotEmpty()) {
                log("bridge: print PDF requested bytes=${payload.size}")
                writePdfTemp(context, payload, log)
            } else {
                null
            }
        return when {
            payload.isEmpty() -> "err:empty_pdf".toByteArray(Charsets.UTF_8)
            pdfFile == null -> "err:print_write_failed".toByteArray(Charsets.UTF_8)
            else -> {
                val activity = ForegroundActivityTracker.get()
                activity?.runOnUiThread {
                    val pm = activity.getSystemService(PrintManager::class.java)
                    pm?.print("Caracal Document", PdfFilePrintAdapter(pdfFile), null)
                }
                OK_BYTES
            }
        }
    }

    private fun writePdfTemp(context: Context, payload: ByteArray, log: (String) -> Unit): File? =
        try {
            File(context.cacheDir, "caracal-print-${System.currentTimeMillis()}.pdf").apply {
                writeBytes(payload)
            }
        } catch (e: IOException) {
            log("bridge: print PDF write failed: ${e.message}")
            null
        }

    private class PdfFilePrintAdapter(private val pdfFile: File) : PrintDocumentAdapter() {
        override fun onLayout(
            oldAttributes: PrintAttributes?,
            newAttributes: PrintAttributes?,
            cancellationSignal: CancellationSignal?,
            callback: LayoutResultCallback?,
            extras: Bundle?,
        ) {
            if (cancellationSignal?.isCanceled == true) {
                callback?.onLayoutCancelled()
            } else {
                val info =
                    PrintDocumentInfo.Builder(pdfFile.name)
                        .setContentType(PrintDocumentInfo.CONTENT_TYPE_DOCUMENT)
                        .build()
                callback?.onLayoutFinished(info, true)
            }
        }

        override fun onWrite(
            pages: Array<out PageRange>?,
            destination: ParcelFileDescriptor?,
            cancellationSignal: CancellationSignal?,
            callback: WriteResultCallback?,
        ) {
            val fd = destination ?: return
            try {
                FileInputStream(pdfFile).use { input ->
                    FileOutputStream(fd.fileDescriptor).use { output -> input.copyTo(output) }
                }
                callback?.onWriteFinished(arrayOf(PageRange.ALL_PAGES))
            } catch (e: IOException) {
                callback?.onWriteFailed(e.message)
            }
        }

        override fun onFinish() {
            pdfFile.delete()
        }
    }
}
