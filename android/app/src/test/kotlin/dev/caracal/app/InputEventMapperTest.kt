package dev.caracal.app

import android.view.KeyEvent
import android.view.MotionEvent
import dev.caracal.protocol.CaracalProto
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class InputEventMapperTest {
    @Test
    fun mapsCoreNumpadAndModifierKeys() {
        assertEquals(30, InputEventMapper.androidKeyToEvdev(KeyEvent.KEYCODE_A))
        assertEquals(28, InputEventMapper.androidKeyToEvdev(KeyEvent.KEYCODE_ENTER))
        assertEquals(69, InputEventMapper.androidKeyToEvdev(KeyEvent.KEYCODE_NUM_LOCK))
        assertEquals(70, InputEventMapper.androidKeyToEvdev(KeyEvent.KEYCODE_SCROLL_LOCK))
        assertEquals(71, InputEventMapper.androidKeyToEvdev(KeyEvent.KEYCODE_NUMPAD_7))
        assertEquals(96, InputEventMapper.androidKeyToEvdev(KeyEvent.KEYCODE_NUMPAD_ENTER))
        assertEquals(98, InputEventMapper.androidKeyToEvdev(KeyEvent.KEYCODE_NUMPAD_DIVIDE))
        assertEquals(99, InputEventMapper.androidKeyToEvdev(KeyEvent.KEYCODE_SYSRQ))
        assertEquals(119, InputEventMapper.androidKeyToEvdev(KeyEvent.KEYCODE_BREAK))
        assertEquals(139, InputEventMapper.androidKeyToEvdev(KeyEvent.KEYCODE_MENU))
        assertEquals(0, InputEventMapper.androidKeyToEvdev(KeyEvent.KEYCODE_UNKNOWN))
        assertTrue(InputEventMapper.isSystemPassThroughKey(KeyEvent.KEYCODE_VOLUME_UP))
        assertFalse(InputEventMapper.isSystemPassThroughKey(KeyEvent.KEYCODE_A))
    }

    @Test
    fun convertsAndroidMetaStateToXkbModifiers() {
        val meta =
            KeyEvent.META_SHIFT_ON or
                KeyEvent.META_CAPS_LOCK_ON or
                KeyEvent.META_CTRL_ON or
                KeyEvent.META_ALT_ON or
                KeyEvent.META_NUM_LOCK_ON or
                KeyEvent.META_META_ON
        val expected =
            CaracalProto.INPUT_KEY_MOD_SHIFT or
                CaracalProto.INPUT_KEY_MOD_LOCK or
                CaracalProto.INPUT_KEY_MOD_CTRL or
                CaracalProto.INPUT_KEY_MOD_ALT or
                CaracalProto.INPUT_KEY_MOD_NUM or
                CaracalProto.INPUT_KEY_MOD_SUPER
        assertEquals(expected, InputEventMapper.androidMetaStateToXkbMods(meta))
        assertEquals(0, InputEventMapper.androidMetaStateToXkbMods(0))
    }

    @Test
    fun mouseButtonTrackerDeduplicatesAndTracksChords() {
        val tracker = MouseButtonTracker()
        val pressLeft = tracker.update(MotionEvent.BUTTON_PRIMARY)
        assertEquals(listOf(PointerButtonChange(MouseButtonTracker.BTN_LEFT, true)), pressLeft)

        // Duplicate notification with same bitmask emits nothing.
        assertTrue(tracker.update(MotionEvent.BUTTON_PRIMARY).isEmpty())

        // Add right button while holding left.
        val addRight = tracker.update(MotionEvent.BUTTON_PRIMARY or MotionEvent.BUTTON_SECONDARY)
        assertEquals(listOf(PointerButtonChange(MouseButtonTracker.BTN_RIGHT, true)), addRight)

        // Add back & forward side buttons, then release all on focus loss.
        val addSide =
            tracker.update(
                MotionEvent.BUTTON_PRIMARY or
                    MotionEvent.BUTTON_SECONDARY or
                    MotionEvent.BUTTON_BACK or
                    MotionEvent.BUTTON_FORWARD,
            )
        assertEquals(
            listOf(
                PointerButtonChange(MouseButtonTracker.BTN_SIDE, true),
                PointerButtonChange(MouseButtonTracker.BTN_EXTRA, true),
            ),
            addSide,
        )

        val released = tracker.releaseAll()
        assertEquals(
            listOf(
                PointerButtonChange(MouseButtonTracker.BTN_LEFT, false),
                PointerButtonChange(MouseButtonTracker.BTN_RIGHT, false),
                PointerButtonChange(MouseButtonTracker.BTN_SIDE, false),
                PointerButtonChange(MouseButtonTracker.BTN_EXTRA, false),
            ),
            released,
        )
        assertTrue(tracker.releaseAll().isEmpty())
    }

    @Test
    fun encodesScrollAxesAndScalesSurfaceCoordinates() {
        assertNull(InputEventMapper.encodeScrollAxes(0f, 0f))

        val vUp = InputEventMapper.encodeScrollAxes(1f, 0f)!!
        assertEquals(0, vUp.valueXFixed256)
        assertEquals(-15 * 256, vUp.valueYFixed256)
        assertEquals(0, vUp.discreteX)
        assertEquals(-1, vUp.discreteY)

        val hRight = InputEventMapper.encodeScrollAxes(0f, 0.2f)!!
        assertEquals(768, hRight.valueXFixed256)
        assertEquals(1, hRight.discreteX)

        assertEquals(200 to 150, InputEventMapper.scaleToSurface(100f, 75f, 400, 300, 800, 600))
        assertEquals(0 to 599, InputEventMapper.scaleToSurface(-5f, 999f, 400, 300, 800, 600))
    }
}
