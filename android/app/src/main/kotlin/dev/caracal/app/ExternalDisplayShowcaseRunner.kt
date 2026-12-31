package dev.caracal.app

import android.app.Activity
import android.app.Presentation
import android.graphics.Bitmap
import android.graphics.Color
import android.graphics.PixelFormat
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.Image
import android.media.ImageReader
import android.view.Display
import android.view.Window
import android.view.WindowInsets
import android.widget.ImageView
import androidx.core.view.WindowCompat
import dev.caracal.backend.tracebox.RootfsProvisioner
import dev.caracal.backend.tracebox.TraceboxBackend
import dev.caracal.protocol.CaracalHostNative
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlin.math.abs

/**
 * Simulates an extended external display using a private [VirtualDisplay] (never mirroring display 0 or
 * capturing the device launcher), verifies live Wayland guest rendering at both the ANativeWindow surface and
 * the composited virtual display output, and saves ONLY Caracal's app-only capture PNG.
 */
internal class ExternalDisplayShowcaseRunner(
    private val activity: Activity,
    private val backend: TraceboxBackend,
    private val log: (String) -> Unit,
) {
    private val appContext = activity.applicationContext

    fun run(): Boolean {
        val rootfs = File(appContext.filesDir, "rootfs")
        if (!ensureRootfs(rootfs)) {
            log("CARACAL_EXT_DISPLAY_FAIL missing rootfs at ${rootfs.absolutePath}")
            return false
        }
        val displayManager = appContext.getSystemService(DisplayManager::class.java)
        val displayReader = ImageReader.newInstance(EXT_WIDTH, EXT_HEIGHT, PixelFormat.RGBA_8888, 3)
        val windowReader = ImageReader.newInstance(WIN_WIDTH, WIN_HEIGHT, PixelFormat.RGBA_8888, 3)
        return runWithReaders(rootfs, displayManager, displayReader, windowReader)
    }

    private fun runWithReaders(
        rootfs: File,
        displayManager: DisplayManager,
        displayReader: ImageReader,
        windowReader: ImageReader,
    ): Boolean {
        val session = SessionState()
        var passed = false
        try {
            passed =
                executeExternalDisplaySession(rootfs, displayManager, displayReader, windowReader, session)
        } catch (e: IOException) {
            log("CARACAL_EXT_DISPLAY_FAIL io=${e.message}")
        } catch (e: IllegalStateException) {
            log("CARACAL_EXT_DISPLAY_FAIL state=${e.message}")
        } catch (e: InterruptedException) {
            Thread.currentThread().interrupt()
            log("CARACAL_EXT_DISPLAY_FAIL interrupted=${e.message}")
        } catch (e: SecurityException) {
            log("CARACAL_EXT_DISPLAY_FAIL security=${e.message}")
        } finally {
            cleanupSession(session, windowReader, displayReader)
        }
        return passed
    }

    private fun executeExternalDisplaySession(
        rootfs: File,
        displayManager: DisplayManager,
        displayReader: ImageReader,
        windowReader: ImageReader,
        session: SessionState,
    ): Boolean {
        val vd = ExternalDisplayHelpers.createPrivateDisplay(displayManager, displayReader)
        session.virtualDisplay = vd
        val extDisplay = vd.display
        val extDisplayId = extDisplay.displayId
        check(extDisplayId != Display.DEFAULT_DISPLAY) { "VirtualDisplay reused default display" }

        val sessionDir = CaracalHostService.sessionDir(appContext).apply { mkdirs() }
        val xdgDir = CaracalHostService.xdgDir(appContext).apply { mkdirs() }
        val capsDir = File(appContext.filesDir, "run/caps").apply { mkdirs() }
        val dirs = GuestDirs(rootfs, sessionDir, xdgDir, capsDir)
        CaracalHostService.setTargetDisplayId(extDisplayId)
        CaracalHostService.setAutoLaunchWindowActivity(false)
        check(startBroker(sessionDir)) { "Host broker failed to start" }
        bindGpuService(capsDir, session)

        session.compProc =
            startGuest(
                dirs,
                "caracal-compositor",
                mapOf("CARACAL_PRESENT_SWAPCHAIN" to "1"),
            )
        check(
            ExternalDisplayHelpers.awaitCondition(BROKER_TIMEOUT_MS) {
                CaracalHostNative.nativeIsCtrlConnected()
            },
        ) {
            "Compositor did not connect to ctrl.sock"
        }
        CaracalHostNative.nativeSendDisplayMetrics(
            EXT_WIDTH,
            EXT_HEIGHT,
            EXT_DPI,
            SCALE_1X_FIXED16,
            REFRESH_MHZ,
            extDisplayId,
        )
        session.clientProc =
            startGuest(
                dirs,
                "test_wl_client",
                mapOf(
                    "CARACAL_DEMO_MAX_FRAMES" to "5000",
                    "CARACAL_DEMO_ZERO_COPY" to "1",
                    "CARACAL_CAPS_DIR" to "/run/caracal-host/caps",
                ),
            )

        val token = ExternalDisplayHelpers.awaitWindowToken(FRAME_WAIT_MS)
        session.activeToken = token
        val (frameB, barPixels, diffPixels) = captureAnimatedFrames(token, windowReader)

        session.presentation = showPresentation(extDisplay, frameB)
        val composed = ExternalDisplayHelpers.awaitComposedBitmap(displayReader, FRAME_WAIT_MS)
        val outFile = ExternalDisplayHelpers.verifyAndSaveCapture(appContext.filesDir, composed)
        val relPath = outFile.relativeTo(appContext.filesDir).path
        log(
            "CARACAL_EXT_DISPLAY_PASS displayId=$extDisplayId size=${EXT_WIDTH}x$EXT_HEIGHT " +
                "barPixels=$barPixels diffPixels=$diffPixels capture=$relPath",
        )
        return true
    }

    private fun cleanupSession(session: SessionState, windowReader: ImageReader, displayReader: ImageReader) {
        CaracalHostService.setAutoLaunchWindowActivity(true)
        CaracalHostService.setTargetDisplayId(null)
        dismissPresentation(session.presentation)
        if (session.activeToken != 0L) CaracalHostNative.nativeSetWindowSurface(session.activeToken, null)
        session.clientProc?.destroyForcibly()
        session.compProc?.destroyForcibly()
        session.gpuBridge?.unbind()
        session.gpuBridge = null
        session.virtualDisplay?.release()
        windowReader.close()
        displayReader.close()
        ExternalDisplayHelpers.awaitCondition(BROKER_TIMEOUT_MS) {
            !CaracalHostNative.nativeIsCtrlConnected()
        }
    }

    private fun captureAnimatedFrames(token: Long, reader: ImageReader): Triple<Bitmap, Int, Int> {
        val rc = CaracalHostNative.nativeSetWindowSurface(token, reader.surface)
        check(rc == 0) { "nativeSetWindowSurface failed rc=$rc" }
        val frameA = ExternalDisplayHelpers.awaitNextBitmap(reader, FRAME_WAIT_MS)
        Thread.sleep(ANIMATION_WAIT_MS)
        val frameB = ExternalDisplayHelpers.awaitNextBitmap(reader, FRAME_WAIT_MS)

        val topLeft = frameA.getPixel(0, 0)
        check(ExternalDisplayHelpers.isBgColor(topLeft)) {
            "window (0,0) mismatch: rgb(${Color.red(topLeft)},${Color.green(topLeft)},${Color.blue(topLeft)})"
        }
        val barPixels = ExternalDisplayHelpers.countMovingBarPixels(frameA)
        val diffPixels = ExternalDisplayHelpers.countDifferentPixels(frameA, frameB)
        check(barPixels > MIN_BAR_PIXELS) { "Expected moving bar pixels > $MIN_BAR_PIXELS, got $barPixels" }
        check(diffPixels > 0) { "Expected live animation delta between frames" }
        log("ExtDisplay: window frameA/frameB verified barPixels=$barPixels diffPixels=$diffPixels")
        return Triple(frameB, barPixels, diffPixels)
    }

    private fun showPresentation(display: Display, frame: Bitmap): Presentation {
        lateinit var shown: Presentation
        val latch = CountDownLatch(1)
        activity.runOnUiThread {
            val view =
                ImageView(activity).apply {
                    setBackgroundColor(Color.BLACK)
                    scaleType = ImageView.ScaleType.FIT_CENTER
                    setImageBitmap(frame)
                }
            shown =
                Presentation(activity, display).apply {
                    requestWindowFeature(Window.FEATURE_NO_TITLE)
                    window?.let { WindowCompat.setDecorFitsSystemWindows(it, false) }
                    setContentView(view)
                    show()
                    window?.insetsController?.hide(WindowInsets.Type.systemBars())
                }
            latch.countDown()
        }
        check(latch.await(BROKER_TIMEOUT_MS, TimeUnit.MILLISECONDS)) { "Timed out showing Presentation" }
        return shown
    }

    private fun dismissPresentation(presentation: Presentation?) {
        if (presentation == null) return
        val latch = CountDownLatch(1)
        activity.runOnUiThread {
            runCatching { presentation.dismiss() }
            latch.countDown()
        }
        latch.await(BROKER_TIMEOUT_MS, TimeUnit.MILLISECONDS)
    }

    private fun ensureRootfs(rootfs: File): Boolean {
        val stagedTar = File(appContext.filesDir, "rootfs.tar.gz")
        return when {
            File(rootfs, "etc/debian_version").isFile -> true
            stagedTar.isFile -> {
                RootfsProvisioner.extractTarGz(stagedTar, rootfs)
                RootfsProvisioner.applyGuestOverlay(appContext, rootfs)
                true
            }
            else -> false
        }
    }

    private fun bindGpuService(capsDir: File, session: SessionState) {
        val gpuBridge = CaracalGpuBridge(appContext, log)
        session.gpuBridge = gpuBridge
        val gpuSock = File(capsDir, "gpu.sock")
        if (gpuBridge.bind()) {
            val gpuReady =
                ExternalDisplayHelpers.awaitCondition(BROKER_TIMEOUT_MS) {
                    gpuBridge.awaitConnected(GPU_POLL_MS) && gpuSock.exists()
                }
            log("ExtDisplay: :gpu ready=$gpuReady summary='${gpuBridge.getSummary()}'")
        } else {
            log("ExtDisplay: :gpu bind returned false; zero-copy may fall back to shm")
        }
    }

    private fun startBroker(sessionDir: File): Boolean {
        val ctrlSock = File(sessionDir, "ctrl.sock")
        CaracalHostService.start(appContext)
        return ExternalDisplayHelpers.awaitCondition(BROKER_TIMEOUT_MS) {
            ctrlSock.exists() && CaracalHostService.isRunning()
        }
    }

    private fun startGuest(
        dirs: GuestDirs,
        name: String,
        extraEnv: Map<String, String>,
    ): Process {
        val guestBin =
            listOf("/usr/local/bin/$name", "/usr/bin/$name").firstOrNull {
                File(dirs.rootfs, it.removePrefix("/")).exists()
            }
                ?: if (name == "test_wl_client" && !BuildConfig.DEBUG) {
                    error("test_wl_client is debug-only and not bundled in release builds")
                } else {
                    error("Missing guest binary $name")
                }
        val args =
            listOf(
                backend.traceboxFile.absolutePath,
                "-r",
                dirs.rootfs.absolutePath,
                "-l",
                backend.loaderFile.absolutePath,
                "-0",
                "--anon-exec",
                "-b",
                "${dirs.caps.absolutePath}:/run/caracal-host/caps",
                "-b",
                "${dirs.session.absolutePath}:/run/caracal-host/session",
                "-b",
                "${dirs.xdg.absolutePath}:/run/xdg",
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
                ) + extraEnv,
            )
        return pb.start().also { proc ->
            Thread {
                runCatching {
                    proc.inputStream.bufferedReader().useLines { lines ->
                        lines.forEach { log("ext_$name: $it") }
                    }
                }
            }
                .apply {
                    isDaemon = true
                    start()
                }
        }
    }

    private data class GuestDirs(
        val rootfs: File,
        val session: File,
        val xdg: File,
        val caps: File,
    )

    private class SessionState {
        var virtualDisplay: VirtualDisplay? = null
        var gpuBridge: CaracalGpuBridge? = null
        var compProc: Process? = null
        var clientProc: Process? = null
        var presentation: Presentation? = null
        var activeToken: Long = 0L
    }

    companion object {
        internal const val VIRTUAL_DISPLAY_NAME = "CaracalExternalTest"
        internal const val EXT_WIDTH = 960
        internal const val EXT_HEIGHT = 640
        internal const val EXT_DPI = 160
        internal const val MIN_BAR_PIXELS = 120
        private const val WIN_WIDTH = 320
        private const val WIN_HEIGHT = 240
        private const val SCALE_1X_FIXED16 = 65_536
        private const val REFRESH_MHZ = 60_000
        private const val BROKER_TIMEOUT_MS = 5_000L
        private const val GPU_POLL_MS = 100L
        private const val FRAME_WAIT_MS = 15_000L
        private const val ANIMATION_WAIT_MS = 120L
    }
}

