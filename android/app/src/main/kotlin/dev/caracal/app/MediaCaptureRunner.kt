package dev.caracal.app

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.PixelFormat
import android.media.Image
import android.media.ImageReader
import dev.caracal.backend.tracebox.TraceboxBackend
import dev.caracal.protocol.CaracalHostNative
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import org.json.JSONException

/**
 * Captures strictly app-only screenshots and frame sequences (no Android status bar, navigation bar,
 * launcher, or display 0 mirroring) from either live Debian 13 Wayland app surfaces or the Caracal App Store
 * view hierarchy.
 */
internal class MediaCaptureRunner(
    private val activity: Activity,
    private val backend: TraceboxBackend,
    private val log: (String) -> Unit,
) {
    private val appContext = activity.applicationContext

    fun run(intent: Intent?): Boolean {
        val mode = intent?.getStringExtra(EXTRA_MODE).orEmpty().ifBlank { MODE_WAYLAND }
        val name = intent?.getStringExtra(EXTRA_NAME).orEmpty().ifBlank { DEFAULT_NAME }
        val ok =
            try {
                when (mode) {
                    MODE_UI -> captureUiScreen(intent, name)
                    MODE_STORE -> captureAppStore(name)
                    else -> captureWayland(intent, name)
                }
            } catch (e: IOException) {
                log("CARACAL_MEDIA_CAPTURE_FAIL name=$name io=${e.message}")
                false
            } catch (e: IllegalStateException) {
                log("CARACAL_MEDIA_CAPTURE_FAIL name=$name state=${e.message}")
                false
            } catch (e: InterruptedException) {
                Thread.currentThread().interrupt()
                log("CARACAL_MEDIA_CAPTURE_FAIL name=$name interrupted=${e.message}")
                false
            } catch (e: JSONException) {
                log("CARACAL_MEDIA_CAPTURE_FAIL name=$name json=${e.message}")
                false
            } catch (e: SecurityException) {
                log("CARACAL_MEDIA_CAPTURE_FAIL name=$name security=${e.message}")
                false
            }
        return ok
    }

    private fun captureWayland(intent: Intent?, name: String): Boolean {
        val cmd = intent?.getStringExtra(EXTRA_CMD).orEmpty()
        check(cmd.isNotBlank()) { "Missing media_cmd extra" }
        val width = intent?.getIntExtra(EXTRA_WIDTH, DEFAULT_WIDTH) ?: DEFAULT_WIDTH
        val height = intent?.getIntExtra(EXTRA_HEIGHT, DEFAULT_HEIGHT) ?: DEFAULT_HEIGHT
        val totalFrames = intent?.getIntExtra(EXTRA_FRAMES, DEFAULT_FRAMES) ?: DEFAULT_FRAMES
        val intervalMs = intent?.getLongExtra(EXTRA_INTERVAL_MS, DEFAULT_INTERVAL_MS) ?: DEFAULT_INTERVAL_MS
        val doResize = intent?.getBooleanExtra(EXTRA_RESIZE, false) ?: false

        val outDir =
            File(appContext.filesDir, "$MEDIA_ROOT/$name").apply {
                deleteRecursively()
                mkdirs()
            }
        val rootfs = File(appContext.filesDir, "rootfs")
        check(File(rootfs, "etc/debian_version").isFile) { "Missing Debian 13 rootfs" }
        val sessionDir = CaracalHostService.sessionDir(appContext).apply { mkdirs() }
        val xdgDir = CaracalHostService.xdgDir(appContext).apply { mkdirs() }
        val guestTmp = File(appContext.filesDir, "guest-tmp").apply { mkdirs() }

        val cfg = WaylandCaptureConfig(name, cmd, width, height, totalFrames, intervalMs, doResize, outDir)
        return MediaCaptureHelpers.runWaylandSession(
            appContext,
            backend,
            rootfs,
            sessionDir,
            xdgDir,
            guestTmp,
            cfg,
            log,
        )
    }

    private fun captureUiScreen(intent: Intent?, name: String): Boolean {
        val screen = intent?.getStringExtra(EXTRA_SCREEN).orEmpty().ifBlank { DEFAULT_SCREEN }
        val width = intent?.getIntExtra(EXTRA_WIDTH, UI_DEFAULT_W) ?: UI_DEFAULT_W
        val height = intent?.getIntExtra(EXTRA_HEIGHT, UI_DEFAULT_H) ?: UI_DEFAULT_H
        val dpi = intent?.getIntExtra(EXTRA_DPI, UI_DEFAULT_DPI) ?: UI_DEFAULT_DPI
        val outDir = File(appContext.filesDir, MEDIA_ROOT).apply { mkdirs() }
        val outFile = File(outDir, "$name.png")
        UiScreenshotCapture.capture(activity, backend, UiCaptureSpec(screen, width, height, dpi, outFile))
        val relPath = outFile.relativeTo(appContext.filesDir).path
        log("CARACAL_MEDIA_CAPTURE_PASS name=$name screen=$screen frames=1 file=$relPath")
        return true
    }

    private fun captureAppStore(name: String): Boolean {
        val outDir = File(appContext.filesDir, MEDIA_ROOT).apply { mkdirs() }
        val outFile = File(outDir, "$name.png")
        UiScreenshotCapture.capture(
            activity,
            backend,
            UiCaptureSpec(DEFAULT_SCREEN, UI_DEFAULT_W, UI_DEFAULT_H, UI_DEFAULT_DPI, outFile),
        )
        val relPath = outFile.relativeTo(appContext.filesDir).path
        log("CARACAL_MEDIA_CAPTURE_PASS name=$name screen=$DEFAULT_SCREEN frames=1 file=$relPath")
        return true
    }

    companion object {
        const val EXTRA_MODE = "media_mode"
        const val EXTRA_NAME = "media_name"
        const val EXTRA_SCREEN = "media_screen"
        const val EXTRA_CMD = "media_cmd"
        const val EXTRA_WIDTH = "media_width"
        const val EXTRA_HEIGHT = "media_height"
        const val EXTRA_DPI = "media_dpi"
        const val EXTRA_FRAMES = "media_frames"
        const val EXTRA_INTERVAL_MS = "media_interval_ms"
        const val EXTRA_RESIZE = "media_resize"

        private const val MODE_WAYLAND = "wayland"
        private const val MODE_STORE = "store"
        private const val MODE_UI = "ui"
        private const val DEFAULT_NAME = "capture"
        private const val DEFAULT_SCREEN = "store"
        private const val MEDIA_ROOT = "media"
        private const val DEFAULT_WIDTH = 840
        private const val DEFAULT_HEIGHT = 540
        private const val DEFAULT_FRAMES = 32
        private const val DEFAULT_INTERVAL_MS = 120L
        private const val UI_DEFAULT_W = 1680
        private const val UI_DEFAULT_H = 1050
        private const val UI_DEFAULT_DPI = 240
    }
}

