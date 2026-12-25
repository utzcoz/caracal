package dev.caracal.app

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.os.DeadObjectException
import android.os.IBinder
import android.os.Parcel
import android.os.RemoteException
import android.util.Log
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

internal class SlotManager(
    private val context: Context,
) {
    private class SlotEntry(
        val slotId: Int,
        val connection: ServiceConnection,
        val connectedLatch: CountDownLatch = CountDownLatch(1),
        @Volatile var binder: IBinder? = null,
        @Volatile var deathRecipient: IBinder.DeathRecipient? = null,
        @Volatile var pid: Int = INVALID_PID,
    )

    private val entries = ConcurrentHashMap<Int, SlotEntry>()
    private val crashCounts = Array(SLOT_COUNT) { AtomicInteger(0) }

    fun bindSlot(slotId: Int): Boolean {
        val existing = if (slotId in 0 until SLOT_COUNT) entries[slotId] else null
        return when {
            slotId !in 0 until SLOT_COUNT -> false
            existing != null && existing.pid > 0 -> true
            else -> performBind(slotId)
        }
    }

    private fun performBind(slotId: Int): Boolean {
        val latch = CountDownLatch(1)
        lateinit var entry: SlotEntry
        val connection =
            object : ServiceConnection {
                override fun onServiceConnected(name: ComponentName?, service: IBinder?) {
                    handleConnected(entry, service)
                }

                override fun onServiceDisconnected(name: ComponentName?) {
                    entry.binder = null
                    entry.pid = INVALID_PID
                    Log.w(TAG, "Slot $slotId disconnected")
                }
            }
        entry = SlotEntry(slotId = slotId, connection = connection, connectedLatch = latch)
        entries[slotId] = entry

        val intent = Intent(context, SLOT_SERVICE_CLASSES[slotId])
        val bound = context.bindService(intent, connection, Context.BIND_AUTO_CREATE)
        if (!bound) {
            entries.remove(slotId)
            Log.w(TAG, "bindService returned false for slot $slotId")
        }
        return bound
    }

    fun awaitSlotPid(slotId: Int, timeoutMs: Long = DEFAULT_BIND_TIMEOUT_MS): Int {
        val entry = entries[slotId] ?: return INVALID_PID
        val connected =
            try {
                entry.connectedLatch.await(timeoutMs, TimeUnit.MILLISECONDS)
            } catch (_: InterruptedException) {
                Thread.currentThread().interrupt()
                false
            }
        return if (connected) entry.pid else INVALID_PID
    }

    fun getSlotPid(slotId: Int): Int = entries[slotId]?.pid ?: INVALID_PID

    fun getSlotCrashCount(slotId: Int): Int =
        if (slotId in 0 until SLOT_COUNT) crashCounts[slotId].get() else 0

    fun activeSlots(): Map<Int, Int> =
        entries.entries.filter { it.value.pid > 0 }.associate { it.key to it.value.pid }

    fun unbindSlot(slotId: Int) {
        val entry = entries.remove(slotId) ?: return
        val binder = entry.binder
        val recipient = entry.deathRecipient
        if (binder != null && recipient != null) {
            try {
                binder.unlinkToDeath(recipient, 0)
            } catch (e: NoSuchElementException) {
                Log.d(TAG, "Slot $slotId death recipient already removed: ${e.message}")
            }
        }
        entry.binder = null
        entry.deathRecipient = null
        entry.pid = INVALID_PID
        try {
            context.unbindService(entry.connection)
        } catch (e: IllegalArgumentException) {
            Log.w(TAG, "unbindService failed for slot $slotId: ${e.message}")
        }
    }

    fun unbindAll() {
        val ids = entries.keys.toList()
        ids.forEach { unbindSlot(it) }
    }

    private fun handleConnected(entry: SlotEntry, service: IBinder?) {
        entry.binder = service
        if (service != null) {
            val recipient = IBinder.DeathRecipient {
                val count = crashCounts[entry.slotId].incrementAndGet()
                entry.pid = INVALID_PID
                entry.binder = null
                Log.w(TAG, "Slot ${entry.slotId} binder died (crashCount=$count)")
            }
            entry.deathRecipient = recipient
            try {
                service.linkToDeath(recipient, 0)
            } catch (e: RemoteException) {
                Log.w(TAG, "linkToDeath failed for slot ${entry.slotId}: ${e.message}")
            }
            entry.pid = querySlotInt(service, CaracalSlotService.TRANSACT_GET_PID)
            val reportedId = querySlotInt(service, CaracalSlotService.TRANSACT_GET_SLOT_ID)
            Log.i(TAG, "Slot ${entry.slotId} connected pid=${entry.pid} reportedSlot=$reportedId")
        }
        entry.connectedLatch.countDown()
    }

    private fun querySlotInt(binder: IBinder, code: Int): Int {
        val data = Parcel.obtain()
        val reply = Parcel.obtain()
        return try {
            data.writeInterfaceToken(CaracalSlotService.INTERFACE_DESCRIPTOR)
            binder.transact(code, data, reply, 0)
            reply.readException()
            reply.readInt()
        } catch (e: DeadObjectException) {
            Log.w(TAG, "Slot transact dead object: ${e.message}")
            INVALID_PID
        } catch (e: RemoteException) {
            Log.w(TAG, "Slot transact remote error: ${e.message}")
            INVALID_PID
        } catch (e: SecurityException) {
            Log.w(TAG, "Slot transact security error: ${e.message}")
            INVALID_PID
        } finally {
            reply.recycle()
            data.recycle()
        }
    }

    companion object {
        private const val TAG = "Caracal"
        const val SLOT_COUNT = 16
        const val INVALID_PID = -1
        private const val DEFAULT_BIND_TIMEOUT_MS = 5_000L

        private val SLOT_SERVICE_CLASSES: List<Class<out CaracalSlotService>> =
            listOf(
                CaracalSlot0Service::class.java,
                CaracalSlot1Service::class.java,
                CaracalSlot2Service::class.java,
                CaracalSlot3Service::class.java,
                CaracalSlot4Service::class.java,
                CaracalSlot5Service::class.java,
                CaracalSlot6Service::class.java,
                CaracalSlot7Service::class.java,
                CaracalSlot8Service::class.java,
                CaracalSlot9Service::class.java,
                CaracalSlot10Service::class.java,
                CaracalSlot11Service::class.java,
                CaracalSlot12Service::class.java,
                CaracalSlot13Service::class.java,
                CaracalSlot14Service::class.java,
                CaracalSlot15Service::class.java,
            )
    }
}
