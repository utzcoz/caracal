package dev.caracal.app

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.os.DeadObjectException
import android.os.IBinder
import android.os.Looper
import android.os.Parcel
import android.os.RemoteException
import android.util.Log
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

internal class SlotManager(
    context: Context,
) {
    private val appContext = context.applicationContext

    internal class SlotEntry(
        val slotId: Int,
        val connection: ServiceConnection,
        val connectedLatch: CountDownLatch = CountDownLatch(1),
        @Volatile var binder: IBinder? = null,
        @Volatile var deathRecipient: IBinder.DeathRecipient? = null,
        @Volatile var pid: Int = INVALID_PID,
    )

    private val entries = ConcurrentHashMap<Int, SlotEntry>()
    private val crashCounts = Array(SLOT_COUNT) { AtomicInteger(0) }
    private val nextSlot = AtomicInteger(0)

    fun bindSlot(slotId: Int): Boolean {
        val existing = if (slotId in 0 until SLOT_COUNT) entries[slotId] else null
        return when {
            slotId !in 0 until SLOT_COUNT -> false
            existing != null && existing.pid > 0 -> true
            else -> SlotBinderClient.performBind(appContext, slotId, entries, crashCounts[slotId])
        }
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

    fun allocateSlot(): Int {
        val idle =
            (0 until SLOT_COUNT).firstOrNull { id ->
                val entry = entries[id]
                entry == null || entry.pid <= 0 || !isSlotRunning(id)
            }
        return idle ?: (nextSlot.getAndIncrement() and Int.MAX_VALUE) % SLOT_COUNT
    }

    fun isSlotRunning(slotId: Int): Boolean {
        val binder = entries[slotId]?.binder ?: return false
        return SlotBinderClient.queryInt(binder, CaracalSlotService.TRANSACT_IS_RUNNING) == 1
    }

    fun launchInSlot(
        slotId: Int,
        argv: List<String>,
        env: Map<String, String>,
        workDir: File,
        logPrefix: String,
    ): Boolean {
        val offMain = Looper.myLooper() != Looper.getMainLooper()
        val ready = offMain && bindSlot(slotId) && awaitSlotPid(slotId, LAUNCH_BIND_TIMEOUT_MS) > 0
        val binder = if (ready) entries[slotId]?.binder else null
        return binder != null && SlotBinderClient.launchProcess(binder, argv, env, workDir, logPrefix)
    }

    fun stopSlot(slotId: Int) {
        entries[slotId]?.binder?.let { binder ->
            SlotBinderClient.queryInt(binder, CaracalSlotService.TRANSACT_STOP_PROCESS)
        }
        unbindSlot(slotId)
    }

    fun unbindSlot(slotId: Int) {
        val entry = entries.remove(slotId) ?: return
        SlotBinderClient.detachEntry(appContext, entry)
    }

    fun unbindAll() {
        entries.keys.toList().forEach { stopSlot(it) }
    }

    companion object {
        internal const val TAG = "Caracal"
        const val SLOT_COUNT = 16
        const val INVALID_PID = -1
        private const val DEFAULT_BIND_TIMEOUT_MS = 5_000L
        private const val LAUNCH_BIND_TIMEOUT_MS = 2_000L

        internal val SLOT_SERVICE_CLASSES: List<Class<out CaracalSlotService>> =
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

private object SlotBinderClient {
    private const val TAG = "Caracal"

    fun performBind(
        context: Context,
        slotId: Int,
        entries: ConcurrentHashMap<Int, SlotManager.SlotEntry>,
        crashCount: AtomicInteger,
    ): Boolean {
        val latch = CountDownLatch(1)
        lateinit var entry: SlotManager.SlotEntry
        val connection =
            object : ServiceConnection {
                override fun onServiceConnected(name: ComponentName?, service: IBinder?) {
                    handleConnected(entry, service, crashCount)
                }

                override fun onServiceDisconnected(name: ComponentName?) {
                    entry.binder = null
                    entry.pid = SlotManager.INVALID_PID
                    Log.w(TAG, "Slot $slotId disconnected")
                }
            }
        entry = SlotManager.SlotEntry(slotId = slotId, connection = connection, connectedLatch = latch)
        entries[slotId] = entry

        val intent = Intent(context, SlotManager.SLOT_SERVICE_CLASSES[slotId])
        val bound = context.bindService(intent, connection, Context.BIND_AUTO_CREATE)
        if (!bound) {
            entries.remove(slotId)
            Log.w(TAG, "bindService returned false for slot $slotId")
        }
        return bound
    }

    fun handleConnected(entry: SlotManager.SlotEntry, service: IBinder?, crashCount: AtomicInteger) {
        entry.binder = service
        if (service != null) {
            val recipient = IBinder.DeathRecipient {
                val count = crashCount.incrementAndGet()
                entry.pid = SlotManager.INVALID_PID
                entry.binder = null
                Log.w(TAG, "Slot ${entry.slotId} binder died (crashCount=$count)")
            }
            entry.deathRecipient = recipient
            try {
                service.linkToDeath(recipient, 0)
            } catch (e: RemoteException) {
                Log.w(TAG, "linkToDeath failed for slot ${entry.slotId}: ${e.message}")
            }
            entry.pid = queryInt(service, CaracalSlotService.TRANSACT_GET_PID)
            val reportedId = queryInt(service, CaracalSlotService.TRANSACT_GET_SLOT_ID)
            Log.i(TAG, "Slot ${entry.slotId} connected pid=${entry.pid} reportedSlot=$reportedId")
        }
        entry.connectedLatch.countDown()
    }

    fun detachEntry(context: Context, entry: SlotManager.SlotEntry) {
        val binder = entry.binder
        val recipient = entry.deathRecipient
        if (binder != null && recipient != null) {
            try {
                binder.unlinkToDeath(recipient, 0)
            } catch (e: NoSuchElementException) {
                Log.d(TAG, "Slot ${entry.slotId} death recipient already removed: ${e.message}")
            }
        }
        entry.binder = null
        entry.deathRecipient = null
        entry.pid = SlotManager.INVALID_PID
        try {
            context.unbindService(entry.connection)
        } catch (e: IllegalArgumentException) {
            Log.w(TAG, "unbindService failed for slot ${entry.slotId}: ${e.message}")
        }
    }

    fun queryInt(binder: IBinder, code: Int): Int {
        val data = Parcel.obtain()
        val reply = Parcel.obtain()
        return try {
            data.writeInterfaceToken(CaracalSlotService.INTERFACE_DESCRIPTOR)
            binder.transact(code, data, reply, 0)
            reply.readException()
            reply.readInt()
        } catch (e: DeadObjectException) {
            Log.w(TAG, "Slot transact dead object: ${e.message}")
            SlotManager.INVALID_PID
        } catch (e: RemoteException) {
            Log.w(TAG, "Slot transact remote error: ${e.message}")
            SlotManager.INVALID_PID
        } catch (e: SecurityException) {
            Log.w(TAG, "Slot transact security error: ${e.message}")
            SlotManager.INVALID_PID
        } finally {
            reply.recycle()
            data.recycle()
        }
    }

    fun launchProcess(
        binder: IBinder,
        argv: List<String>,
        env: Map<String, String>,
        workDir: File,
        logPrefix: String,
    ): Boolean {
        val data = Parcel.obtain()
        val reply = Parcel.obtain()
        val keys = env.keys.toTypedArray()
        val vals = keys.map { env[it].orEmpty() }.toTypedArray()
        return try {
            data.writeInterfaceToken(CaracalSlotService.INTERFACE_DESCRIPTOR)
            data.writeStringArray(argv.toTypedArray())
            data.writeStringArray(keys)
            data.writeStringArray(vals)
            data.writeString(workDir.absolutePath)
            data.writeString(logPrefix)
            binder.transact(CaracalSlotService.TRANSACT_LAUNCH_PROCESS, data, reply, 0)
            reply.readException()
            reply.readInt() == 1
        } catch (e: DeadObjectException) {
            Log.w(TAG, "Slot launch dead object: ${e.message}")
            false
        } catch (e: RemoteException) {
            Log.w(TAG, "Slot launch remote error: ${e.message}")
            false
        } catch (e: SecurityException) {
            Log.w(TAG, "Slot launch security error: ${e.message}")
            false
        } finally {
            reply.recycle()
            data.recycle()
        }
    }
}
