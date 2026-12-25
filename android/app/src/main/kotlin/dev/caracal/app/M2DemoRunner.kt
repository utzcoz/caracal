package dev.caracal.app

import android.content.Context
import dev.caracal.backend.tracebox.RootfsProvisioner
import dev.caracal.backend.tracebox.TraceboxBackend
import dev.caracal.protocol.CaracalHostNative
import dev.caracal.protocol.CaracalProto
import java.io.File
import java.io.IOException
import java.util.concurrent.TimeUnit

internal class M2DemoRunner(
    private val context: Context,
    private val backend: TraceboxBackend,
    private val log: (String) -> Unit,
) {
    fun run() {
        val rootfs = File(context.filesDir, "rootfs")
        var compProc: Process? = null
        var clientProc: Process? = null
        try {
            val ready = prepareSession(rootfs)
            if (ready != null) {
                compProc = launchGuestProcess(rootfs, ready.sessionDir, ready.xdgDir, ready.compBin, emptyMap(), "comp")
                if (!awaitCondition(BROKER_TIMEOUT_MS) { BrokerQueries.isCtrlConnected() }) {
                    log("CARACAL_M2_FAIL compositor did not connect to ctrl.sock")
                } else {
                    log("M2: compositor connected to ctrl.sock")
                    clientProc =
                        launchGuestProcess(
                            rootfs,
                            ready.sessionDir,
                            ready.xdgDir,
                            ready.clientBin,
                            mapOf("CARACAL_DEMO_MAX_FRAMES" to DEMO_MAX_FRAMES),
                            "wl_client",
                        )
                    verifyFramesAndLifecycle(compProc, clientProc)
                    compProc = null
                    clientProc = null
                }
            }
        } catch (e: IOException) {
            log("CARACAL_M2_FAIL exception=${e::class.java.simpleName}: ${e.message}")
        } catch (e: IllegalStateException) {
            log("CARACAL_M2_FAIL exception=${e::class.java.simpleName}: ${e.message}")
        } catch (e: InterruptedException) {
            Thread.currentThread().interrupt()
            log("CARACAL_M2_FAIL interrupted=${e.message}")
        } catch (e: SecurityException) {
            log("CARACAL_M2_FAIL security=${e.message}")
        } finally {
            runCatching { clientProc?.destroyForcibly() }
            runCatching { compProc?.destroyForcibly() }
        }
    }

    private data class SessionPaths(
        val sessionDir: File,
        val xdgDir: File,
        val compBin: String,
        val clientBin: String,
    )

    private fun prepareSession(rootfs: File): SessionPaths? {
        val sessionDir = CaracalHostService.sessionDir(context).apply { mkdirs() }
        val xdgDir = CaracalHostService.xdgDir(context).apply { mkdirs() }
        val compBin = resolveGuestBinary(rootfs, "caracal-compositor")
        val clientBin = resolveGuestBinary(rootfs, "test_wl_client")
        val ready =
            when {
                !ensureRootfs(rootfs) -> null
                !startHostBroker(sessionDir) -> null
                compBin == null || clientBin == null -> {
                    log("CARACAL_M2_FAIL missing compositor=$compBin or client=$clientBin in rootfs")
                    null
                }
                else -> SessionPaths(sessionDir, xdgDir, compBin, clientBin)
            }
        return ready
    }

    private fun ensureRootfs(rootfs: File): Boolean {
        val stagedTar = File(context.filesDir, "rootfs.tar.gz")
        val ready =
            when {
                File(rootfs, "etc/debian_version").isFile -> true
                stagedTar.isFile -> {
                    log("M2: extracting rootfs from ${stagedTar.absolutePath}...")
                    val stats = RootfsProvisioner.extractTarGz(stagedTar, rootfs)
                    RootfsProvisioner.applyGuestOverlay(context, rootfs)
                    log("M2: rootfs extracted files=${stats.files} symlinks=${stats.symlinks}")
                    true
                }
                else -> {
                    log("CARACAL_M2_FAIL missing rootfs at ${rootfs.absolutePath}")
                    false
                }
            }
        return ready
    }

    private fun startHostBroker(sessionDir: File): Boolean {
        val ctrlSock = File(sessionDir, "ctrl.sock")
        CaracalHostService.start(context)
        val ready = awaitCondition(BROKER_TIMEOUT_MS) { ctrlSock.exists() && CaracalHostService.isRunning() }
        if (ready) {
            log("M2: host broker ready at ${sessionDir.absolutePath}")
        } else {
            log("CARACAL_M2_FAIL ctrl.sock not created at ${ctrlSock.absolutePath}")
        }
        return ready
    }

    private fun launchGuestProcess(
        rootfs: File,
        sessionDir: File,
        xdgDir: File,
        guestBin: String,
        extraEnv: Map<String, String>,
        logPrefix: String,
    ): Process {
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
                "${sessionDir.absolutePath}:/run/caracal-host/session",
                "-b",
                "${xdgDir.absolutePath}:/run/xdg",
                "--",
                guestBin,
            )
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
                    "WAYLAND_DISPLAY" to "wayland-0",
                ),
            )
        pb.environment().putAll(extraEnv)
        return pb.start().also { startOutputDrainer(it, logPrefix) }
    }

    private fun verifyFramesAndLifecycle(compProc: Process, clientProc: Process) {
        val (token, frames, pixel) = awaitWindowFrames()
        val pixelHex = "0x%08x".format(pixel)
        log("M2: observed token=0x${java.lang.Long.toHexString(token)} frames=$frames lastPixelRgba=$pixelHex")
        if (token == 0L || frames < MIN_M2_FRAMES || pixel != EXPECTED_TEST_PIXEL_RGBA) {
            log("CARACAL_M2_FAIL frames=$frames pixel=$pixelHex windowToken=0x${java.lang.Long.toHexString(token)}")
            return
        }

        sendSyntheticInput(token)
        Thread.sleep(POST_INPUT_SETTLE_MS)

        compProc.destroyForcibly()
        compProc.waitFor(PROCESS_WAIT_SECONDS, TimeUnit.SECONDS)
        clientProc.destroyForcibly()
        clientProc.waitFor(PROCESS_WAIT_SECONDS, TimeUnit.SECONDS)

        awaitCondition(DISCONNECT_TIMEOUT_MS) { !BrokerQueries.isCtrlConnected() }
        val ctrlAfterKill = BrokerQueries.isCtrlConnected()
        val winCountAfterKill = BrokerQueries.windowCount()
        log(
            "M2: post-kill ctrlConnected=$ctrlAfterKill windowCount=$winCountAfterKill " +
                "brokerRunning=${CaracalHostService.isRunning()}",
        )
        if (!ctrlAfterKill && CaracalHostService.isRunning()) {
            log("CARACAL_M2_PASS frames=$frames pixel=$pixelHex windowToken=0x${java.lang.Long.toHexString(token)}")
        } else {
            log(
                "CARACAL_M2_FAIL post-kill ctrlConnected=$ctrlAfterKill " +
                    "windowCount=$winCountAfterKill frames=$frames pixel=$pixelHex",
            )
        }
    }

    private fun awaitWindowFrames(): Triple<Long, Long, Int> {
        var token = 0L
        var frames = 0L
        var pixel = 0
        awaitCondition(FRAME_TIMEOUT_MS) {
            if (token == 0L) token = CaracalHostService.firstWindowToken() ?: 0L
            if (token != 0L) {
                frames = BrokerQueries.frameCount(token)
                pixel = BrokerQueries.lastPixelRgba(token)
            }
            token != 0L && frames >= MIN_M2_FRAMES
        }
        return Triple(token, frames, pixel)
    }

    private fun sendSyntheticInput(token: Long) {
        val resizeRc =
            CaracalHostNative.nativeSendResize(token, M2_RESIZE_W, M2_RESIZE_H, CaracalWindowActivity.SCALE_1X_FIXED16)
        val keyDownRc = CaracalHostNative.nativeSendInput(CaracalWindowActivity.INPUT_KEY, EVDEV_KEY_A, 1, 0, 0, 0, 0)
        val keyUpRc = CaracalHostNative.nativeSendInput(CaracalWindowActivity.INPUT_KEY, EVDEV_KEY_A, 0, 0, 0, 0, 0)
        val btnDownRc =
            CaracalHostNative.nativeSendInput(
                CaracalWindowActivity.INPUT_PTR_BUTTON,
                CaracalWindowActivity.BTN_LEFT,
                1,
                0,
                CaracalProto.INPUT_BTN_TAP,
                0,
                0,
            )
        val btnUpRc =
            CaracalHostNative.nativeSendInput(
                CaracalWindowActivity.INPUT_PTR_BUTTON,
                CaracalWindowActivity.BTN_LEFT,
                0,
                0,
                CaracalProto.INPUT_BTN_TAP,
                0,
                0,
            )
        log("M2: synthetic resizeRc=$resizeRc keyRc=($keyDownRc,$keyUpRc) btnRc=($btnDownRc,$btnUpRc)")
    }

    private fun resolveGuestBinary(rootfs: File, name: String): String? =
        listOf("/usr/local/bin/$name", "/usr/bin/$name").firstOrNull { File(rootfs, it.removePrefix("/")).exists() }

    private fun startOutputDrainer(proc: Process, prefix: String): Thread = Thread {
        runCatching {
            proc.inputStream.bufferedReader().useLines { lines ->
                lines.forEach { log("$prefix: $it") }
            }
        }
    }
        .apply {
            isDaemon = true
            start()
        }

    private fun awaitCondition(timeoutMs: Long, predicate: () -> Boolean): Boolean {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadline) {
            if (predicate()) return true
            Thread.sleep(POLL_INTERVAL_MS)
        }
        return predicate()
    }

    private object BrokerQueries {
        fun isCtrlConnected(): Boolean = runCatching {
            CaracalHostNative.nativeIsCtrlConnected()
        }
            .getOrDefault(false)

        fun windowCount(): Int = runCatching { CaracalHostNative.nativeGetWindowCount() }.getOrDefault(0)

        fun frameCount(token: Long): Long = runCatching {
            CaracalHostNative.nativeGetFrameCount(token)
        }
            .getOrDefault(0L)

        fun lastPixelRgba(token: Long): Int = runCatching {
            CaracalHostNative.nativeGetLastPixelRgba(token)
        }
            .getOrDefault(0)
    }

    companion object {
        private const val BROKER_TIMEOUT_MS = 5_000L
        private const val FRAME_TIMEOUT_MS = 10_000L
        private const val DISCONNECT_TIMEOUT_MS = 3_000L
        private const val POLL_INTERVAL_MS = 50L
        private const val POST_INPUT_SETTLE_MS = 300L
        private const val PROCESS_WAIT_SECONDS = 2L
        private const val MIN_M2_FRAMES = 3L
        private const val DEMO_MAX_FRAMES = "120"
        private const val EXPECTED_TEST_PIXEL_RGBA = 0xFF112233.toInt()
        private const val M2_RESIZE_W = 400
        private const val M2_RESIZE_H = 300
        private const val EVDEV_KEY_A = 30
    }
}