private data class WaylandCaptureConfig(
    val name: String,
    val cmd: String,
    val width: Int,
    val height: Int,
    val totalFrames: Int,
    val intervalMs: Long,
    val doResize: Boolean,
    val outDir: File,
)

private object MediaCaptureHelpers {
    private const val BROKER_TIMEOUT_MS = 6_000L
    private const val WINDOW_TIMEOUT_MS = 20_000L
    private const val FRAME_POLL_MS = 40L
    private const val INITIAL_FRAME_WAIT_MS = 8_000L
    private const val SCALE_1X_FIXED16 = 65_536
    private const val REFRESH_MHZ = 60_000
    private const val DPI_DESKTOP = 160
    private const val READER_MAX_IMAGES = 4
    private const val PNG_QUALITY = 100
    private const val RESIZE_FRAME_RATIO = 2
    private const val RESIZE_RESTORE_OFFSET = 6
    private const val RESIZE_WIDTH = 700
    private const val RESIZE_HEIGHT = 460

    @Suppress("LongParameterList")
    fun runWaylandSession(
        appContext: Context,
        backend: TraceboxBackend,
        rootfs: File,
        sessionDir: File,
        xdgDir: File,
        guestTmp: File,
        cfg: WaylandCaptureConfig,
        log: (String) -> Unit,
    ): Boolean {
        val reader = ImageReader.newInstance(cfg.width, cfg.height, PixelFormat.RGBA_8888, READER_MAX_IMAGES)
        var compProc: Process? = null
        var appProc: Process? = null
        var token = 0L
        return try {
            CaracalHostService.setAutoLaunchWindowActivity(false)
            check(startBroker(appContext, sessionDir)) { "Host broker failed to start" }
            val compBin =
                listOf("/usr/local/bin/caracal-compositor", "/usr/bin/caracal-compositor").firstOrNull {
                    File(rootfs, it.removePrefix("/")).exists()
                } ?: error("Missing caracal-compositor")
            compProc = startGuest(backend, rootfs, sessionDir, xdgDir, guestTmp, "exec $compBin", "comp", log)
            check(awaitCondition(BROKER_TIMEOUT_MS) { CaracalHostNative.nativeIsCtrlConnected() }) {
                "Compositor did not connect to ctrl.sock"
            }
            CaracalHostNative.nativeSendDisplayMetrics(
                cfg.width,
                cfg.height,
                DPI_DESKTOP,
                SCALE_1X_FIXED16,
                REFRESH_MHZ,
                0,
            )
            appProc = startGuest(backend, rootfs, sessionDir, xdgDir, guestTmp, cfg.cmd, cfg.name, log)
            token = awaitWindowToken(WINDOW_TIMEOUT_MS)
            val saved = recordFrames(token, reader, cfg, log)
            log("CARACAL_MEDIA_CAPTURE_PASS name=${cfg.name} frames=$saved dir=media/${cfg.name}")
            saved > 0
        } finally {
            CaracalHostService.setAutoLaunchWindowActivity(true)
            if (token != 0L) CaracalHostNative.nativeSetWindowSurface(token, null)
            appProc?.destroyForcibly()
            compProc?.destroyForcibly()
            reader.close()
            awaitCondition(BROKER_TIMEOUT_MS) { !CaracalHostNative.nativeIsCtrlConnected() }
        }
    }

