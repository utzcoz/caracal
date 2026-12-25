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
import android.util.Log
import dev.caracal.protocol.CaracalBridgesNative
import dev.caracal.protocol.CaracalProto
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

    val isCameraActive: Boolean
        get() = cameraActive.get()

    val cameraSessionCount: Int
        get() = cameraSessions.get()

    override fun onCameraOpen(width: Int, height: Int, format: Int) {
        val count = queryCameraCount()
        val session = cameraSessions.incrementAndGet()
        cameraActive.set(true)
        val fmtHex = format.toString(HEX_RADIX)
        log("bridge: camera open session=$session ${width}x$height fmt=0x$fmtHex cams=$count")
    }

    override fun onCameraClose() {
        cameraActive.set(false)
        log("bridge: camera closed active=false sessions=${cameraSessions.get()}")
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
                    .put("name", device.deviceName ?: "")
            array.put(item)
        }
        return array.toString()
    }

    override fun onPortalRequest(op: Int, payload: ByteArray): ByteArray =
        when (op) {
            CaracalProto.PORTAL_OP_NOTIFY -> handleNotify(payload)
            CaracalProto.PORTAL_OP_SECRET_PUT -> handleSecretPut(payload)
            CaracalProto.PORTAL_OP_SECRET_GET -> handleSecretGet(payload)
            CaracalProto.PORTAL_OP_SECRET_DEL -> handleSecretDel(payload)
            CaracalProto.PORTAL_OP_OPEN_URL -> handleOpenUrl(payload)
            CaracalProto.PORTAL_OP_PRINT_PDF -> {
                log("bridge: print PDF requested bytes=${payload.size}")
                if (payload.isNotEmpty()) OK_BYTES else errBytes("empty_pdf")
            }
            CaracalProto.PORTAL_OP_SCREENCAST_START -> {
                ScreencastService.start(context)
                OK_BYTES
            }
            CaracalProto.PORTAL_OP_SCREENCAST_STOP -> {
                ScreencastService.stop(context)
                OK_BYTES
            }
            else -> errBytes("unsupported_op:$op")
        }

    private fun handleNotify(payload: ByteArray): ByteArray {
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

    private fun handleSecretPut(payload: ByteArray): ByteArray {
        val raw = String(payload, Charsets.UTF_8).trimEnd('\u0000')
        val sep =
            raw.indexOf('\u0000').takeIf { it >= 0 }
                ?: raw.indexOf('\n').takeIf { it >= 0 }
                ?: raw.indexOf('=')
        return if (sep <= 0) {
            errBytes("invalid_secret_payload")
        } else {
            val key = raw.substring(0, sep)
            val value = raw.substring(sep + 1)
            secretStore.put(key, value)
            OK_BYTES
        }
    }

    private fun handleSecretGet(payload: ByteArray): ByteArray {
        val key = decodeCleanUtf8(payload)
        val value = if (key.isNotEmpty()) secretStore.get(key) else null
        return value?.toByteArray(Charsets.UTF_8) ?: ByteArray(0)
    }

    private fun handleSecretDel(payload: ByteArray): ByteArray {
        val key = decodeCleanUtf8(payload)
        return if (key.isNotEmpty() && secretStore.delete(key)) OK_BYTES else ByteArray(0)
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

    private fun queryCameraCount(): Int {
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
            val parsed = if (hasAllowedPrefix) Uri.parse(rawUrl) else null
            val scheme = parsed?.scheme?.lowercase()
            return if (scheme == "http" || scheme == "https") parsed else null
        }
    }
}
