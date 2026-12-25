package dev.caracal.app

import android.app.Activity
import android.app.ActivityManager
import android.os.Bundle
import android.util.Log
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.SurfaceHolder
import dev.caracal.protocol.CaracalHostNative
import dev.caracal.protocol.CaracalProto

class CaracalWindowActivity : Activity(), SurfaceHolder.Callback {
    private var windowToken: Long = 0L
    private lateinit var surfaceView: CaracalSurfaceView

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        windowToken = intent.getLongExtra(EXTRA_WINDOW_TOKEN, 0L)
        val width = intent.getIntExtra(EXTRA_WINDOW_WIDTH, 960)
        val height = intent.getIntExtra(EXTRA_WINDOW_HEIGHT, 640)
        val title = intent.getStringExtra(EXTRA_WINDOW_TITLE)?.takeIf { it.isNotBlank() } ?: "Caracal Window"

        setTaskDescription(
            ActivityManager.TaskDescription.Builder().setLabel(title).build(),
        )

        surfaceView =
            CaracalSurfaceView(this).apply {
                isFocusable = true
                isFocusableInTouchMode = true
                holder.addCallback(this@CaracalWindowActivity)
            }
        setContentView(surfaceView)
        surfaceView.requestFocus()

        if (windowToken != 0L) {
            CaracalHostService.registerDestroyListener(windowToken) {
                Log.i(
                    TAG,
                    "Closing CaracalWindowActivity for token=0x${windowToken.toULong().toString(HEX_RADIX)}",
                )
                finish()
            }
        }

