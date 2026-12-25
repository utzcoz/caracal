package dev.caracal.gpu

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.os.DeadObjectException
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.Parcel
import android.os.RemoteException
import android.util.Log
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference

class GpuServiceClient(
    context: Context,
    private val onStateChanged: ((GpuClientState) -> Unit)? = null,
) {
    data class GpuClientState(
        val connected: Boolean,
        val deathCount: Int,
        val softwareFallback: Boolean,
    )

    private val appContext = context.applicationContext
    private val mainHandler = Handler(Looper.getMainLooper())
    private val binderRef = AtomicReference<IBinder?>(null)
    private val bound = AtomicBoolean(false)
    private val wantsBinding = AtomicBoolean(false)
    private val deaths = AtomicInteger(0)

    private val deathRecipient = IBinder.DeathRecipient { handleBinderDied() }

    private val connection =
        object : ServiceConnection {
            override fun onServiceConnected(name: ComponentName?, service: IBinder?) {
                if (service == null) {
                    return
                }
                try {
                    service.linkToDeath(deathRecipient, 0)
                } catch (e: RemoteException) {
                    Log.w(TAG, "linkToDeath failed: ${e.message}")
                    handleBinderDied()
                    return
                }
                binderRef.set(service)
                onStateChanged?.invoke(currentState())
                Log.i(TAG, "Connected to CaracalGpuService")
            }

            override fun onServiceDisconnected(name: ComponentName?) {
                binderRef.set(null)
                onStateChanged?.invoke(currentState())
            }
        }

    val deathCount: Int
        get() = deaths.get()

    val softwareFallback: Boolean
        get() = deaths.get() >= SOFTWARE_FALLBACK_THRESHOLD

    val isConnected: Boolean
        get() = binderRef.get()?.isBinderAlive == true

    fun bind() {
        wantsBinding.set(true)
        val intent = Intent(appContext, CaracalGpuService::class.java)
        try {
            val ok = appContext.bindService(intent, connection, Context.BIND_AUTO_CREATE)
            bound.set(ok)
            if (!ok) {
                Log.w(TAG, "bindService returned false for CaracalGpuService")
            }
        } catch (e: SecurityException) {
            Log.e(TAG, "SecurityException binding CaracalGpuService: ${e.message}")
        } catch (e: IllegalStateException) {
            Log.e(TAG, "IllegalStateException binding CaracalGpuService: ${e.message}")
        }
    }

    fun unbind() {
        wantsBinding.set(false)
        mainHandler.removeCallbacksAndMessages(null)
        unlinkCurrentBinder()
        if (bound.compareAndSet(true, false)) {
            try {
                appContext.unbindService(connection)
            } catch (e: IllegalArgumentException) {
                Log.w(TAG, "unbindService ignored: ${e.message}")
            }
        }
        onStateChanged?.invoke(currentState())
    }

    fun getPid(): Int = transact(CaracalGpuService.TRANSACT_GET_PID) { it.readInt() } ?: -1

    fun getActiveClients(): Int =
        transact(CaracalGpuService.TRANSACT_GET_ACTIVE_CLIENTS) { it.readInt() } ?: 0

    fun getSummary(): String =
        transact(CaracalGpuService.TRANSACT_GET_SUMMARY) { it.readString().orEmpty() } ?: FALLBACK_SUMMARY

    fun getRequestCount(): Long =
        transact(CaracalGpuService.TRANSACT_GET_REQUEST_COUNT) { it.readLong() } ?: 0L

    fun simulateCrashForTest() {
        transact(CaracalGpuService.TRANSACT_SIMULATE_CRASH) { true }
    }

    private fun currentState(): GpuClientState =
        GpuClientState(
            connected = isConnected,
            deathCount = deaths.get(),
            softwareFallback = softwareFallback,
        )

    private fun handleBinderDied() {
        unlinkCurrentBinder()
        val count = deaths.incrementAndGet()
        val fallback = count >= SOFTWARE_FALLBACK_THRESHOLD
        Log.w(TAG, "CaracalGpuService binder died (deathCount=$count softwareFallback=$fallback)")
        onStateChanged?.invoke(currentState())
        if (wantsBinding.get()) {
            mainHandler.postDelayed(
                {
                    if (bound.compareAndSet(true, false)) {
                        try {
                            appContext.unbindService(connection)
                        } catch (e: IllegalArgumentException) {
                            Log.w(TAG, "rebind unbindService ignored: ${e.message}")
                        }
                    }
                    if (wantsBinding.get()) {
                        bind()
                    }
                },
                REBIND_DELAY_MS,
            )
        }
    }

    private fun unlinkCurrentBinder() {
        val current = binderRef.getAndSet(null) ?: return
        try {
            current.unlinkToDeath(deathRecipient, 0)
        } catch (e: NoSuchElementException) {
            Log.d(TAG, "DeathRecipient already unlinked: ${e.message}")
        }
    }

    private fun <T> transact(code: Int, reader: (Parcel) -> T): T? {
        val binder = binderRef.get() ?: return null
        val data = Parcel.obtain()
        val reply = Parcel.obtain()
        return try {
            data.writeInterfaceToken(CaracalGpuService.INTERFACE_DESCRIPTOR)
            if (!binder.transact(code, data, reply, 0)) {
                null
            } else {
                reply.readException()
                reader(reply)
            }
        } catch (e: DeadObjectException) {
            Log.w(TAG, "GPU service died during transact($code): ${e.message}")
            null
        } catch (e: RemoteException) {
            Log.w(TAG, "RemoteException during transact($code): ${e.message}")
            null
        } finally {
            reply.recycle()
            data.recycle()
        }
    }

    companion object {
        private const val TAG = "CaracalGpu"
        private const val SOFTWARE_FALLBACK_THRESHOLD = 3
        private const val REBIND_DELAY_MS = 250L
        private const val FALLBACK_SUMMARY = "unavailable"
    }
}
