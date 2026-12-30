package dev.caracal.app

import android.content.Context
import dev.caracal.backend.tracebox.RootfsProvisioner
import dev.caracal.backend.tracebox.TraceboxBackend
import dev.caracal.protocol.CaracalHostNative
import dev.caracal.protocol.CaracalProto
import java.io.File
import java.io.IOException
import java.util.concurrent.TimeUnit

internal class CompositorDemoRunner(
    private val context: Context,
    private val backend: TraceboxBackend,
    private val log: (String) -> Unit,
) {
    fun run(): Boolean {
        val rootfs = File(context.filesDir, "rootfs")
        var compProc: Process? = null
        var clientProc: Process? = null
        var gpuBridge: CaracalGpuBridge? = null
        var passed = false
        try {
            val ready = prepareSession(rootfs)
            if (ready != null) {
                gpuBridge = bindGpuService(ready.capsDir)
                compProc =
                    launchGuestProcess(
                        rootfs,
                        ready,
                        ready.compBin,
                        mapOf("CARACAL_PRESENT_SWAPCHAIN" to "1"),
                        "comp",
                    )
                if (!BrokerQueries.awaitCondition(BROKER_TIMEOUT_MS) { BrokerQueries.isCtrlConnected() }) {
                    log("CARACAL_COMPOSITOR_FAIL compositor did not connect to ctrl.sock")
                } else {
                    log("Compositor: connected to ctrl.sock")
                    clientProc =
                        launchGuestProcess(
                            rootfs,
                            ready,
                            ready.clientBin,
                            mapOf(
                                "CARACAL_DEMO_MAX_FRAMES" to DEMO_MAX_FRAMES,
                                "CARACAL_DEMO_ZERO_COPY" to "1",
                                "CARACAL_CAPS_DIR" to "/run/caracal-host/caps",
                            ),
                            "wl_client",
                        )
                    passed = verifyFramesAndLifecycle(compProc, clientProc)
                    compProc = null
                    clientProc = null
                }
            }
        } catch (e: IOException) {
            log("CARACAL_COMPOSITOR_FAIL exception=${e::class.java.simpleName}: ${e.message}")
        } catch (e: IllegalStateException) {
            log("CARACAL_COMPOSITOR_FAIL exception=${e::class.java.simpleName}: ${e.message}")
        } catch (e: InterruptedException) {
            Thread.currentThread().interrupt()
            log("CARACAL_COMPOSITOR_FAIL interrupted=${e.message}")
        } catch (e: SecurityException) {
            log("CARACAL_COMPOSITOR_FAIL security=${e.message}")
        } finally {
            runCatching { clientProc?.destroyForcibly() }
            runCatching { compProc?.destroyForcibly() }
            runCatching { gpuBridge?.unbind() }
        }
        return passed
    }

    private data class SessionPaths(
        val sessionDir: File,
        val xdgDir: File,
        val capsDir: File,
        val compBin: String,
        val clientBin: String,
    )

    private fun prepareSession(rootfs: File): SessionPaths? {
        val sessionDir = CaracalHostService.sessionDir(context).apply { mkdirs() }
        val xdgDir = CaracalHostService.xdgDir(context).apply { mkdirs() }
        val capsDir = File(context.filesDir, "run/caps").apply { mkdirs() }
        val compBin = resolveGuestBinary(rootfs, "caracal-compositor")
        val clientBin = resolveGuestBinary(rootfs, "test_wl_client")
        val ready =
            when {
                !ensureRootfs(rootfs) -> null
                !startHostBroker(sessionDir) -> null
                compBin == null || clientBin == null -> {
                    val msg =
                        if (clientBin == null && !BuildConfig.DEBUG) {
                            "CARACAL_COMPOSITOR_FAIL test_wl_client is debug-only and not bundled in release"
                        } else {
                            "CARACAL_COMPOSITOR_FAIL missing compositor=$compBin or client=$clientBin in rootfs"
                        }
                    log(msg)
                    null
                }
                else -> SessionPaths(sessionDir, xdgDir, capsDir, compBin, clientBin)
            }
        return ready
    }

    private fun bindGpuService(capsDir: File): CaracalGpuBridge {
        val gpuBridge = CaracalGpuBridge(context, log)
        val gpuSock = File(capsDir, "gpu.sock")
        if (gpuBridge.bind()) {
            val gpuReady =
                BrokerQueries.awaitCondition(BROKER_TIMEOUT_MS) {
                    gpuBridge.awaitConnected(GPU_POLL_MS) && gpuSock.exists()
                }
            log("Compositor: :gpu ready=$gpuReady summary='${gpuBridge.getSummary()}'")
        } else {
            log("Compositor: :gpu bind returned false; zero-copy may fall back to shm")
        }
        return gpuBridge
    }

    private fun ensureRootfs(rootfs: File): Boolean {
        val stagedTar = File(context.filesDir, "rootfs.tar.gz")
        val ready =
            when {
                File(rootfs, "etc/debian_version").isFile -> true
                stagedTar.isFile -> {
                    log("Compositor: extracting rootfs from ${stagedTar.absolutePath}...")
                    val stats = RootfsProvisioner.extractTarGz(stagedTar, rootfs)
                    RootfsProvisioner.applyGuestOverlay(context, rootfs)
                    log("Compositor: rootfs extracted files=${stats.files} symlinks=${stats.symlinks}")
                    true
                }
                else -> {
                    log("CARACAL_COMPOSITOR_FAIL missing rootfs at ${rootfs.absolutePath}")
                    false
                }
            }
        return ready
    }

    private fun startHostBroker(sessionDir: File): Boolean {
        val ctrlSock = File(sessionDir, "ctrl.sock")
        CaracalHostService.start(context)
        val ready =
            BrokerQueries.awaitCondition(BROKER_TIMEOUT_MS) {
                ctrlSock.exists() && CaracalHostService.isRunning()
            }
        if (ready) {
            log("Compositor: host broker ready at ${sessionDir.absolutePath}")
        } else {
            log("CARACAL_COMPOSITOR_FAIL ctrl.sock not created at ${ctrlSock.absolutePath}")
        }
        return ready
    }

    private fun launchGuestProcess(
        rootfs: File,
        ready: SessionPaths,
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
                "${ready.sessionDir.absolutePath}:/run/caracal-host/session",
                "-b",
                "${ready.xdgDir.absolutePath}:/run/xdg",
                "-b",
                "${ready.capsDir.absolutePath}:/run/caracal-host/caps",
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
        return pb.start().also { BrokerQueries.startOutputDrainer(it, logPrefix, log) }
    }

    private fun verifyFramesAndLifecycle(compProc: Process, clientProc: Process): Boolean {
        val (token, frames, pixel) = awaitWindowFrames()
        val pixelHex = "0x%08x".format(pixel)
        val tokenHex = token.toULong().toString(HEX_RADIX)
        log("Compositor: observed token=0x$tokenHex frames=$frames lastPixelRgba=$pixelHex")
        if (token == 0L || frames < MIN_DEMO_FRAMES || pixel != EXPECTED_TEST_PIXEL_RGBA) {
            log(
                "CARACAL_COMPOSITOR_FAIL frames=$frames pixel=$pixelHex " +
                    "windowToken=0x${token.toULong().toString(HEX_RADIX)}",
            )
            return false
        }

        awaitLiveSurfaceFrames(token)
        sendSyntheticInput(token)
        Thread.sleep(POST_INPUT_SETTLE_MS)

        compProc.destroyForcibly()
        compProc.waitFor(PROCESS_WAIT_SECONDS, TimeUnit.SECONDS)
        clientProc.destroyForcibly()
        clientProc.waitFor(PROCESS_WAIT_SECONDS, TimeUnit.SECONDS)

        BrokerQueries.awaitCondition(DISCONNECT_TIMEOUT_MS) { !BrokerQueries.isCtrlConnected() }
        val ctrlAfterKill = BrokerQueries.isCtrlConnected()
        val winCountAfterKill = BrokerQueries.windowCount()
        log(
            "Compositor: post-kill ctrlConnected=$ctrlAfterKill windowCount=$winCountAfterKill " +
                "brokerRunning=${CaracalHostService.isRunning()}",
        )
        return if (!ctrlAfterKill && CaracalHostService.isRunning()) {
            log(
                "CARACAL_COMPOSITOR_PASS frames=$frames pixel=$pixelHex " +
                    "windowToken=0x${token.toULong().toString(HEX_RADIX)}",
            )
            true
        } else {
            log(
                "CARACAL_COMPOSITOR_FAIL post-kill ctrlConnected=$ctrlAfterKill " +
                    "windowCount=$winCountAfterKill frames=$frames pixel=$pixelHex",
            )
            false
        }
    }

    private fun awaitLiveSurfaceFrames(token: Long): Long {
        val attached =
            BrokerQueries.awaitCondition(SURFACE_ATTACH_TIMEOUT_MS) {
                CaracalWindowActivity.trackedSurfaces.containsKey(token)
            }
        val baseFrames = BrokerQueries.frameCount(token)
        if (attached) {
            BrokerQueries.awaitCondition(SURFACE_ATTACH_TIMEOUT_MS) {
                BrokerQueries.frameCount(token) >= baseFrames + MIN_DEMO_FRAMES
            }
        }
        val liveFrames = BrokerQueries.frameCount(token) - baseFrames
        log("Compositor: live surface attached=$attached liveFrames=$liveFrames")
        return liveFrames
    }

    private fun awaitWindowFrames(): Triple<Long, Long, Int> {
        var token = 0L
        var frames = 0L
        var pixel = 0
        BrokerQueries.awaitCondition(FRAME_TIMEOUT_MS) {
            if (token == 0L) token = CaracalHostService.firstWindowToken() ?: 0L
            if (token != 0L) {
                frames = BrokerQueries.frameCount(token)
                pixel = BrokerQueries.lastPixelRgba(token)
            }
            token != 0L && frames >= MIN_DEMO_FRAMES
        }
        return Triple(token, frames, pixel)
    }

    private fun sendSyntheticInput(token: Long) {
        val resizeRc =
            CaracalHostNative.nativeSendResize(
                token,
                DEMO_RESIZE_W,
                DEMO_RESIZE_H,
                CaracalWindowActivity.SCALE_1X_FIXED16,
            )
        val keyDownRc =
            CaracalHostNative.nativeSendInput(CaracalWindowActivity.INPUT_KEY, EVDEV_KEY_A, 1, 0, 0, 0, 0)
        val keyUpRc =
            CaracalHostNative.nativeSendInput(CaracalWindowActivity.INPUT_KEY, EVDEV_KEY_A, 0, 0, 0, 0, 0)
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
        log(
            "Compositor: synthetic resizeRc=$resizeRc " +
                "keyRc=($keyDownRc,$keyUpRc) btnRc=($btnDownRc,$btnUpRc)",
        )
    }

    private fun resolveGuestBinary(rootfs: File, name: String): String? =
        listOf("/usr/local/bin/$name", "/usr/bin/$name").firstOrNull {
            File(rootfs, it.removePrefix("/")).exists()
        }

    private object BrokerQueries {
        fun startOutputDrainer(proc: Process, prefix: String, log: (String) -> Unit): Thread = Thread {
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

        fun awaitCondition(timeoutMs: Long, predicate: () -> Boolean): Boolean {
            val deadline = System.currentTimeMillis() + timeoutMs
            while (System.currentTimeMillis() < deadline) {
                if (predicate()) return true
                Thread.sleep(POLL_INTERVAL_MS)
            }
            return predicate()
        }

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
        private const val HEX_RADIX = 16
        private const val BROKER_TIMEOUT_MS = 5_000L
        private const val FRAME_TIMEOUT_MS = 10_000L
        private const val SURFACE_ATTACH_TIMEOUT_MS = 4_000L
        private const val DISCONNECT_TIMEOUT_MS = 3_000L
        private const val GPU_POLL_MS = 200L
        private const val POLL_INTERVAL_MS = 50L
        private const val POST_INPUT_SETTLE_MS = 300L
        private const val PROCESS_WAIT_SECONDS = 2L
        private const val MIN_DEMO_FRAMES = 3L
        private const val DEMO_MAX_FRAMES = "5000"
        private const val EXPECTED_TEST_PIXEL_RGBA = 0xFF112233.toInt()
        private const val DEMO_RESIZE_W = 400
        private const val DEMO_RESIZE_H = 300
        private const val EVDEV_KEY_A = 30
    }
}
