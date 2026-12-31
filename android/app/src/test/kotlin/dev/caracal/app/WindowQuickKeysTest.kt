package dev.caracal.app

import android.content.Intent
import android.widget.Button
import android.widget.HorizontalScrollView
import android.widget.LinearLayout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class WindowQuickKeysTest {
    @Test
    fun windowActivityRendersQuickKeysBarWithExpectedLabels() {
        val intent =
            Intent().apply {
                setClassName("dev.caracal.app", CaracalWindowActivity::class.java.name)
                putExtra(CaracalWindowActivity.EXTRA_WINDOW_TITLE, "Foot")
            }
        val controller = Robolectric.buildActivity(CaracalWindowActivity::class.java, intent).create()
        try {
            val strip =
                controller
                    .get()
                    .window
                    .decorView
                    .findViewWithTag<HorizontalScrollView>(WindowQuickKeysBar.QUICK_KEYS_TAG)
            assertNotNull(strip)
            val row = strip.getChildAt(0) as LinearLayout
            val labels = (0 until row.childCount).map { (row.getChildAt(it) as Button).text.toString() }
            assertEquals(listOf("Esc", "Tab", "Ctrl", "Alt"), labels)
        } finally {
            controller.destroy()
        }
    }

    @Test
    fun dispatcherTracksAndClearsStickyModifiers() {
        val sentKeys = mutableListOf<Pair<Int, Int>>()
        var activated = 0
        val controller =
            StickyModifierController(
                activateWindow = { activated += 1 },
                sendKey = { code, pressed -> sentKeys.add(code to pressed) },
            )
        val states = mutableListOf<Pair<Boolean, Boolean>>()
        controller.onStickyModsChanged = { c, a -> states.add(c to a) }

        assertFalse(controller.stickyCtrl)
        assertFalse(controller.stickyAlt)
        assertTrue(controller.toggleStickyCtrl())
        assertTrue(controller.toggleStickyAlt())
        controller.sendQuickKey(WindowQuickKeysBar.EVDEV_TAB)
        assertFalse(controller.stickyCtrl)
        assertFalse(controller.stickyAlt)
        assertEquals(1, activated)
        assertEquals(listOf(true to false, true to true, false to false), states)
        assertEquals(
            listOf(
                WindowQuickKeysBar.EVDEV_LEFTCTRL to 1,
                WindowQuickKeysBar.EVDEV_LEFTALT to 1,
                WindowQuickKeysBar.EVDEV_TAB to 1,
                WindowQuickKeysBar.EVDEV_TAB to 0,
                WindowQuickKeysBar.EVDEV_LEFTCTRL to 0,
                WindowQuickKeysBar.EVDEV_LEFTALT to 0,
            ),
            sentKeys,
        )
    }
}
