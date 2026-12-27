package dev.caracal.app

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.hardware.usb.UsbDevice
import android.hardware.usb.UsbDeviceConnection
import android.hardware.usb.UsbManager
import dev.caracal.protocol.CaracalProto
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicInteger

internal class UsbBridgeHelper(
    private val context: Context,
) {
    private val connections = ConcurrentHashMap<Int, UsbDeviceConnection>()
    private val nextHandle = AtomicInteger(1)

    fun handleRequest(op: Int, devId: Int, epOrReq: Int, payload: ByteArray): ByteArray? =
        when (op) {
            CaracalProto.USB_OP_OPEN -> handleOpen(devId)
            CaracalProto.USB_OP_CLOSE -> handleClose(devId)
            CaracalProto.USB_OP_CONTROL -> handleControl(devId, payload)
            CaracalProto.USB_OP_BULK_IO -> handleBulk(devId, epOrReq, payload)
            else -> null
        }

    fun closeAll() {
        val entries = connections.values.toList()
        connections.clear()
        entries.forEach { it.close() }
    }

    private fun handleOpen(devId: Int): ByteArray {
        val manager = context.getSystemService(UsbManager::class.java)
        val device = manager?.let { findDevice(it, devId) }
        return when {
            manager == null -> errBytes("no_usb_manager")
            device == null -> errBytes("device_not_found")
            !manager.hasPermission(device) -> requestUsbPermission(manager, device)
            else -> openConnectedDevice(manager, device)
        }
    }

    private fun requestUsbPermission(manager: UsbManager, device: UsbDevice): ByteArray {
        val pi =
            PendingIntent.getBroadcast(
                context,
                device.deviceId,
                Intent(ACTION_USB_PERMISSION).setPackage(context.packageName),
                PendingIntent.FLAG_IMMUTABLE,
            )
        manager.requestPermission(device, pi)
        return errBytes("permission_requested")
    }

    private fun openConnectedDevice(manager: UsbManager, device: UsbDevice): ByteArray {
        val conn = manager.openDevice(device) ?: return errBytes("open_failed")
        if (device.interfaceCount > 0) {
            conn.claimInterface(device.getInterface(0), true)
        }
        val handle = nextHandle.getAndIncrement()
        connections[handle] = conn
        return ByteBuffer.allocate(INT_BYTES).order(ByteOrder.LITTLE_ENDIAN).putInt(handle).array()
    }

    private fun handleClose(handle: Int): ByteArray {
        val conn = connections.remove(handle)
        conn?.close()
        return OK_BYTES
    }

    private fun handleControl(handle: Int, payload: ByteArray): ByteArray {
        val conn = connections[handle]
        return when {
            conn == null -> errBytes("bad_handle")
            payload.size < CTRL_HDR_BYTES -> errBytes("short_control")
            else -> performControlTransfer(conn, payload)
        }
    }

    private fun performControlTransfer(conn: UsbDeviceConnection, payload: ByteArray): ByteArray {
        val buf = ByteBuffer.wrap(payload).order(ByteOrder.LITTLE_ENDIAN)
        val reqType = buf.get().toInt() and BYTE_MASK
        val request = buf.get().toInt() and BYTE_MASK
        val value = buf.short.toInt() and SHORT_MASK
        val index = buf.short.toInt() and SHORT_MASK
        val length = buf.short.toInt() and SHORT_MASK
        val data =
            if (length > 0 && (reqType and USB_DIR_IN) == 0) {
                payload.copyOfRange(CTRL_HDR_BYTES, payload.size.coerceAtMost(CTRL_HDR_BYTES + length))
            } else {
                ByteArray(length)
            }
        val transferred = conn.controlTransfer(reqType, request, value, index, data, data.size, TIMEOUT_MS)
        return when {
            transferred < 0 -> errBytes("control_failed")
            (reqType and USB_DIR_IN) != 0 -> data.copyOf(transferred)
            else -> OK_BYTES
        }
    }

    private fun handleBulk(handle: Int, epAddr: Int, payload: ByteArray): ByteArray {
        val conn = connections[handle] ?: return errBytes("bad_handle")
        val isIn = (epAddr and USB_DIR_IN) != 0
        return if (isIn) {
            val maxLen = parseRequestedLen(payload)
            val rx = ByteArray(maxLen)
            val rc = conn.bulkTransfer(null, rx, rx.size, TIMEOUT_MS)
            if (rc < 0) errBytes("bulk_in_unsupported") else rx.copyOf(rc)
        } else {
            val rc = conn.bulkTransfer(null, payload, payload.size, TIMEOUT_MS)
            if (rc < 0) errBytes("bulk_out_unsupported") else OK_BYTES
        }
    }

    private fun findDevice(manager: UsbManager, devId: Int): UsbDevice? =
        manager.deviceList.values.firstOrNull { it.deviceId == devId }
            ?: manager.deviceList.values.elementAtOrNull(devId)

    private fun parseRequestedLen(payload: ByteArray): Int =
        if (payload.size >= INT_BYTES) {
            ByteBuffer.wrap(payload)
                .order(ByteOrder.LITTLE_ENDIAN)
                .int
                .coerceIn(1, CaracalProto.CAMERA_MAX_WIDTH * CaracalProto.CAMERA_MAX_HEIGHT)
        } else {
            DEFAULT_BULK_LEN
        }

    companion object {
        const val ACTION_USB_PERMISSION = "dev.caracal.app.USB_PERMISSION"
        private const val INT_BYTES = 4
        private const val CTRL_HDR_BYTES = 8
        private const val BYTE_MASK = 0xFF
        private const val SHORT_MASK = 0xFFFF
        private const val USB_DIR_IN = 0x80
        private const val TIMEOUT_MS = 2_000
        private const val DEFAULT_BULK_LEN = 4096
        private val OK_BYTES = "ok".toByteArray(Charsets.UTF_8)

        private fun errBytes(code: String): ByteArray = "err:$code".toByteArray(Charsets.UTF_8)
    }
}
