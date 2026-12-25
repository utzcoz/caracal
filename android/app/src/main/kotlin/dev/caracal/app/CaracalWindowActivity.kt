package dev.caracal.app

import android.app.Activity
import android.app.ActivityManager
import android.os.Bundle
import android.util.Log
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.SurfaceHolder
import dev.caracal.protocol.CaracalHostNative

class CaracalWindowActivity : Activity(), SurfaceHolder.Callback {
    private var windowToken: Long = 0L
    private lateinit var surfaceView: CaracalSurfaceView
    private lateinit var inputDispatcher: CaracalInputDispatcher

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        windowToken = intent.getLongExtra(EXTRA_WINDOW_TOKEN, 0L)
        val width = intent.getIntExtra(EXTRA_WINDOW_WIDTH, DEFAULT_WIDTH)
        val height = intent.getIntExtra(EXTRA_WINDOW_HEIGHT, DEFAULT_HEIGHT)
        val title = intent.getStringExtra(EXTRA_WINDOW_TITLE)?.takeIf { it.isNotBlank() } ?: "Caracal Window"

        setTaskDescription(
            ActivityManager.TaskDescription.Builder().setLabel(title).build(),
        )

        inputDispatcher = CaracalInputDispatcher(windowToken) { surfaceView.width to surfaceView.height }
        surfaceView =
            CaracalSurfaceView(this).apply {
                isFocusable = true
                isFocusableInTouchMode = true
                inputListener = inputDispatcher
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
        inputDispatcher.releaseHeldMouseButtons()
        if (windowToken != 0L) {
            CaracalHostService.unregisterDestroyListener(windowToken)
            CaracalHostNative.nativeSetWindowSurface(windowToken, null)
        }
        super.onDestroy()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) {
            inputDispatcher.activateWindow()
        } else {
            inputDispatcher.releaseHeldMouseButtons()
        }
    }

    override fun surfaceCreated(holder: SurfaceHolder) {
        if (windowToken != 0L) {
            CaracalHostNative.nativeSetWindowSurface(windowToken, holder.surface)
        }
    }

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
        inputDispatcher.setSurfaceSize(width, height)
        if (windowToken != 0L) {
            CaracalHostNative.nativeSetWindowSurface(windowToken, holder.surface)
            if (width > 0 && height > 0) {
                CaracalHostNative.nativeSendResize(windowToken, width, height, SCALE_1X_FIXED16)
            }
        }
    }

    override fun surfaceDestroyed(holder: SurfaceHolder) {
        inputDispatcher.setSurfaceSize(0, 0)
        inputDispatcher.releaseHeldMouseButtons()
        if (windowToken != 0L) {
            CaracalHostNative.nativeSetWindowSurface(windowToken, null)
        }
    }

    override fun onKeyDown(keyCode: Int, event: KeyEvent): Boolean =
        if (inputDispatcher.onSurfaceKeyEvent(event)) true else super.onKeyDown(keyCode, event)

    override fun onKeyUp(keyCode: Int, event: KeyEvent): Boolean =
        if (inputDispatcher.onSurfaceKeyEvent(event)) true else super.onKeyUp(keyCode, event)

    override fun onKeyMultiple(keyCode: Int, repeatCount: Int, event: KeyEvent): Boolean =
        if (inputDispatcher.forwardKeyMultiple(event)) {
            true
        } else {
            super.onKeyMultiple(keyCode, repeatCount, event)
        }

    override fun onTouchEvent(event: MotionEvent): Boolean =
        if (inputDispatcher.onSurfaceTouchEvent(event)) true else super.onTouchEvent(event)

    override fun onGenericMotionEvent(event: MotionEvent): Boolean =
        if (inputDispatcher.onSurfaceGenericMotionEvent(event)) true else super.onGenericMotionEvent(event)

    companion object {
        private const val TAG = "Caracal"
        private const val HEX_RADIX = 16
        private const val DEFAULT_WIDTH = 960
        private const val DEFAULT_HEIGHT = 640

        const val EXTRA_WINDOW_TOKEN = "caracal.window_token"
        const val EXTRA_WINDOW_WIDTH = "caracal.window_width"
        const val EXTRA_WINDOW_HEIGHT = "caracal.window_height"
        const val EXTRA_WINDOW_TITLE = "caracal.window_title"

        const val INPUT_KEY = 1
        const val INPUT_PTR_MOTION = 2
        const val INPUT_PTR_BUTTON = 3
        const val INPUT_PTR_AXIS = 4

        const val BTN_LEFT = MouseButtonTracker.BTN_LEFT
        const val BTN_RIGHT = MouseButtonTracker.BTN_RIGHT
        const val BTN_MIDDLE = MouseButtonTracker.BTN_MIDDLE
        const val SCALE_1X_FIXED16 = 65536

        fun androidKeyToEvdev(keyCode: Int): Int = InputEventMapper.androidKeyToEvdev(keyCode)
    }
}
