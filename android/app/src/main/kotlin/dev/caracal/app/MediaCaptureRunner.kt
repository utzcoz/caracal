package dev.caracal.app

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.PixelFormat
import android.media.Image
import android.media.ImageReader
import android.view.View
import android.widget.LinearLayout
import android.widget.TextView
import dev.caracal.backend.tracebox.TraceboxBackend
import dev.caracal.protocol.CaracalHostNative
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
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

    private fun captureAppStore(name: String): Boolean {
        val hostArch = HostArchitecture.detect()
        val catalog = CatalogManager.loadVerifiedCatalog(appContext)
        val rootfs = File(appContext.filesDir, "rootfs")
        val installed = AppStoreManager.detectInstalledPackages(rootfs, hostArch)
        val compatible = catalog.compatibleApps(hostArch)
        val hidden = catalog.incompatibleCount(hostArch)

        val outDir = File(appContext.filesDir, MEDIA_ROOT).apply { mkdirs() }
        val outFile = File(outDir, "$name.png")
        val latch = CountDownLatch(1)
        var renderErr: Throwable? = null
        activity.runOnUiThread {
            try {
                val root =
                    MediaCaptureHelpers.buildStoreSnapshotView(
                        activity,
                        hostArch,
                        compatible,
                        hidden,
                        installed,
                    )
                MediaCaptureHelpers.renderViewToPng(root, STORE_W, STORE_H, outFile)
            } catch (e: IOException) {
                renderErr = e
            } catch (e: IllegalStateException) {
                renderErr = e
            } finally {
                latch.countDown()
            }
        }
        check(latch.await(UI_TIMEOUT_MS, TimeUnit.MILLISECONDS)) { "Timed out rendering store snapshot" }
        renderErr?.let { throw it }
        val relPath = outFile.relativeTo(appContext.filesDir).path
        log("CARACAL_MEDIA_CAPTURE_PASS name=$name frames=1 file=$relPath")
        return true
    }

    companion object {
        const val EXTRA_MODE = "media_mode"
        const val EXTRA_NAME = "media_name"
        const val EXTRA_CMD = "media_cmd"
        const val EXTRA_WIDTH = "media_width"
        const val EXTRA_HEIGHT = "media_height"
        const val EXTRA_FRAMES = "media_frames"
        const val EXTRA_INTERVAL_MS = "media_interval_ms"
        const val EXTRA_RESIZE = "media_resize"

        private const val MODE_WAYLAND = "wayland"
        private const val MODE_STORE = "store"
        private const val DEFAULT_NAME = "capture"
        private const val MEDIA_ROOT = "media"
        private const val DEFAULT_WIDTH = 840
        private const val DEFAULT_HEIGHT = 540
        private const val DEFAULT_FRAMES = 32
        private const val DEFAULT_INTERVAL_MS = 120L
        private const val STORE_W = 840
        private const val STORE_H = 920
        private const val UI_TIMEOUT_MS = 10_000L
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
    private const val STORE_PAD = 28
    private const val STORE_SECTION_GAP = 16
    private const val STORE_MAX_CARDS = 4
    private val STORE_CATEGORIES =
        listOf("All", "Installed", "Development", "Network", "Office", "Graphics", "System")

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

    fun buildStoreSnapshotView(
        activity: Activity,
        hostArch: HostArchitecture,
        compatible: List<CatalogManager.CatalogApp>,
        hiddenCount: Int,
        installedPackages: Set<String>,
    ): LinearLayout {
        val summaryView =
            TextView(activity).apply {
                text = "${compatible.size} compatible · $hiddenCount other-arch hidden"
            }
        val list = LinearLayout(activity).apply { orientation = LinearLayout.VERTICAL }
        val sorted = compatible.sortedByDescending {
            AppStoreManager.isInstalled(it, installedPackages, hostArch)
        }
        val noop = AppStoreViews.CardCallbacks({}, {}, {}, {})
        for (app in sorted.take(STORE_MAX_CARDS)) {
            val isInst = AppStoreManager.isInstalled(app, installedPackages, hostArch)
            list.addView(AppStoreViews.buildAppCard(activity, app, hostArch, isInst, false, noop))
        }
        val sectionLp =
            LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.MATCH_PARENT,
                    LinearLayout.LayoutParams.WRAP_CONTENT,
                )
                .apply { topMargin = STORE_SECTION_GAP }
        return LinearLayout(activity).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(Color.parseColor(AppStoreViews.COLOR_BG))
            setPadding(STORE_PAD, STORE_PAD, STORE_PAD, STORE_PAD)
            addView(AppStoreViews.buildHeader(activity, hostArch, summaryView))
            addView(AppStoreViews.buildSearchInput(activity), sectionLp)
            addView(AppStoreViews.buildCategoryStrip(activity, STORE_CATEGORIES, "All") {}, sectionLp)
            addView(list, sectionLp)
        }
    }

    fun renderViewToPng(view: View, width: Int, height: Int, outFile: File) {
        val wSpec = View.MeasureSpec.makeMeasureSpec(width, View.MeasureSpec.EXACTLY)
        val hSpec = View.MeasureSpec.makeMeasureSpec(height, View.MeasureSpec.AT_MOST)
        view.measure(wSpec, hSpec)
        val actualH = view.measuredHeight.coerceAtLeast(1)
        view.layout(0, 0, width, actualH)
        val bmp = Bitmap.createBitmap(width, actualH, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bmp)
        view.draw(canvas)
        FileOutputStream(outFile).use { bmp.compress(Bitmap.CompressFormat.PNG, PNG_QUALITY, it) }
        bmp.recycle()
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
