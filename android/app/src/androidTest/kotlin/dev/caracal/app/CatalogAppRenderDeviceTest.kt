package dev.caracal.app

import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.view.Display
import android.view.PixelCopy
import android.view.SurfaceView
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import dev.caracal.backend.tracebox.TraceboxBackend
import dev.caracal.protocol.CaracalHostNative
import java.io.File
import java.io.FileOutputStream
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class CatalogAppRenderDeviceTest {
    @Test
    fun verifyCatalogAppLaunchesAndRenders() {
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val context = instrumentation.targetContext
        val args = InstrumentationRegistry.getArguments()
        val requestedId = args.getString(ARG_APP_ID)?.trim().orEmpty()
        val timeoutMs = args.getString(ARG_TIMEOUT_MS)?.toLongOrNull() ?: DEFAULT_TIMEOUT_MS
        val settleMs = args.getString(ARG_SETTLE_MS)?.toLongOrNull() ?: DEFAULT_SETTLE_MS

        val store = AppStoreManager(context, TraceboxBackend(context))
        val hostArch = HostArchitecture.detect()
        val rootfsReady = store.isRootfsReady()
        if (requestedId.isEmpty()) {
            assumeTrue("Debian 13 rootfs not ready for catalog render check", rootfsReady)
        } else {
            assertTrue("Debian 13 rootfs is not ready", rootfsReady)
        }

        val catalog = CatalogManager.loadVerifiedCatalog(context).apps
        val installed = store.detectInstalledPackages(hostArch)
        val app = resolveTargetApp(catalog, installed, hostArch, requestedId)
        assertTrue(
            "App '${app.id}' does not support host arch ${hostArch.catalogArch}",
            app.supports(hostArch),
        )
        assertTrue(
            "App '${app.id}' is not installed (packages=${app.resolveFor(hostArch).packages})",
            AppStoreManager.isInstalled(app, installed, hostArch),
        )

        val mainIntent =
            Intent(context, MainActivity::class.java).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
            }
        context.startActivity(mainIntent)
        Thread.sleep(FOREGROUND_SETTLE_MS)

        CaracalWindowActivity.resetTrackedState()
        try {
            runLaunchAndVerify(context, store, app, hostArch, timeoutMs, settleMs)
        } finally {
            // Stop the compositor first so PTRACE_O_EXITKILL tears down multi-process
            // trees (e.g. Gecko/Thunderbird) cleanly before closing Android windows.
            AppStoreManager.stopCompositor(context)
            CaracalWindowActivity.finishAllTracked()
            CaracalHostService.stop(context)
        }
    }

    private fun runLaunchAndVerify(
        context: Context,
        store: AppStoreManager,
        app: CatalogManager.CatalogApp,
        hostArch: HostArchitecture,
        timeoutMs: Long,
        settleMs: Long,
    ) {
        val result = store.launchApp(app, hostArch, launchDisplayId = Display.DEFAULT_DISPLAY)
        assertTrue("launchApp(${app.id}) failed: ${result.message}", result.success)
        assertTrue("Compositor ctrl socket did not connect", CaracalHostNative.nativeIsCtrlConnected())

        val deadlineMs = System.currentTimeMillis() + timeoutMs
        val initial = awaitRenderedWindow(timeoutMs)
        assertNotNull("Timed out waiting for rendered window for '${app.id}'", initial)
        Thread.sleep(settleMs)

        val capture = captureUntilValid(context, app.id, deadlineMs)
        val summary =
            "CARACAL_APP_RENDER_RESULT id=${app.id} ok=${capture.metrics.isValidRender()} " +
                "title='${capture.candidate.window.title}' " +
                "window=${capture.candidate.window.width}x${capture.candidate.window.height} " +
                "content=${capture.contentW}x${capture.contentH} " +
                "surface=${capture.candidate.surfaceView.width}x${capture.candidate.surfaceView.height} " +
                "frames=${capture.frames} colors=${capture.metrics.uniqueColors} " +
                "spread=${capture.metrics.maxChannelSpread} nonBg=${capture.metrics.nonBackgroundSamples}"
        Log.i(TAG, summary)
        assertTrue("Invalid rendered content for '${app.id}': $summary", capture.metrics.isValidRender())
    }

    private fun captureUntilValid(
        context: Context,
        appId: String,
        deadlineMs: Long,
    ): CaptureResult {
        var last: CaptureResult? = null
        var lastCopyResult = PixelCopy.ERROR_UNKNOWN
        do {
            for (candidate in selectRenderedWindows()) {
                val (copyResult, capture) = attemptCaptureCandidate(context, appId, candidate)
                lastCopyResult = copyResult
                if (capture != null) {
                    last = capture
                    if (capture.metrics.isValidRender()) return capture
                }
            }
            Thread.sleep(CAPTURE_RETRY_MS)
        } while (System.currentTimeMillis() < deadlineMs)
        return checkNotNull(last) {
            "PixelCopy failed for '$appId' until timeout (last code=$lastCopyResult)"
        }
    }

    private fun attemptCaptureCandidate(
        context: Context,
        appId: String,
        candidate: RenderedCandidate,
    ): Pair<Int, CaptureResult?> {
        val packed = CaracalHostNative.nativeGetWindowContentSize(candidate.window.token)
        val contentW = (packed ushr CONTENT_SIZE_SHIFT).toInt()
        val contentH = (packed and CONTENT_SIZE_MASK).toInt()
        return if (contentW <= 0 || contentH <= 0) {
            PixelCopy.ERROR_UNKNOWN to null
        } else {
            val frames = CaracalHostNative.nativeGetFrameCount(candidate.window.token)
            val attempt = captureAndSaveSurface(context, appId, candidate.surfaceView)
            val capture = attempt.metrics?.let { CaptureResult(candidate, contentW, contentH, frames, it) }
            attempt.copyResult to capture
        }
    }

    private fun resolveTargetApp(
        catalog: List<CatalogManager.CatalogApp>,
        installed: Set<String>,
        hostArch: HostArchitecture,
        requestedId: String,
    ): CatalogManager.CatalogApp =
        if (requestedId.isNotEmpty()) {
            checkNotNull(catalog.firstOrNull { it.id == requestedId }) {
                "Requested app '$requestedId' not found in bundled catalog"
            }
        } else {
            val fallback = FALLBACK_BASELINE_IDS.firstNotNullOfOrNull { id ->
                catalog.firstOrNull { it.id == id && AppStoreManager.isInstalled(it, installed, hostArch) }
            }
            assumeTrue(
                "No baseline catalog app installed from $FALLBACK_BASELINE_IDS",
                fallback != null,
            )
            checkNotNull(fallback)
        }

    private fun awaitRenderedWindow(timeoutMs: Long): RenderedCandidate? {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadline) {
            val candidate = selectRenderedWindows().firstOrNull()
            if (candidate != null) return candidate
            Thread.sleep(POLL_MS)
        }
        return null
    }

    private fun selectRenderedWindows(): List<RenderedCandidate> {
        val candidates =
            CaracalHostService.activeWindows().mapNotNull { win ->
                val trackedSize = CaracalWindowActivity.trackedSurfaces[win.token]
                val surfaceView =
                    CaracalWindowActivity.trackedSurfaceViews[win.token]?.get()
                        ?: CaracalWindowActivity.activeSurfaceView?.get()
                val frames = CaracalHostNative.nativeGetFrameCount(win.token)
                val ready =
                    win.width > 0 &&
                        win.height > 0 &&
                        trackedSize != null &&
                        trackedSize.first > 0 &&
                        trackedSize.second > 0 &&
                        surfaceView != null &&
                        surfaceView.width > 0 &&
                        surfaceView.height > 0 &&
                        surfaceView.holder.surface.isValid &&
                        frames >= MIN_FRAMES
                if (ready) {
                    RenderedCandidate(win, checkNotNull(surfaceView), frames)
                } else {
                    null
                }
            }
        return candidates.sortedWith(
            compareByDescending<RenderedCandidate> { it.window.width.toLong() * it.window.height.toLong() }
                .thenByDescending { it.frames },
        )
    }

    private fun captureAndSaveSurface(
        context: Context,
        appId: String,
        surfaceView: SurfaceView,
    ): PixelCopyAttempt {
        val width = surfaceView.width
        val height = surfaceView.height
        assertTrue(
            "Expected positive SurfaceView size for '$appId', got ${width}x$height",
            width > 0 && height > 0,
        )
        val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        val latch = CountDownLatch(1)
        var copyResult = PixelCopy.ERROR_UNKNOWN
        PixelCopy.request(
            surfaceView,
            bitmap,
            { result ->
                copyResult = result
                latch.countDown()
            },
            Handler(Looper.getMainLooper()),
        )
        assertTrue(
            "PixelCopy timed out for '$appId'",
            latch.await(PIXEL_COPY_TIMEOUT_SECONDS, TimeUnit.SECONDS),
        )
        val metrics =
            if (copyResult == PixelCopy.SUCCESS) {
                val outDir = File(context.cacheDir, RENDER_CACHE_DIR).apply { mkdirs() }
                val outFile = File(outDir, "$appId.png")
                FileOutputStream(outFile).use { fos ->
                    bitmap.compress(Bitmap.CompressFormat.PNG, PNG_QUALITY, fos)
                }
                RenderSurfaceVerifier.analyzeBitmap(bitmap)
            } else {
                null
            }
        return PixelCopyAttempt(copyResult, metrics)
    }

    private data class PixelCopyAttempt(val copyResult: Int, val metrics: RenderMetrics?)

    private data class RenderedCandidate(
        val window: CaracalHostService.WindowInfo,
        val surfaceView: SurfaceView,
        val frames: Long,
    )

    private data class CaptureResult(
        val candidate: RenderedCandidate,
        val contentW: Int,
        val contentH: Int,
        val frames: Long,
        val metrics: RenderMetrics,
    )

    companion object {
        private const val TAG = "Caracal"
        private const val ARG_APP_ID = "app_id"
        private const val ARG_TIMEOUT_MS = "timeout_ms"
        private const val ARG_SETTLE_MS = "settle_ms"
        private const val RENDER_CACHE_DIR = "catalog-renders"
        private const val DEFAULT_TIMEOUT_MS = 35_000L
        private const val DEFAULT_SETTLE_MS = 1_500L
        private const val CAPTURE_RETRY_MS = 1_000L
        private const val FOREGROUND_SETTLE_MS = 800L
        private const val POLL_MS = 250L
        private const val MIN_FRAMES = 1L
        private const val PIXEL_COPY_TIMEOUT_SECONDS = 10L
        private const val PNG_QUALITY = 100
        private const val CONTENT_SIZE_SHIFT = 32
        private const val CONTENT_SIZE_MASK = 0xFFFF_FFFFL
        private val FALLBACK_BASELINE_IDS = listOf("foot", "kcalc", "kwrite", "libreoffice")
    }
}