        Log.i(
            TAG,
            "CaracalWindowActivity created token=0x${windowToken.toULong().toString(HEX_RADIX)} " +
                "${width}x$height title='$title'",
        )
    }

    override fun onDestroy() {
        if (windowToken != 0L) {
            CaracalHostService.unregisterDestroyListener(windowToken)
            CaracalHostNative.nativeSetWindowSurface(windowToken, null)
        }
        super.onDestroy()
    }

    override fun surfaceCreated(holder: SurfaceHolder) {
        if (windowToken != 0L) {
            CaracalHostNative.nativeSetWindowSurface(windowToken, holder.surface)
        }
    }

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
        if (windowToken != 0L) {
            CaracalHostNative.nativeSetWindowSurface(windowToken, holder.surface)
            if (width > 0 && height > 0) {
                CaracalHostNative.nativeSendResize(windowToken, width, height, SCALE_1X_FIXED16)
            }
        }
    }

    override fun surfaceDestroyed(holder: SurfaceHolder) {
        if (windowToken != 0L) {
            CaracalHostNative.nativeSetWindowSurface(windowToken, null)
        }
    }

    override fun onKeyDown(keyCode: Int, event: KeyEvent): Boolean {
        val evdev = androidKeyToEvdev(keyCode)
        if (evdev != 0) {
            CaracalHostNative.nativeSendInput(INPUT_KEY, evdev, 1, 0, 0, 0, 0)
            return true
        }
        return super.onKeyDown(keyCode, event)
    }

    override fun onKeyUp(keyCode: Int, event: KeyEvent): Boolean {
        val evdev = androidKeyToEvdev(keyCode)
        if (evdev != 0) {
            CaracalHostNative.nativeSendInput(INPUT_KEY, evdev, 0, 0, 0, 0, 0)
            return true
        }
        return super.onKeyUp(keyCode, event)
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        val isTouch = (event.source and InputDevice.SOURCE_TOUCHSCREEN) != 0
        val tapFlag = if (isTouch) CaracalProto.INPUT_BTN_TAP else 0
        val x = event.x.toInt()
        val y = event.y.toInt()

        val handled =
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN,
                MotionEvent.ACTION_POINTER_DOWN -> {
                    CaracalHostNative.nativeSendInput(INPUT_PTR_MOTION, 0, x, y, 0, 0, 0)
                    val btn = mapPointerButton(event.actionButton)
                    CaracalHostNative.nativeSendInput(INPUT_PTR_BUTTON, btn, 1, 0, tapFlag, 0, 0)
                    true
                }
                MotionEvent.ACTION_MOVE -> {
                    CaracalHostNative.nativeSendInput(INPUT_PTR_MOTION, 0, x, y, 0, 0, 0)
                    true
                }
                MotionEvent.ACTION_UP,
                MotionEvent.ACTION_POINTER_UP,
                MotionEvent.ACTION_CANCEL -> {
                    CaracalHostNative.nativeSendInput(INPUT_PTR_MOTION, 0, x, y, 0, 0, 0)
                    val btn = mapPointerButton(event.actionButton)
                    CaracalHostNative.nativeSendInput(INPUT_PTR_BUTTON, btn, 0, 0, tapFlag, 0, 0)
                    true
                }
                else -> false
            }
        return handled || super.onTouchEvent(event)
    }

    override fun onGenericMotionEvent(event: MotionEvent): Boolean {
        val x = event.x.toInt()
        val y = event.y.toInt()
        val handled =
            when (event.actionMasked) {
                MotionEvent.ACTION_HOVER_MOVE -> {
                    CaracalHostNative.nativeSendInput(INPUT_PTR_MOTION, 0, x, y, 0, 0, 0)
                    true
                }
                MotionEvent.ACTION_SCROLL -> {
                    sendScrollEvent(event)
                    true
                }
                else -> false
            }
        return handled || super.onGenericMotionEvent(event)
    }

    private fun sendScrollEvent(event: MotionEvent) {
        val vScroll = event.getAxisValue(MotionEvent.AXIS_VSCROLL)
        val hScroll = event.getAxisValue(MotionEvent.AXIS_HSCROLL)
        if (vScroll != 0f) {
            val fixed256 = (vScroll * -SCROLL_FIXED_SCALE).toInt()
            val discrete120 = (vScroll * -SCROLL_DISCRETE_SCALE).toInt()
            CaracalHostNative.nativeSendInput(INPUT_PTR_AXIS, 0, fixed256, discrete120, 0, 0, 0)
        }
        if (hScroll != 0f) {
            val fixed256 = (hScroll * SCROLL_FIXED_SCALE).toInt()
            val discrete120 = (hScroll * SCROLL_DISCRETE_SCALE).toInt()
            CaracalHostNative.nativeSendInput(INPUT_PTR_AXIS, 1, fixed256, discrete120, 0, 0, 0)
        }
    }

    private fun mapPointerButton(actionButton: Int): Int =
        when (actionButton) {
            MotionEvent.BUTTON_SECONDARY -> BTN_RIGHT
            MotionEvent.BUTTON_TERTIARY -> BTN_MIDDLE
            else -> BTN_LEFT
        }

    companion object {
        private const val TAG = "Caracal"
        private const val HEX_RADIX = 16

        const val EXTRA_WINDOW_TOKEN = "caracal.window_token"
        const val EXTRA_WINDOW_WIDTH = "caracal.window_width"
        const val EXTRA_WINDOW_HEIGHT = "caracal.window_height"
        const val EXTRA_WINDOW_TITLE = "caracal.window_title"

        const val INPUT_KEY = 1
        const val INPUT_PTR_MOTION = 2
        const val INPUT_PTR_BUTTON = 3
        const val INPUT_PTR_AXIS = 4

        const val BTN_LEFT = 0x110
        const val BTN_RIGHT = 0x111
        const val BTN_MIDDLE = 0x112
        const val SCALE_1X_FIXED16 = 65536

        private const val SCROLL_FIXED_SCALE = 15f * 256f
        private const val SCROLL_DISCRETE_SCALE = 120f

        private val KEY_TO_EVDEV: Map<Int, Int> =
            mapOf(
                KeyEvent.KEYCODE_ESCAPE to 1,
                KeyEvent.KEYCODE_1 to 2,
                KeyEvent.KEYCODE_2 to 3,
                KeyEvent.KEYCODE_3 to 4,
                KeyEvent.KEYCODE_4 to 5,
                KeyEvent.KEYCODE_5 to 6,
                KeyEvent.KEYCODE_6 to 7,
                KeyEvent.KEYCODE_7 to 8,
                KeyEvent.KEYCODE_8 to 9,
                KeyEvent.KEYCODE_9 to 10,
                KeyEvent.KEYCODE_0 to 11,
                KeyEvent.KEYCODE_MINUS to 12,
                KeyEvent.KEYCODE_EQUALS to 13,
                KeyEvent.KEYCODE_DEL to 14,
                KeyEvent.KEYCODE_TAB to 15,
                KeyEvent.KEYCODE_Q to 16,
                KeyEvent.KEYCODE_W to 17,
                KeyEvent.KEYCODE_E to 18,
                KeyEvent.KEYCODE_R to 19,
                KeyEvent.KEYCODE_T to 20,
                KeyEvent.KEYCODE_Y to 21,
                KeyEvent.KEYCODE_U to 22,
                KeyEvent.KEYCODE_I to 23,
                KeyEvent.KEYCODE_O to 24,
                KeyEvent.KEYCODE_P to 25,
                KeyEvent.KEYCODE_LEFT_BRACKET to 26,
                KeyEvent.KEYCODE_RIGHT_BRACKET to 27,
                KeyEvent.KEYCODE_ENTER to 28,
                KeyEvent.KEYCODE_CTRL_LEFT to 29,
                KeyEvent.KEYCODE_A to 30,
                KeyEvent.KEYCODE_S to 31,
                KeyEvent.KEYCODE_D to 32,
                KeyEvent.KEYCODE_F to 33,
                KeyEvent.KEYCODE_G to 34,
                KeyEvent.KEYCODE_H to 35,
                KeyEvent.KEYCODE_J to 36,
                KeyEvent.KEYCODE_K to 37,
                KeyEvent.KEYCODE_L to 38,
                KeyEvent.KEYCODE_SEMICOLON to 39,
                KeyEvent.KEYCODE_APOSTROPHE to 40,
                KeyEvent.KEYCODE_GRAVE to 41,
                KeyEvent.KEYCODE_SHIFT_LEFT to 42,
                KeyEvent.KEYCODE_BACKSLASH to 43,
                KeyEvent.KEYCODE_Z to 44,
                KeyEvent.KEYCODE_X to 45,
                KeyEvent.KEYCODE_C to 46,
                KeyEvent.KEYCODE_V to 47,
                KeyEvent.KEYCODE_B to 48,
                KeyEvent.KEYCODE_N to 49,
                KeyEvent.KEYCODE_M to 50,
                KeyEvent.KEYCODE_COMMA to 51,
                KeyEvent.KEYCODE_PERIOD to 52,
                KeyEvent.KEYCODE_SLASH to 53,
                KeyEvent.KEYCODE_SHIFT_RIGHT to 54,
                KeyEvent.KEYCODE_ALT_LEFT to 56,
                KeyEvent.KEYCODE_SPACE to 57,
                KeyEvent.KEYCODE_CAPS_LOCK to 58,
                KeyEvent.KEYCODE_F1 to 59,
                KeyEvent.KEYCODE_F2 to 60,
                KeyEvent.KEYCODE_F3 to 61,
                KeyEvent.KEYCODE_F4 to 62,
                KeyEvent.KEYCODE_F5 to 63,
                KeyEvent.KEYCODE_F6 to 64,
                KeyEvent.KEYCODE_F7 to 65,
                KeyEvent.KEYCODE_F8 to 66,
                KeyEvent.KEYCODE_F9 to 67,
                KeyEvent.KEYCODE_F10 to 68,
                KeyEvent.KEYCODE_F11 to 87,
                KeyEvent.KEYCODE_F12 to 88,
                KeyEvent.KEYCODE_CTRL_RIGHT to 97,
                KeyEvent.KEYCODE_ALT_RIGHT to 100,
                KeyEvent.KEYCODE_MOVE_HOME to 102,
                KeyEvent.KEYCODE_DPAD_UP to 103,
                KeyEvent.KEYCODE_PAGE_UP to 104,
                KeyEvent.KEYCODE_DPAD_LEFT to 105,
                KeyEvent.KEYCODE_DPAD_RIGHT to 106,
                KeyEvent.KEYCODE_MOVE_END to 107,
                KeyEvent.KEYCODE_DPAD_DOWN to 108,
                KeyEvent.KEYCODE_PAGE_DOWN to 109,
                KeyEvent.KEYCODE_INSERT to 110,
                KeyEvent.KEYCODE_FORWARD_DEL to 111,
                KeyEvent.KEYCODE_META_LEFT to 125,
                KeyEvent.KEYCODE_META_RIGHT to 126,
            )

        fun androidKeyToEvdev(keyCode: Int): Int = KEY_TO_EVDEV[keyCode] ?: 0
    }
}
