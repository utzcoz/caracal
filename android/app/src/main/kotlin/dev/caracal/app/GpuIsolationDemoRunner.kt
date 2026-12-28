package dev.caracal.app

import android.content.Context
import android.os.Process
import dev.caracal.backend.tracebox.RootfsProvisioner
import dev.caracal.backend.tracebox.TraceboxBackend
import dev.caracal.protocol.CaracalHostNative
import java.io.File
import java.io.IOException
import java.util.concurrent.TimeUnit

internal data class GpuBenchConfig(
    val frames: Int = 0,
    val width: Int = GpuIsolationDemoRunner.DEFAULT_BENCH_WIDTH,
    val height: Int = GpuIsolationDemoRunner.DEFAULT_BENCH_HEIGHT,
)

internal class GpuIsolationDemoRunner(
    private val context: Context,
    private val backend: TraceboxBackend,
    private val log: (String) -> Unit,
) {
    private data class GpuCheckResult(
        val gpuPid: Int,
        val restartedGpuPid: Int,
        val summary: String,
    )

    fun run(bench: GpuBenchConfig = GpuBenchConfig()): Boolean {
        val gpuBridge = CaracalGpuBridge(context, log)
        val slotManager = SlotManager(context)
        var passed = false
        try {
            val failure = executeChecks(gpuBridge, slotManager, bench)
            if (failure != null) {
                log("CARACAL_GPU_FAIL $failure")
            } else {
                passed = true
            }
        } catch (e: IOException) {
            log("CARACAL_GPU_FAIL io=${e.message}")
        } catch (e: IllegalStateException) {
            log("CARACAL_GPU_FAIL state=${e.message}")
        } catch (e: InterruptedException) {
            Thread.currentThread().interrupt()
            log("CARACAL_GPU_FAIL interrupted=${e.message}")
        } catch (e: SecurityException) {
            log("CARACAL_GPU_FAIL security=${e.message}")
        } finally {
            slotManager.unbindAll()
            gpuBridge.unbind()
        }
        return passed
    }

    private fun executeChecks(
        gpuBridge: CaracalGpuBridge,
        slotManager: SlotManager,
        bench: GpuBenchConfig,
    ): String? {
        val rootfs = File(context.filesDir, "rootfs")
        val sessionDir = CaracalHostService.sessionDir(context).apply { mkdirs() }
        val xdgDir = CaracalHostService.xdgDir(context).apply { mkdirs() }
        val capsDir = File(context.filesDir, "run/caps").apply { mkdirs() }
        val mainPid = Process.myPid()

        val error =
            when {
                !startHostBroker(sessionDir) -> "host broker failed to start"
                !ensureRootfs(rootfs) -> "missing rootfs at ${rootfs.absolutePath}"
                else -> null
            }
        if (error != null) return error

        val gpuResult = verifyGpuLifecycle(gpuBridge, mainPid)
        val probeOk = runGpuProbe(rootfs, capsDir, sessionDir, xdgDir, bench)
        val (slot0Pid, slot1Pid) = verifySlots(slotManager, mainPid)
        pushBridgeProbes()
        val phantomStatus = PhantomProcessDetector.check(context)
        log("GpuSlots: phantom monitor enabled=${phantomStatus.monitoringEnabled} (${phantomStatus.summary})")

        val pass = gpuResult != null && probeOk && slot0Pid > 0 && slot1Pid > 0
        return if (pass && gpuResult != null) {
            log(
                "CARACAL_GPU_PASS gpuPid=${gpuResult.gpuPid} restartedGpuPid=${gpuResult.restartedGpuPid} " +
                    "slot0Pid=$slot0Pid slot1Pid=$slot1Pid summary=${gpuResult.summary}",
            )
            null
        } else {
            "gpuOk=${gpuResult != null} probeOk=$probeOk slot0Pid=$slot0Pid slot1Pid=$slot1Pid"
        }
    }

    private fun verifyGpuLifecycle(gpuBridge: CaracalGpuBridge, mainPid: Int): GpuCheckResult? {
        if (!gpuBridge.bind() || !gpuBridge.awaitConnected(BIND_TIMEOUT_MS)) {
            log("GpuSlots: failed to bind :gpu service")
            return null
        }
        val gpuPid = gpuBridge.getPid()
        val summary = gpuBridge.getSummary()
        val requests = gpuBridge.getRequestCount()
        val clients = gpuBridge.getActiveClients()
        log(
            "GpuSlots: :gpu pid=$gpuPid mainPid=$mainPid requests=$requests " +
                "clients=$clients summary='$summary'",
        )
        return if (gpuPid > 0 && gpuPid != mainPid) {
            verifyGpuCrashRestart(gpuBridge, mainPid, gpuPid, summary)
        } else {
            log("GpuSlots: :gpu pid invalid or not isolated (gpuPid=$gpuPid mainPid=$mainPid)")
            null
        }
    }

    private fun verifyGpuCrashRestart(
        gpuBridge: CaracalGpuBridge,
        mainPid: Int,
        gpuPid: Int,
        summary: String,
    ): GpuCheckResult? {
        gpuBridge.simulateCrash()
        val died = gpuBridge.awaitDeath(DEATH_TIMEOUT_MS)
        gpuBridge.unbind()
        val rebound = gpuBridge.bind() && gpuBridge.awaitConnected(BIND_TIMEOUT_MS)
        val restartedGpuPid = if (rebound) gpuBridge.getPid() else CaracalGpuBridge.INVALID_PID
        log(
            "GpuSlots: :gpu crash died=$died deathCount=${gpuBridge.deathCount} " +
                "restartedGpuPid=$restartedGpuPid",
        )

        val isolatedRestart = restartedGpuPid > 0 && restartedGpuPid != gpuPid && restartedGpuPid != mainPid
        return if (died && isolatedRestart) GpuCheckResult(gpuPid, restartedGpuPid, summary) else null
    }

    private fun verifySlots(slotManager: SlotManager, mainPid: Int): Pair<Int, Int> {
        slotManager.bindSlot(0)
        slotManager.bindSlot(1)
        val slot0Pid = slotManager.awaitSlotPid(0, BIND_TIMEOUT_MS)
        val slot1Pid = slotManager.awaitSlotPid(1, BIND_TIMEOUT_MS)
        log("GpuSlots: slots slot0Pid=$slot0Pid slot1Pid=$slot1Pid mainPid=$mainPid")
        val valid =
            slot0Pid > 0 && slot1Pid > 0 && slot0Pid != slot1Pid && slot0Pid != mainPid && slot1Pid != mainPid
        return if (valid) slot0Pid to slot1Pid else SlotManager.INVALID_PID to SlotManager.INVALID_PID
    }

    private fun runGpuProbe(
        rootfs: File,
        capsDir: File,
        sessionDir: File,
        xdgDir: File,
        bench: GpuBenchConfig,
    ): Boolean {
        val probeBin = resolveGuestBinary(rootfs, "caracal-gpu-probe")
        if (probeBin == null) {
            log("GpuSlots: missing caracal-gpu-probe in rootfs")
            return false
        }
        val extraArgs =
            if (bench.frames > 0) {
                listOf(
                    "--bench-frames",
                    bench.frames.toString(),
                    "--width",
                    bench.width.toString(),
                    "--height",
                    bench.height.toString(),
                )
            } else {
                emptyList()
            }
        val args =
            listOf(
                backend.traceboxFile.absolutePath,
                "-r",
                rootfs.absolutePath,
                "-l",
                backend.loaderFile.absolutePath,
                "-0",
                "--anon-exec",
                "-b",
                "${capsDir.absolutePath}:/run/caracal-host/caps",
                "-b",
                "${sessionDir.absolutePath}:/run/caracal-host/session",
                "-b",
                "${xdgDir.absolutePath}:/run/xdg",
                "--",
                probeBin,
            ) + extraArgs
        val pb =
            ProcessBuilder(args)
                .redirectInput(ProcessBuilder.Redirect.from(File("/dev/null")))
                .redirectErrorStream(true)
        pb.environment()
            .putAll(
                mapOf(
                    "PATH" to MainActivity.GUEST_PATH,
                    "HOME" to "/root",
                    "LD_LIBRARY_PATH" to "/usr/local/lib",
                    "CARACAL_HOST_DIR" to "/run/caracal-host/session",
                    "XDG_RUNTIME_DIR" to "/run/xdg",
                ),
            )
        val proc = pb.start()
        val output = proc.inputStream.bufferedReader().readText()
        val timeoutSec = if (bench.frames > 0) BENCH_TIMEOUT_SECONDS else PROBE_TIMEOUT_SECONDS
        val exited = proc.waitFor(timeoutSec, TimeUnit.SECONDS)
        if (!exited) proc.destroyForcibly()
        output.lineSequence().filter { it.isNotBlank() }.forEach { log("gpu_probe: $it") }
        return exited && proc.exitValue() == 0 && output.contains(PROBE_PASS_MARKER)
    }

    private fun pushBridgeProbes() {
        try {
            val dispRc =
                CaracalHostNative.nativeSendDisplayMetrics(
                    TEST_DISPLAY_W,
                    TEST_DISPLAY_H,
                    TEST_DISPLAY_DPI,
                    TEST_SCALE_1_5X_FIXED16,
                    TEST_REFRESH_MHZ,
                    0,
                )
            val clipRc =
                CaracalHostNative.nativeSendClipboard(
                    "text/plain;charset=utf-8",
                    TEST_CLIPBOARD_TEXT.toByteArray(Charsets.UTF_8),
                )
            val imeRc = CaracalHostNative.nativeSendImeCommit(TEST_IME_TEXT)
            log("GpuSlots: bridge probes displayRc=$dispRc clipboardRc=$clipRc imeRc=$imeRc")
        } catch (e: UnsatisfiedLinkError) {
            log("GpuSlots: bridge native methods unavailable: ${e.message}")
        } catch (e: IllegalStateException) {
            log("GpuSlots: bridge probe failed: ${e.message}")
        }
    }

    private fun startHostBroker(sessionDir: File): Boolean {
        val ctrlSock = File(sessionDir, "ctrl.sock")
        CaracalHostService.start(context)
        return awaitCondition(BROKER_TIMEOUT_MS) { ctrlSock.exists() && CaracalHostService.isRunning() }
    }

    private fun ensureRootfs(rootfs: File): Boolean {
        val stagedTar = File(context.filesDir, "rootfs.tar.gz")
        return when {
            File(rootfs, "etc/debian_version").isFile -> true
            stagedTar.isFile -> {
                log("GpuSlots: extracting rootfs from ${stagedTar.absolutePath}...")
                val stats = RootfsProvisioner.extractTarGz(stagedTar, rootfs)
                RootfsProvisioner.applyGuestOverlay(context, rootfs)
                log("GpuSlots: rootfs extracted files=${stats.files} symlinks=${stats.symlinks}")
                true
            }
            else -> false
        }
    }

    private fun resolveGuestBinary(rootfs: File, name: String): String? =
        listOf("/usr/local/bin/$name", "/usr/bin/$name").firstOrNull {
            File(rootfs, it.removePrefix("/")).exists()
        }

    private fun awaitCondition(timeoutMs: Long, predicate: () -> Boolean): Boolean {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadline) {
            if (predicate()) return true
            Thread.sleep(POLL_INTERVAL_MS)
        }
        return predicate()
    }

    companion object {
        const val DEFAULT_BENCH_WIDTH = 1280
        const val DEFAULT_BENCH_HEIGHT = 720
        private const val BROKER_TIMEOUT_MS = 5_000L
        private const val BIND_TIMEOUT_MS = 5_000L
        private const val DEATH_TIMEOUT_MS = 5_000L
        private const val POLL_INTERVAL_MS = 50L
        private const val PROBE_TIMEOUT_SECONDS = 15L
        private const val BENCH_TIMEOUT_SECONDS = 60L
        private const val PROBE_PASS_MARKER = "CARACAL_GPU_PROBE_PASS"
        private const val TEST_DISPLAY_W = 2880
        private const val TEST_DISPLAY_H = 1800
        private const val TEST_DISPLAY_DPI = 240
        private const val TEST_SCALE_1_5X_FIXED16 = 98_304
        private const val TEST_REFRESH_MHZ = 60_000
        private const val TEST_CLIPBOARD_TEXT = "caracal-test-clipboard"
        private const val TEST_IME_TEXT = "caracal-test-ime"
    }
}
