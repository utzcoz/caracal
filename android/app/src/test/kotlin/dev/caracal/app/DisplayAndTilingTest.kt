package dev.caracal.app

import android.content.Context
import android.view.Display
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class DisplayAndTilingTest {
    private val context: Context
        get() = ApplicationProvider.getApplicationContext()

    @Test
    fun displayPreferenceStoreResolvesPriorityOrderAndFallbacks() {
        val displays = listOf(Display.DEFAULT_DISPLAY, 2, 5)
        val builtIn = DisplayLaunchPreference.DEFAULT_DISPLAY
        val external = DisplayLaunchPreference.EXTERNAL_DISPLAY
        val auto = DisplayLaunchPreference.AUTO

        assertEquals(5, DisplayPreferenceStore.resolveTargetDisplayId(5, 2, builtIn, displays, 2))
        assertEquals(2, DisplayPreferenceStore.resolveTargetDisplayId(99, 2, builtIn, displays, 5))
        assertEquals(
            Display.DEFAULT_DISPLAY,
            DisplayPreferenceStore.resolveTargetDisplayId(null, 99, builtIn, displays, 5),
        )
        assertEquals(2, DisplayPreferenceStore.resolveTargetDisplayId(null, null, external, displays, null))
        assertEquals(
            Display.DEFAULT_DISPLAY,
            DisplayPreferenceStore.resolveTargetDisplayId(
                null,
                null,
                external,
                listOf(Display.DEFAULT_DISPLAY),
                null,
            ),
        )
        assertEquals(5, DisplayPreferenceStore.resolveTargetDisplayId(null, null, auto, displays, 5))
    }

    @Test
    fun displayPreferenceStoreAndWindowBoundsStorePersistAndClear() {
        DisplayPreferenceStore.clearAll(context)
        assertEquals(DisplayLaunchPreference.AUTO, DisplayPreferenceStore.getGlobalPreference(context))
        DisplayPreferenceStore.setGlobalPreference(context, DisplayLaunchPreference.EXTERNAL_DISPLAY)
        assertEquals(
            DisplayLaunchPreference.EXTERNAL_DISPLAY,
            DisplayPreferenceStore.getGlobalPreference(context),
        )
        assertNull(DisplayPreferenceStore.getAppDisplayOverride(context, "Firefox"))
        DisplayPreferenceStore.setAppDisplayOverride(context, "Docs - Firefox", 3)
        assertEquals(3, DisplayPreferenceStore.getAppDisplayOverride(context, "Firefox"))
        DisplayPreferenceStore.setAppDisplayOverride(context, "Firefox", null)
        assertNull(DisplayPreferenceStore.getAppDisplayOverride(context, "Firefox"))

        WindowBoundsStore.clearAll(context)
        assertEquals(0, WindowBoundsStore.count(context))
        WindowBoundsStore.save(context, "foot", 1280, 720)
        WindowBoundsStore.save(context, "kate", 1440, 900)
        assertEquals(2, WindowBoundsStore.count(context))
        assertEquals(2, WindowBoundsStore.clearAll(context))
        assertEquals(0, WindowBoundsStore.count(context))
        assertNull(WindowBoundsStore.load(context, "foot"))
    }

    @Test
    fun windowTilingHelperComputesSnapBoundsAndAltTabOrder() {
        val left = WindowTilingHelper.computeTileBounds(1920, 1080, WindowTilePosition.LEFT_HALF, 16)
        val right = WindowTilingHelper.computeTileBounds(1920, 1080, WindowTilePosition.RIGHT_HALF, 16)
        val max = WindowTilingHelper.computeTileBounds(1920, 1080, WindowTilePosition.MAXIMIZE, 16)
        val center = WindowTilingHelper.computeTileBounds(1920, 1080, WindowTilePosition.CENTER, 16)

        assertEquals(16, left.left)
        assertEquals(1904, right.right)
        assertEquals(left.width(), right.width())
        assertEquals(16, max.top)
        assertEquals(1064, max.bottom)
        assertEquals(1920, center.left + center.right)

        val tokens = listOf(10L, 20L, 30L)
        assertEquals(20L, WindowTilingHelper.resolveNextWindowToken(tokens, 10L))
        assertEquals(10L, WindowTilingHelper.resolveNextWindowToken(tokens, 30L))
        assertEquals(30L, WindowTilingHelper.resolveNextWindowToken(tokens, 10L, reverse = true))
        assertEquals(20L, WindowTilingHelper.resolveNextWindowToken(tokens, 30L, reverse = true))
        assertNull(WindowTilingHelper.resolveNextWindowToken(listOf(10L), 10L))
        assertNull(WindowTilingHelper.resolveNextWindowToken(emptyList(), 10L))
    }
}
