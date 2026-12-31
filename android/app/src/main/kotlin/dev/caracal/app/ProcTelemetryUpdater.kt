package dev.caracal.app

import android.os.SystemClock
import android.system.Os
import android.system.OsConstants
import java.io.File
import java.io.IOException
import java.util.Locale
import java.util.concurrent.Executors
import java.util.concurrent.ScheduledExecutorService
import java.util.concurrent.TimeUnit

internal class ProcTelemetryUpdater(
    private val runDir: File,
) {
    private var scheduler: ScheduledExecutorService? = null

    fun start() {
        stop()
        runDir.mkdirs()
        writeSnapshot()
        val exec = Executors.newSingleThreadScheduledExecutor { r ->
            Thread(r, "CaracalProcTelemetry").apply { isDaemon = true }
        }
        scheduler = exec
        exec.scheduleWithFixedDelay(
            { writeSnapshot() },
            UPDATE_INTERVAL_SEC,
            UPDATE_INTERVAL_SEC,
            TimeUnit.SECONDS,
        )
    }

    fun stop() {
        scheduler?.shutdownNow()
        scheduler = null
    }

    private fun writeSnapshot() {
        val uptimeSec = (SystemClock.elapsedRealtime() / MS_PER_SEC).coerceAtLeast(1.0)
        val cpus = Runtime.getRuntime().availableProcessors().coerceAtLeast(1)
        val idleSec = uptimeSec * cpus
        val bootEpochSec = ((System.currentTimeMillis() / MS_PER_SEC) - uptimeSec).toLong().coerceAtLeast(1L)
        val activeLoad = (CaracalHostService.activeWindows().size * LOAD_PER_WINDOW).coerceAtLeast(MIN_LOAD)

        writeAtomic(File(runDir, "proc-uptime"), formatUptime(uptimeSec, idleSec))
        writeAtomic(File(runDir, "proc-loadavg"), formatLoadAvg(activeLoad))
        writeAtomic(
            File(runDir, "proc-stat"),
            buildDynamicProcStat(cpus, bootEpochSec, (uptimeSec * TICKS_PER_SEC).toLong()),
        )
    }

    private fun writeAtomic(target: File, content: String) {
        val tmp = File(target.parentFile, "${target.name}.tmp")
        try {
            tmp.writeText(content, Charsets.UTF_8)
            // Synthetic /proc files live inside the 0700 app dir and appear root-owned to guests.
            runCatching { Os.chmod(tmp.absolutePath, PROC_FILE_MODE) }
            if (!tmp.renameTo(target)) {
                target.writeText(content, Charsets.UTF_8)
                runCatching { Os.chmod(target.absolutePath, PROC_FILE_MODE) }
                tmp.delete()
            }
        } catch (_: IOException) {
            tmp.delete()
        }
    }

    companion object {
        private val PROC_FILE_MODE =
            OsConstants.S_IRUSR or OsConstants.S_IWUSR or OsConstants.S_IRGRP or OsConstants.S_IROTH
        private const val UPDATE_INTERVAL_SEC = 2L
        private const val MS_PER_SEC = 1000.0
        private const val TICKS_PER_SEC = 100.0
        private const val LOAD_PER_WINDOW = 0.15
        private const val MIN_LOAD = 0.10
        private const val LOAD_5M_FACTOR = 0.9
        private const val LOAD_15M_FACTOR = 0.8

        internal fun formatUptime(uptimeSec: Double, idleSec: Double): String =
            String.format(Locale.US, "%.2f %.2f\n", uptimeSec, idleSec)

        internal fun formatLoadAvg(load: Double): String =
            String.format(
                Locale.US,
                "%.2f %.2f %.2f 1/64 1\n",
                load,
                load * LOAD_5M_FACTOR,
                load * LOAD_15M_FACTOR,
            )

        internal fun buildDynamicProcStat(cpuCount: Int, bootEpochSec: Long, idleTicks: Long): String {
            val count = cpuCount.coerceAtLeast(1)
            val safeIdle = idleTicks.coerceAtLeast(1L)
            return buildString {
                append("cpu  100 0 50 ${safeIdle * count} 0 0 0 0 0 0\n")
                for (idx in 0 until count) {
                    append("cpu$idx 100 0 50 $safeIdle 0 0 0 0 0 0\n")
                }
                append("intr 0\n")
                append("ctxt 0\n")
                append("btime $bootEpochSec\n")
                append("processes 1\n")
                append("procs_running 1\n")
                append("procs_blocked 0\n")
                append("softirq 0 0 0 0 0 0 0 0 0 0 0\n")
            }
        }
    }
}
