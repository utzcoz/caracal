package dev.caracal.app

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.os.DeadObjectException
import android.os.IBinder
import android.os.Parcel
import android.os.RemoteException
import dev.caracal.gpu.CaracalGpuService
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference

internal class CaracalGpuBridge(
    context: Context,
    private val log: (String) -> Unit,
) {
    private val appContext = context.applicationContext
    private val binderRef = AtomicReference<IBinder?>(null)
    private val deathCounter = AtomicInteger(0)

    @Volatile private var connectedLatch = CountDownLatch(1)

    @Volatile private var deathLatch = CountDownLatch(1)

    @Volatile private var bound = false

    @Volatile private var deathRecipient: IBinder.DeathRecipient? = null

    val deathCount: Int
        get() = deathCounter.get()

    private val connection =
        object : ServiceConnection {
            override fun onServiceConnected(name: ComponentName?, service: IBinder?) {
                binderRef.set(service)
                if (service != null) {
                    val recipient = IBinder.DeathRecipient {
                        val count = deathCounter.incrementAndGet()
                        binderRef.set(null)
                        log("GpuBridge: :gpu binderDied (deathCount=$count)")
                        deathLatch.countDown()
                    }
                    deathRecipient = recipient
                    try {
                        service.linkToDeath(recipient, 0)
                    } catch (e: RemoteException) {
                        log("GpuBridge: linkToDeath failed: ${e.message}")
                    }
                }
                connectedLatch.countDown()
            }

            override fun onServiceDisconnected(name: ComponentName?) {
                binderRef.set(null)
                deathLatch.countDown()
                log("GpuBridge: :gpu onServiceDisconnected")
            }
        }

    fun bind(): Boolean {
        connectedLatch = CountDownLatch(1)
        deathLatch = CountDownLatch(1)
        val intent = Intent().apply { component = ComponentName(appContext, GPU_SERVICE_CLASS) }
        val ok = appContext.bindService(intent, connection, Context.BIND_AUTO_CREATE)
        bound = ok
        if (!ok) {
            log("GpuBridge: bindService returned false for $GPU_SERVICE_CLASS")
        }
        return ok
    }

    fun unbind() {
        val current = binderRef.getAndSet(null)
        val recipient = deathRecipient
        deathRecipient = null
        if (current != null && recipient != null) {
            try {
                current.unlinkToDeath(recipient, 0)
            } catch (_: NoSuchElementException) {
                // Recipient already removed after remote process death.
            }
        }
        if (bound) {
            bound = false
            try {
                appContext.unbindService(connection)
            } catch (e: IllegalArgumentException) {
                log("GpuBridge: unbindService ignored: ${e.message}")
            }
        }
    }

    fun awaitConnected(timeoutMs: Long): Boolean =
        try {
            connectedLatch.await(timeoutMs, TimeUnit.MILLISECONDS) && binderRef.get() != null
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
            false
        }

    fun awaitDeath(timeoutMs: Long): Boolean =
        try {
            deathLatch.await(timeoutMs, TimeUnit.MILLISECONDS)
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
            false
        }

    fun getPid(): Int = transact(TRANSACT_GET_PID) { it.readInt() } ?: INVALID_PID

    fun getSummary(): String = transact(TRANSACT_GET_SUMMARY) { it.readString().orEmpty() }.orEmpty()

    fun getRequestCount(): Long = transact(TRANSACT_GET_REQUEST_COUNT) { it.readLong() } ?: 0L

    fun getActiveClients(): Int = transact(TRANSACT_GET_ACTIVE_CLIENTS) { it.readInt() } ?: 0

    fun simulateCrash() {
        val binder = binderRef.get() ?: return
        val data = Parcel.obtain()
        val reply = Parcel.obtain()
        try {
            data.writeInterfaceToken(INTERFACE_DESCRIPTOR)
            binder.transact(TRANSACT_SIMULATE_CRASH, data, reply, 0)
        } catch (_: DeadObjectException) {
            log("GpuBridge: :gpu exited during simulated crash (DeadObjectException)")
        } catch (e: RemoteException) {
            log("GpuBridge: simulateCrash remote exception: ${e.message}")
        } finally {
            reply.recycle()
            data.recycle()
        }
    }

    private fun <T> transact(code: Int, reader: (Parcel) -> T): T? {
        val binder = binderRef.get() ?: return null
        val data = Parcel.obtain()
        val reply = Parcel.obtain()
        return try {
            data.writeInterfaceToken(INTERFACE_DESCRIPTOR)
            binder.transact(code, data, reply, 0)
            reply.readException()
            reader(reply)
        } catch (e: DeadObjectException) {
            log("GpuBridge: :gpu transact code=$code dead object: ${e.message}")
            null
        } catch (e: RemoteException) {
            log("GpuBridge: :gpu transact code=$code failed: ${e.message}")
            null
        } catch (e: SecurityException) {
            log("GpuBridge: :gpu transact code=$code denied: ${e.message}")
            null
        } finally {
            reply.recycle()
            data.recycle()
        }
    }

    companion object {
        const val GPU_SERVICE_CLASS = "dev.caracal.gpu.CaracalGpuService"
        const val INTERFACE_DESCRIPTOR = CaracalGpuService.INTERFACE_DESCRIPTOR
        const val TRANSACT_GET_PID = CaracalGpuService.TRANSACT_GET_PID
        const val TRANSACT_GET_SUMMARY = CaracalGpuService.TRANSACT_GET_SUMMARY
        const val TRANSACT_GET_REQUEST_COUNT = CaracalGpuService.TRANSACT_GET_REQUEST_COUNT
        const val TRANSACT_GET_ACTIVE_CLIENTS = CaracalGpuService.TRANSACT_GET_ACTIVE_CLIENTS
        const val TRANSACT_SIMULATE_CRASH = CaracalGpuService.TRANSACT_SIMULATE_CRASH
        const val INVALID_PID = -1
    }
}