    private fun recordFrames(
        token: Long,
        reader: ImageReader,
        cfg: WaylandCaptureConfig,
        log: (String) -> Unit,
    ): Int {
        val rc = CaracalHostNative.nativeSetWindowSurface(token, reader.surface)
        check(rc == 0) { "nativeSetWindowSurface rc=$rc" }
        CaracalHostNative.nativeSendResize(token, cfg.width, cfg.height, SCALE_1X_FIXED16)

        var lastBmp = awaitNextBitmap(reader, INITIAL_FRAME_WAIT_MS)
        var saved = 0
        val resizeAt = if (cfg.doResize) cfg.totalFrames / RESIZE_FRAME_RATIO else -1
        for (i in 1..cfg.totalFrames) {
            if (i == resizeAt) {
                log("media[${cfg.name}]: resizing to ${RESIZE_WIDTH}x$RESIZE_HEIGHT")
                CaracalHostNative.nativeSendResize(token, RESIZE_WIDTH, RESIZE_HEIGHT, SCALE_1X_FIXED16)
            } else if (i == resizeAt + RESIZE_RESTORE_OFFSET) {
                log("media[${cfg.name}]: resizing back to ${cfg.width}x${cfg.height}")
                CaracalHostNative.nativeSendResize(token, cfg.width, cfg.height, SCALE_1X_FIXED16)
            }
            val latest = reader.acquireLatestImage()?.use { imageToBitmap(it) }
            if (latest != null) lastBmp = latest
            val frameFile = File(cfg.outDir, "frame_%04d.png".format(i))
            FileOutputStream(frameFile).use { lastBmp.compress(Bitmap.CompressFormat.PNG, PNG_QUALITY, it) }
            saved++
            Thread.sleep(cfg.intervalMs)
        }
        return saved
    }

    private fun startBroker(appContext: Context, sessionDir: File): Boolean {
        val ctrlSock = File(sessionDir, "ctrl.sock")
        CaracalHostService.start(appContext)
        return awaitCondition(BROKER_TIMEOUT_MS) { ctrlSock.exists() && CaracalHostService.isRunning() }
    }

    @Suppress("LongParameterList")
    private fun startGuest(
        backend: TraceboxBackend,
        rootfs: File,
        sessionDir: File,
        xdgDir: File,
        guestTmp: File,
        cmd: String,
        prefix: String,
        log: (String) -> Unit,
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
                "-b",
                "${guestTmp.absolutePath}:/tmp",
                "--",
                "/bin/sh",
                "-c",
                cmd,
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
                    "GDK_BACKEND" to "wayland",
                    "GTK_CSD" to "0",
                    "QT_QPA_PLATFORM" to "wayland",
                    "SDL_VIDEODRIVER" to "wayland",
                    "TERM" to "xterm-256color",
                ),
            )
        return pb.start().also { proc ->
            Thread {
                runCatching {
                    proc.inputStream.bufferedReader().useLines { lines ->
                        lines.forEach { log("media_$prefix: $it") }
                    }
                }
            }
                .apply {
                    isDaemon = true
                    start()
                }
        }
    }

    private fun awaitWindowToken(timeoutMs: Long): Long {
        var token = 0L
        awaitCondition(timeoutMs) {
            token = CaracalHostService.firstWindowToken() ?: 0L
            token != 0L
        }
        check(token != 0L) { "Timed out waiting for Wayland window token" }
        return token
    }

    private fun awaitNextBitmap(reader: ImageReader, timeoutMs: Long): Bitmap {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadline) {
            val image = reader.acquireLatestImage()
            if (image != null) return image.use { imageToBitmap(it) }
            Thread.sleep(FRAME_POLL_MS)
        }
        error("Timed out waiting for initial ImageReader frame after ${timeoutMs}ms")
    }

    private fun awaitCondition(timeoutMs: Long, predicate: () -> Boolean): Boolean {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadline) {
            if (predicate()) return true
            Thread.sleep(FRAME_POLL_MS)
        }
        return predicate()
    }

    private fun imageToBitmap(image: Image): Bitmap {
        val plane = image.planes[0]
        val rowPadding = plane.rowStride - plane.pixelStride * image.width
        val padded =
            Bitmap.createBitmap(
                image.width + rowPadding / plane.pixelStride,
                image.height,
                Bitmap.Config.ARGB_8888,
            )
        padded.copyPixelsFromBuffer(plane.buffer)
        return Bitmap.createBitmap(padded, 0, 0, image.width, image.height)
    }
}
