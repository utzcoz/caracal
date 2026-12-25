package dev.caracal.gpu

import android.app.Service
import android.content.Intent
import android.os.Binder
import android.os.IBinder
import android.os.Parcel
import android.os.Process
import android.util.Log
import java.io.File
import java.util.concurrent.atomic.AtomicBoolean

class CaracalGpuService : Service() {
    private val serverStarted = AtomicBoolean(false)
    private val hostBinder = GpuHostBinder()

    override fun onCreate() {
        super.onCreate()
        startNativeServer()
    }

    override fun onBind(intent: Intent?): IBinder = hostBinder

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        startNativeServer()
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        if (serverStarted.compareAndSet(true, false)) {
            CaracalGpuNative.nativeStopGpuServer()
            Log.i(TAG, "Caracal GPU server stopped")
        }
        super.onDestroy()
    }

    private fun startNativeServer() {
        if (!serverStarted.compareAndSet(false, true)) {
            return
        }
        val capsDir = File(filesDir, CAPS_RELATIVE_PATH).apply { mkdirs() }
        val rc = CaracalGpuNative.nativeStartGpuServer(capsDir.absolutePath)
        if (rc != 0 && rc != EALREADY_RC) {
            serverStarted.set(false)
            Log.e(TAG, "nativeStartGpuServer failed rc=$rc dir=${capsDir.absolutePath}")
        } else {
            val summary = CaracalGpuNative.nativeGetGpuSummary()
            Log.i(TAG, "Caracal GPU server running pid=${Process.myPid()} rc=$rc summary=$summary")
        }
    }

    class GpuHostBinder : Binder() {
        override fun onTransact(code: Int, data: Parcel, reply: Parcel?, flags: Int): Boolean =
            when (code) {
                TRANSACT_GET_PID -> {
                    data.enforceInterface(INTERFACE_DESCRIPTOR)
                    reply?.writeNoException()
                    reply?.writeInt(Process.myPid())
                    true
                }
                TRANSACT_GET_SUMMARY -> {
                    data.enforceInterface(INTERFACE_DESCRIPTOR)
                    reply?.writeNoException()
                    reply?.writeString(CaracalGpuNative.nativeGetGpuSummary())
                    true
                }
                TRANSACT_GET_REQUEST_COUNT -> {
                    data.enforceInterface(INTERFACE_DESCRIPTOR)
                    reply?.writeNoException()
                    reply?.writeLong(CaracalGpuNative.nativeGetRequestCount())
                    true
                }
                TRANSACT_GET_ACTIVE_CLIENTS -> {
                    data.enforceInterface(INTERFACE_DESCRIPTOR)
                    reply?.writeNoException()
                    reply?.writeInt(CaracalGpuNative.nativeGetActiveClients())
                    true
                }
                TRANSACT_SIMULATE_CRASH -> {
                    data.enforceInterface(INTERFACE_DESCRIPTOR)
                    reply?.writeNoException()
                    Log.w(TAG, "Simulating GPU host crash pid=${Process.myPid()}")
                    Process.killProcess(Process.myPid())
                    true
                }
                else -> super.onTransact(code, data, reply, flags)
            }
    }

    companion object {
        const val TAG = "CaracalGpu"
        const val INTERFACE_DESCRIPTOR = "dev.caracal.gpu.IGpuHostService"
        const val CAPS_RELATIVE_PATH = "run/caps"
        const val TRANSACT_GET_PID = IBinder.FIRST_CALL_TRANSACTION
        const val TRANSACT_GET_SUMMARY = IBinder.FIRST_CALL_TRANSACTION + 1
        const val TRANSACT_GET_REQUEST_COUNT = IBinder.FIRST_CALL_TRANSACTION + 2
        const val TRANSACT_GET_ACTIVE_CLIENTS = IBinder.FIRST_CALL_TRANSACTION + 3
        const val TRANSACT_SIMULATE_CRASH = IBinder.FIRST_CALL_TRANSACTION + 4
        private const val EALREADY_RC = -114
    }
}
