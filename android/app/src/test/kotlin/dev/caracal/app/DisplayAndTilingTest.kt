package dev.caracal.app

import android.content.Context
import android.content.Intent
import android.graphics.Rect
import android.view.Display
import android.view.View
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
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

    @Test
    fun windowHudFormatterCapsVisibleEntriesAndFormatsBounds() {
        val tokens = (1L..9L).toList()
        val titles = tokens.associateWith { if (it == 5L) "  " else "App $it" }
        val entries = WindowHudFormatter.buildSwitcherEntries(tokens, titles, 5L, "Linux App")
        assertEquals(WindowHudFormatter.MAX_VISIBLE_SWITCHER_ENTRIES, entries.size)
        assertEquals(1, entries.count { it.selected })
        val selected = entries.first { it.selected }
        assertEquals(5L, selected.token)
        assertEquals("Linux App", selected.title)
        assertEquals(
            R.string.window_tile_left_half,
            WindowHudFormatter.tileLabelResId(WindowTilePosition.LEFT_HALF),
        )
        assertEquals(
            "Snap Left · 1256×2526",
            WindowHudFormatter.formatBoundsBadge("Snap Left", Rect(16, 16, 1272, 2542)),
        )
    }

    @Test
    fun windowOverlayHudLifecycleIsNonBlockingAndUpdatesState() {
        val intent =
            Intent(context, CaracalWindowActivity::class.java).apply {
                putExtra(CaracalWindowActivity.EXTRA_WINDOW_TITLE, "Kate")
            }
        val controller = Robolectric.buildActivity(CaracalWindowActivity::class.java, intent).create()
        val activity = controller.get()
        val hud = activity.overlayHud
        assertEquals(View.GONE, hud.visibility)
        assertFalse(hud.isFocusable)
        assertFalse(hud.isClickable)

        val entries =
            listOf(
                WindowSwitchEntry(1L, "Foot", selected = false),
                WindowSwitchEntry(42L, "Kate", selected = true),
            )
        hud.showSwitcher(entries, darkTheme = true)
        assertEquals(View.VISIBLE, hud.visibility)
        assertEquals(listOf("Foot", "Kate"), hud.lastSwitcherTitles)

        hud.showTileBadge("Center · 1920×1920", darkTheme = false)
        assertEquals(View.VISIBLE, hud.visibility)
        assertEquals("Center · 1920×1920", hud.lastTileBadgeText)

        hud.dismiss()
        assertEquals(View.GONE, hud.visibility)
        controller.destroy()
    }

    @Test
    fun xrSpatialPanelTilingAndRelativePointerDeltaEncoding() {
        val xrW = 2560
        val xrH = 2558
        val scale = DisplayScalePolicy.computeFractionalScaleFixed16(2.0f)
        assertEquals(1280, DisplayScalePolicy.logicalDimensionFixed16(xrW, scale))
        assertEquals(1279, DisplayScalePolicy.logicalDimensionFixed16(xrH, scale))

        val left = WindowTilingHelper.computeTileBounds(xrW, xrH, WindowTilePosition.LEFT_HALF, 16)
        val right = WindowTilingHelper.computeTileBounds(xrW, xrH, WindowTilePosition.RIGHT_HALF, 16)
        val center = WindowTilingHelper.computeTileBounds(xrW, xrH, WindowTilePosition.CENTER, 16)
        val max = WindowTilingHelper.computeTileBounds(xrW, xrH, WindowTilePosition.MAXIMIZE, 16)
        assertTrue(left.right < right.left)
        assertEquals(left.width(), right.width())
        assertTrue(center.width() in 1800..1950 && center.height() in 1950..2050)
        assertEquals(Rect(16, 16, xrW - 16, xrH - 16), max)

        assertEquals(384 to -128, RelativePointerInput.encodeDelta(1.5f, -0.5f))
        assertEquals(0 to 0, RelativePointerInput.encodeDelta(Float.NaN, Float.POSITIVE_INFINITY))
        val (clampedPos, clampedNeg) = RelativePointerInput.encodeDelta(999_999f, -999_999f)
        assertEquals(32767 * 256, clampedPos)
        assertEquals(-32767 * 256, clampedNeg)
    }
}