private object ExternalDisplayHelpers {
    private const val CAPTURE_DIR = "captures"
    private const val CAPTURE_FILE = "external-display-render.png"
    private const val PNG_QUALITY = 100
    private const val POLL_MS = 50L
    private const val EXPECTED_BG_R = 0x33
    private const val EXPECTED_BG_G = 0x22
    private const val EXPECTED_BG_B = 0x11
    private const val CHANNEL_TOL = 8
    private const val BAR_MARGIN_Y = 16
    private const val BAR_BLUE_MIN = 180
    private const val BAR_RED_MAX = 60
    private const val BAR_GREEN_MIN = 120
    private const val SAMPLE_STEP_BG = 4
    private const val SAMPLE_STEP_BAR = 2
    private const val MIN_BG_PIXELS = 500

    fun createPrivateDisplay(displayManager: DisplayManager, reader: ImageReader): VirtualDisplay =
        checkNotNull(
            displayManager.createVirtualDisplay(
                ExternalDisplayShowcaseRunner.VIRTUAL_DISPLAY_NAME,
                ExternalDisplayShowcaseRunner.EXT_WIDTH,
                ExternalDisplayShowcaseRunner.EXT_HEIGHT,
                ExternalDisplayShowcaseRunner.EXT_DPI,
                reader.surface,
                0,
            ),
        ) {
            "createVirtualDisplay returned null"
        }

