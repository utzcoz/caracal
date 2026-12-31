package dev.caracal.app

import android.content.Context
import android.content.Intent
import android.util.Log
import android.view.Display
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import dev.caracal.backend.tracebox.TraceboxBackend
import dev.caracal.protocol.CaracalHostNative
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class MultiAppLaunchDeviceTest {
    @Test
    fun multipleLinuxAppsLaunchConcurrently() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val apps = loadTargetApps(context)
        val store = AppStoreManager(context, TraceboxBackend(context))
        val hostArch = HostArchitecture.detect()
        val installed = store.detectInstalledPackages(hostArch)
        assumeTrue(
            "Multi-app targets $TARGET_APP_IDS are not all installed in rootfs",
            apps.all { AppStoreManager.isInstalled(it, installed, hostArch) },
        )

        val mainIntent =
            Intent(context, MainActivity::class.java).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
            }
        context.startActivity(mainIntent)
        Thread.sleep(FOREGROUND_SETTLE_MS)

        CaracalWindowActivity.resetTrackedState()
        try {
            launchAllApps(store, apps)
            val matched = awaitAllWindowsAndSurfaces()
            Thread.sleep(STABILITY_HOLD_MS)

            val finalWindows = CaracalHostService.activeWindows()
            assertTrue("Expected compositor control socket alive", CaracalHostNative.nativeIsCtrlConnected())
            assertTrue(
                "Expected >= 3 active windows after hold, got ${finalWindows.map { it.title }}",
                finalWindows.size >= TARGET_APP_IDS.size,
            )
            logSummary(finalWindows, matched)
        } finally {
            AppStoreManager.stopCompositor(context)
            CaracalHostService.stop(context)
        }
    }

    private fun loadTargetApps(context: Context): List<CatalogManager.CatalogApp> {
        val catalog = CatalogManager.loadVerifiedCatalog(context).apps
        val apps = TARGET_APP_IDS.mapNotNull { id -> catalog.firstOrNull { it.id == id } }
        assertTrue(
            "Expected all target apps $TARGET_APP_IDS in catalog, found ${apps.map { it.id }}",
            apps.size == TARGET_APP_IDS.size,
        )
        return apps
    }

    private fun launchAllApps(
        store: AppStoreManager,
        apps: List<CatalogManager.CatalogApp>,
    ) {
        apps.forEachIndexed { index, app ->
            val result = store.launchApp(app, launchDisplayId = Display.DEFAULT_DISPLAY)
            assertTrue("launchApp(${app.id}) failed: ${result.message}", result.success)
            assertTrue(
                "Compositor ctrl socket disconnected after launching ${app.id}",
                CaracalHostNative.nativeIsCtrlConnected(),
            )
            if (index < apps.lastIndex) {
                Thread.sleep(LAUNCH_STAGGER_MS)
            }
        }
    }

    private fun awaitAllWindowsAndSurfaces(): List<CaracalHostService.WindowInfo> {
        val deadline = System.currentTimeMillis() + WINDOW_TIMEOUT_MS
        var lastActive = emptyList<CaracalHostService.WindowInfo>()
        var matched = emptyList<CaracalHostService.WindowInfo>()
        while (System.currentTimeMillis() < deadline) {
            lastActive = CaracalHostService.activeWindows().filter { it.width > 0 && it.height > 0 }
            matched = matchExpectedWindows(lastActive)
            val allSurfacesReady =
                matched.size == EXPECTED_PATTERNS.size &&
                    matched.all { win ->
                        val size = CaracalWindowActivity.trackedSurfaces[win.token]
                        CaracalWindowActivity.trackedTitles.containsKey(win.token) &&
                            size != null &&
                            size.first > 0 &&
                            size.second > 0
                    }
            if (allSurfacesReady) {
                return matched
            }
            Thread.sleep(POLL_MS)
        }
        val activeDesc = lastActive.map { "${it.token}:${it.title}(${it.width}x${it.height})" }
        val titlesDesc = CaracalWindowActivity.trackedTitles.entries.map { "${it.key}:${it.value}" }
        val surfDesc = CaracalWindowActivity.trackedSurfaces.entries.map { "${it.key}:${it.value}" }
        throw AssertionError(
            "Timed out waiting for all 3 app windows/surfaces. active=$activeDesc " +
                "titles=$titlesDesc surfaces=$surfDesc",
        )
    }

    private fun matchExpectedWindows(
        active: List<CaracalHostService.WindowInfo>,
    ): List<CaracalHostService.WindowInfo> {
        val usedTokens = HashSet<Long>()
        val result = ArrayList<CaracalHostService.WindowInfo>()
        for (patterns in EXPECTED_PATTERNS) {
            val found = active.firstOrNull { win ->
                win.token !in usedTokens && patterns.any { p -> win.title.contains(p, ignoreCase = true) }
            }
            if (found != null) {
                usedTokens.add(found.token)
                result.add(found)
            }
        }
        return result
    }

    private fun logSummary(
        active: List<CaracalHostService.WindowInfo>,
        matched: List<CaracalHostService.WindowInfo>,
    ) {
        val windows = matched.map { "${it.token}:${it.title}(${it.width}x${it.height})" }
        val surfaces = matched.map { win ->
            val sz = CaracalWindowActivity.trackedSurfaces[win.token]
            "${win.token}:${sz?.first}x${sz?.second}"
        }
        Log.i(
            TAG,
            "MULTI_APP_LAUNCH_TEST ok=true active=${active.size} windows=$windows surfaces=$surfaces",
        )
    }

    companion object {
        private const val TAG = "Caracal"
        private const val FOREGROUND_SETTLE_MS = 1_000L
        private const val LAUNCH_STAGGER_MS = 1_500L
        private const val WINDOW_TIMEOUT_MS = 30_000L
        private const val STABILITY_HOLD_MS = 2_000L
        private const val POLL_MS = 250L
        private val TARGET_APP_IDS = listOf("foot", "kcalc", "libreoffice")
        private val EXPECTED_PATTERNS =
            listOf(
                listOf("foot"),
                listOf("kcalc"),
                listOf("libreoffice"),
            )
    }
}
