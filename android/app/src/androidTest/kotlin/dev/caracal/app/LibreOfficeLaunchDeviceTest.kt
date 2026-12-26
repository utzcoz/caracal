package dev.caracal.app

import android.content.Intent
import android.util.Log
import android.view.Display
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import dev.caracal.backend.tracebox.TraceboxBackend
import dev.caracal.protocol.CaracalHostNative
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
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

        val mainIntent =
            Intent(context, MainActivity::class.java).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
            }
        context.startActivity(mainIntent)
        Thread.sleep(FOREGROUND_SETTLE_MS)

        CaracalWindowActivity.resetTrackedState()
        val store = AppStoreManager(context, TraceboxBackend(context))
        try {
            val result = store.launchApp(app, launchDisplayId = Display.DEFAULT_DISPLAY)
            assertTrue("launchApp failed: ${result.message}", result.success)
            assertTrue(
                "Expected compositor control socket connected",
                CaracalHostNative.nativeIsCtrlConnected(),
            )

            val state = awaitLibreOfficeWindow()
            assertNotNull("Expected active LibreOffice window in CaracalHostService", state.window)
            assertTrue(
                "Expected CaracalWindowActivity focused with LibreOffice title, got '${state.resumedTitle}'",
                state.resumedTitle?.contains("LibreOffice", ignoreCase = true) == true,
            )
            assertTrue(
                "Expected non-zero CaracalWindowActivity surface, got ${state.surfaceSize}",
                state.surfaceSize != null && state.surfaceSize.first > 0 && state.surfaceSize.second > 0,
            )
            Log.i(
                TAG,
                "LIBREOFFICE_LAUNCH_TEST ok=true title='${state.window?.title}' " +
                    "window=${state.window?.width}x${state.window?.height} " +
                    "surface=${state.surfaceSize?.first}x${state.surfaceSize?.second}",
            )
        } finally {
            AppStoreManager.stopCompositor(context)
            CaracalHostService.stop(context)
        }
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
        private const val FOREGROUND_SETTLE_MS = 1_000L
        private const val WINDOW_TIMEOUT_MS = 25_000L
        private const val POLL_MS = 250L
    }
}