    fun verifyAndSaveCapture(filesDir: File, composed: Bitmap): File {
        val bgCount = countBgPixels(composed)
        val barCount = countMovingBarPixels(composed)
        check(bgCount > MIN_BG_PIXELS && barCount > ExternalDisplayShowcaseRunner.MIN_BAR_PIXELS) {
            "VirtualDisplay missing Wayland content (bg=$bgCount bar=$barCount)"
        }
        val dir = File(filesDir, CAPTURE_DIR).apply { mkdirs() }
        val outFile = File(dir, CAPTURE_FILE)
        FileOutputStream(outFile).use { composed.compress(Bitmap.CompressFormat.PNG, PNG_QUALITY, it) }
        check(outFile.isFile && outFile.length() > 0L) { "Failed to write ${outFile.absolutePath}" }
        return outFile
    }

    fun awaitWindowToken(timeoutMs: Long): Long {
        var token = 0L
        awaitCondition(timeoutMs) {
            token = CaracalHostService.firstWindowToken() ?: 0L
            token != 0L
        }
        check(token != 0L) { "Timed out waiting for Wayland window token" }
        return token
    }

    fun awaitNextBitmap(reader: ImageReader, timeoutMs: Long): Bitmap {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadline) {
            val image = reader.acquireLatestImage()
            if (image != null) return image.use { imageToBitmap(it) }
            Thread.sleep(POLL_MS)
        }
        error("Timed out waiting for ImageReader frame after ${timeoutMs}ms")
    }

    fun awaitComposedBitmap(reader: ImageReader, timeoutMs: Long): Bitmap {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadline) {
            val image = reader.acquireLatestImage()
            if (image != null) {
                val bmp = image.use { imageToBitmap(it) }
                if (countBgPixels(bmp) > MIN_BG_PIXELS) return bmp
            }
            Thread.sleep(POLL_MS)
        }
        error("Timed out waiting for composed VirtualDisplay frame after ${timeoutMs}ms")
    }

    fun isBgColor(pixel: Int): Boolean =
        abs(Color.red(pixel) - EXPECTED_BG_R) <= CHANNEL_TOL &&
            abs(Color.green(pixel) - EXPECTED_BG_G) <= CHANNEL_TOL &&
            abs(Color.blue(pixel) - EXPECTED_BG_B) <= CHANNEL_TOL

    fun countMovingBarPixels(bitmap: Bitmap): Int {
        var count = 0
        for (y in BAR_MARGIN_Y until (bitmap.height - BAR_MARGIN_Y) step SAMPLE_STEP_BAR) {
            for (x in 0 until bitmap.width step SAMPLE_STEP_BAR) {
                val p = bitmap.getPixel(x, y)
                if (
                    Color.blue(p) > BAR_BLUE_MIN &&
                        (Color.red(p) < BAR_RED_MAX || Color.green(p) > BAR_GREEN_MIN)
                ) {
                    count++
                }
            }
        }
        return count
    }

    fun countDifferentPixels(a: Bitmap, b: Bitmap): Int {
        var diff = 0
        for (y in BAR_MARGIN_Y until (a.height - BAR_MARGIN_Y) step SAMPLE_STEP_BAR) {
            for (x in 0 until a.width step SAMPLE_STEP_BAR) {
                if (a.getPixel(x, y) != b.getPixel(x, y)) diff++
            }
        }
        return diff
    }

    fun awaitCondition(timeoutMs: Long, predicate: () -> Boolean): Boolean {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadline) {
            if (predicate()) return true
            Thread.sleep(POLL_MS)
        }
        return predicate()
    }

    private fun countBgPixels(bitmap: Bitmap): Int {
        var count = 0
        for (y in 0 until bitmap.height step SAMPLE_STEP_BG) {
            for (x in 0 until bitmap.width step SAMPLE_STEP_BG) {
                if (isBgColor(bitmap.getPixel(x, y))) count++
            }
        }
        return count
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
