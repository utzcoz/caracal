package dev.caracal.app

import android.app.Service
import android.content.Intent
import android.os.Binder
import android.os.IBinder
import android.os.Parcel
import android.os.Process as AndroidProcess
import android.util.Log
import java.io.File
import java.io.IOException
import java.util.concurrent.TimeUnit

abstract class CaracalSlotService(
    private val slotId: Int,
) : Service() {
    @Volatile private var activeProcess: Process? = null

    private val binder =
        object : Binder() {
            override fun onTransact(code: Int, data: Parcel, reply: Parcel?, flags: Int): Boolean =
                when (code) {
                    TRANSACT_GET_PID -> {
                        data.enforceInterface(INTERFACE_DESCRIPTOR)
                        reply?.writeNoException()
                        reply?.writeInt(AndroidProcess.myPid())
                        true
                    }
                    TRANSACT_GET_SLOT_ID -> {
                        data.enforceInterface(INTERFACE_DESCRIPTOR)
                        reply?.writeNoException()
                        reply?.writeInt(slotId)
                        true
                    }
                    TRANSACT_LAUNCH_PROCESS -> handleLaunch(data, reply)
                    TRANSACT_IS_RUNNING -> {
                        data.enforceInterface(INTERFACE_DESCRIPTOR)
                        reply?.writeNoException()
                        reply?.writeInt(if (activeProcess?.isAlive == true) 1 else 0)
                        true
                    }
                    TRANSACT_STOP_PROCESS -> {
                        data.enforceInterface(INTERFACE_DESCRIPTOR)
                        stopActiveProcess()
                        reply?.writeNoException()
                        reply?.writeInt(1)
                        true
                    }
                    else -> super.onTransact(code, data, reply, flags)
                }
        }

    override fun onBind(intent: Intent?): IBinder = binder

    override fun onDestroy() {
        stopActiveProcess()
        super.onDestroy()
    }

    private fun handleLaunch(data: Parcel, reply: Parcel?): Boolean {
        data.enforceInterface(INTERFACE_DESCRIPTOR)
        val argv = data.createStringArray()?.filterNotNull()?.toTypedArray() ?: emptyArray()
        val envKeys = data.createStringArray()?.filterNotNull()?.toTypedArray() ?: emptyArray()
        val envVals = data.createStringArray()?.filterNotNull()?.toTypedArray() ?: emptyArray()
        val workDir = data.readString().orEmpty()
        val logPrefix = data.readString().orEmpty().ifEmpty { "slot_$slotId" }
        val ok = startSlotProcess(argv, envKeys, envVals, workDir, logPrefix)
        reply?.writeNoException()
        reply?.writeInt(if (ok) 1 else 0)
        return true
    }

    private fun startSlotProcess(
        argv: Array<String>,
        envKeys: Array<String>,
        envVals: Array<String>,
        workDir: String,
        logPrefix: String,
    ): Boolean {
        stopActiveProcess()
        return if (argv.isEmpty()) {
            false
        } else {
            try {
                val pb = ProcessBuilder(argv.toList()).redirectErrorStream(true)
                val env = pb.environment()
                val pairCount = minOf(envKeys.size, envVals.size)
                for (i in 0 until pairCount) {
                    env[envKeys[i]] = envVals[i]
                }
                if (workDir.isNotEmpty()) {
                    pb.directory(File(workDir))
                }
                val proc = pb.start()
                activeProcess = proc
                streamProcessLogs(proc, logPrefix)
                true
            } catch (e: IOException) {
                Log.w(TAG, "Slot $slotId launch failed: ${e.message}")
                false
            } catch (e: SecurityException) {
                Log.w(TAG, "Slot $slotId launch denied: ${e.message}")
                false
            }
        }
    }

    private fun streamProcessLogs(proc: Process, logPrefix: String) {
        Thread(
                {
                    runCatching {
                        proc.inputStream.bufferedReader().useLines { lines ->
                            lines.forEach { line -> Log.i(TAG_STORE, "$logPrefix: $line") }
                        }
                    }
                },
                "CaracalSlot$slotId-Log",
            )
            .apply {
                isDaemon = true
                start()
            }
    }

    private fun stopActiveProcess() {
        val proc = activeProcess ?: return
        activeProcess = null
        proc.destroy()
        val exited =
            try {
                proc.waitFor(STOP_WAIT_MS, TimeUnit.MILLISECONDS)
            } catch (_: InterruptedException) {
                Thread.currentThread().interrupt()
                false
            }
        if (!exited && proc.isAlive) {
            proc.destroyForcibly()
        }
    }

    companion object {
        private const val TAG = "Caracal"
        private const val TAG_STORE = "CaracalStore"
        private const val STOP_WAIT_MS = 300L
        const val INTERFACE_DESCRIPTOR = "dev.caracal.app.ICaracalSlotService"
        const val TRANSACT_GET_PID = 1
        const val TRANSACT_GET_SLOT_ID = 2
        const val TRANSACT_LAUNCH_PROCESS = 3
        const val TRANSACT_IS_RUNNING = 4
        const val TRANSACT_STOP_PROCESS = 5
    }
}

private const val SLOT_INDEX_3 = 3
private const val SLOT_INDEX_4 = 4
private const val SLOT_INDEX_5 = 5
private const val SLOT_INDEX_6 = 6
private const val SLOT_INDEX_7 = 7
private const val SLOT_INDEX_8 = 8
private const val SLOT_INDEX_9 = 9
private const val SLOT_INDEX_10 = 10
private const val SLOT_INDEX_11 = 11
private const val SLOT_INDEX_12 = 12
private const val SLOT_INDEX_13 = 13
private const val SLOT_INDEX_14 = 14
private const val SLOT_INDEX_15 = 15

class CaracalSlot0Service : CaracalSlotService(0)

class CaracalSlot1Service : CaracalSlotService(1)

class CaracalSlot2Service : CaracalSlotService(2)

class CaracalSlot3Service : CaracalSlotService(SLOT_INDEX_3)

class CaracalSlot4Service : CaracalSlotService(SLOT_INDEX_4)

class CaracalSlot5Service : CaracalSlotService(SLOT_INDEX_5)

class CaracalSlot6Service : CaracalSlotService(SLOT_INDEX_6)

class CaracalSlot7Service : CaracalSlotService(SLOT_INDEX_7)

class CaracalSlot8Service : CaracalSlotService(SLOT_INDEX_8)

class CaracalSlot9Service : CaracalSlotService(SLOT_INDEX_9)

class CaracalSlot10Service : CaracalSlotService(SLOT_INDEX_10)

class CaracalSlot11Service : CaracalSlotService(SLOT_INDEX_11)

class CaracalSlot12Service : CaracalSlotService(SLOT_INDEX_12)

class CaracalSlot13Service : CaracalSlotService(SLOT_INDEX_13)

class CaracalSlot14Service : CaracalSlotService(SLOT_INDEX_14)

class CaracalSlot15Service : CaracalSlotService(SLOT_INDEX_15)
