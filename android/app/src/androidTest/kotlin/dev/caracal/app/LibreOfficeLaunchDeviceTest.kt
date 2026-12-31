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
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class LibreOfficeLaunchDeviceTest {
    @Test
    fun libreOfficeLaunchesOnPhoneDisplay() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val catalog = CatalogManager.loadVerifiedCatalog(context).apps
        val libreOffice = catalog.firstOrNull { it.id == "libreoffice" }
        assertNotNull("Expected libreoffice in bundled catalog", libreOffice)
        val app = checkNotNull(libreOffice)
        val store = AppStoreManager(context, TraceboxBackend(context))
        val hostArch = HostArchitecture.detect()
        val installed = store.detectInstalledPackages(hostArch)
        assumeTrue(
            "LibreOffice is not installed in Debian 13 rootfs",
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
            val result = store.launchApp(app, launchDisplayId = Display.DEFAULT_DISPLAY)
            assertTrue("launchApp failed: ${result.message}", result.success)
            assertTrue(
                "Expected compositor control socket connected",
                CaracalHostNative.nativeIsCtrlConnected(),
            )

            val state = awaitLibreOfficeWindow()
            assertNotNull("Expected active LibreOffice window in CaracalHostService", state.window)
            val win = checkNotNull(state.window)
            assertTrue(
                "Expected CaracalWindowActivity focused with LibreOffice title, got '${state.resumedTitle}'",
                state.resumedTitle?.contains("LibreOffice", ignoreCase = true) == true,
            )
            assertTrue(
                "Expected non-zero CaracalWindowActivity surface, got ${state.surfaceSize}",
                state.surfaceSize != null && state.surfaceSize.first > 0 && state.surfaceSize.second > 0,
            )
            val frameCount = awaitFramesAndSettle(win.token)
            val packed = CaracalHostNative.nativeGetWindowContentSize(win.token)
            val contentW = (packed ushr CONTENT_SIZE_SHIFT).toInt()
            val contentH = (packed and CONTENT_SIZE_MASK).toInt()
            val surfaceView = CaracalWindowActivity.activeSurfaceView?.get()
            assertNotNull("Expected active SurfaceView for PixelCopy", surfaceView)
            val uniqueColors = captureAndVerifySurface(context, checkNotNull(surfaceView))
            Log.i(
                TAG,
                "LIBREOFFICE_LAUNCH_TEST ok=true title='${win.title}' " +
                    "window=${win.width}x${win.height} content=${contentW}x$contentH " +
                    "surface=${state.surfaceSize?.first}x${state.surfaceSize?.second} " +
                    "frames=$frameCount colors=$uniqueColors",
            )
        } finally {
            AppStoreManager.stopCompositor(context)
            CaracalHostService.stop(context)
        }
    }

    private fun awaitFramesAndSettle(token: Long): Long {
        val deadline = System.currentTimeMillis() + FRAME_TIMEOUT_MS
        var count = 0L
        while (System.currentTimeMillis() < deadline) {
            count = CaracalHostNative.nativeGetFrameCount(token)
            if (count >= MIN_FRAME_COUNT) {
                break
            }
            Thread.sleep(POLL_MS)
        }
        assertTrue("Expected at least $MIN_FRAME_COUNT rendered frames, got $count", count >= MIN_FRAME_COUNT)
        Thread.sleep(RENDER_SETTLE_MS)
        return CaracalHostNative.nativeGetFrameCount(token)
    }

    private fun captureAndVerifySurface(context: Context, surfaceView: SurfaceView): Int {
        val width = surfaceView.width
        val height = surfaceView.height
        assertTrue("Expected positive SurfaceView size, got ${width}x$height", width > 0 && height > 0)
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
        assertTrue("PixelCopy timed out", latch.await(PIXEL_COPY_TIMEOUT_SECONDS, TimeUnit.SECONDS))
        assertEquals("PixelCopy failed with code $copyResult", PixelCopy.SUCCESS, copyResult)

        val outFile = File(context.cacheDir, CAPTURE_FILE_NAME)
        FileOutputStream(outFile).use { fos ->
            bitmap.compress(Bitmap.CompressFormat.PNG, PNG_QUALITY, fos)
        }
        val colors = HashSet<Int>()
        val stepX = (width / SAMPLE_GRID).coerceAtLeast(1)
        val stepY = (height / SAMPLE_GRID).coerceAtLeast(1)
        var y = 0
        while (y < height) {
            var x = 0
            while (x < width) {
                colors.add(bitmap.getPixel(x, y))
                x += stepX
            }
            y += stepY
        }
        assertTrue(
            "Expected non-trivial rendered variance, got ${colors.size} colors",
            colors.size >= MIN_COLORS,
        )
        return colors.size
    }

    private fun awaitLibreOfficeWindow(): WindowSnapshot {
        val deadline = System.currentTimeMillis() + WINDOW_TIMEOUT_MS
        var snapshot = WindowSnapshot(null, null, null)
        while (System.currentTimeMillis() < deadline) {
            val window =
                CaracalHostService.activeWindows().firstOrNull {
                    it.width > 0 && it.height > 0 && it.title.contains("LibreOffice", ignoreCase = true)
                }
            val resumedTitle = CaracalWindowActivity.lastResumedTitle
            val surfaceSize = CaracalWindowActivity.lastSurfaceSize
            snapshot = WindowSnapshot(window, resumedTitle, surfaceSize)
            val activityReady =
                resumedTitle?.contains("LibreOffice", ignoreCase = true) == true &&
                    surfaceSize != null &&
                    surfaceSize.first > 0 &&
                    surfaceSize.second > 0
            if (window != null && activityReady) {
                break
            }
            Thread.sleep(POLL_MS)
        }
        return snapshot
    }

    private data class WindowSnapshot(
        val window: CaracalHostService.WindowInfo?,
        val resumedTitle: String?,
        val surfaceSize: Pair<Int, Int>?,
    )

    companion object {
        private const val TAG = "Caracal"
        private const val CAPTURE_FILE_NAME = "libreoffice-surface.png"
        private const val FOREGROUND_SETTLE_MS = 1_000L
        private const val WINDOW_TIMEOUT_MS = 25_000L
        private const val FRAME_TIMEOUT_MS = 15_000L
        private const val RENDER_SETTLE_MS = 2_000L
        private const val POLL_MS = 250L
        private const val MIN_FRAME_COUNT = 2L
        private const val PIXEL_COPY_TIMEOUT_SECONDS = 10L
        private const val PNG_QUALITY = 100
        private const val SAMPLE_GRID = 32
        private const val MIN_COLORS = 4
        private const val CONTENT_SIZE_SHIFT = 32
        private const val CONTENT_SIZE_MASK = 0xFFFF_FFFFL
    }
}
