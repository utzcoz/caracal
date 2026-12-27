package dev.caracal.app

import android.content.Context
import android.text.InputType
import android.util.Log
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.SurfaceView
import android.view.inputmethod.BaseInputConnection
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import dev.caracal.protocol.CaracalHostNative

internal class CaracalSurfaceView(
    context: Context,
) : SurfaceView(context) {
    interface InputListener {
        fun onSurfaceKeyEvent(event: KeyEvent): Boolean

        fun onSurfaceTouchEvent(event: MotionEvent): Boolean

        fun onSurfaceGenericMotionEvent(event: MotionEvent): Boolean
    }

    var inputListener: InputListener? = null
    internal var imeCommitHandler: ((String) -> Unit)? = null
    internal var backspaceHandler: (() -> Unit)? = null

    init {
        setOnContextClickListener { true }
    }

    override fun onCheckIsTextEditor(): Boolean = true

    override fun dispatchKeyEventPreIme(event: KeyEvent): Boolean {
        val listener = inputListener
        if (listener != null && event.keyCode != KeyEvent.KEYCODE_BACK && listener.onSurfaceKeyEvent(event)) {
            return true
        }
        return super.dispatchKeyEventPreIme(event)
    }

    override fun onKeyDown(keyCode: Int, event: KeyEvent): Boolean {
        if (inputListener?.onSurfaceKeyEvent(event) == true) return true
        return super.onKeyDown(keyCode, event)
    }

    override fun onKeyUp(keyCode: Int, event: KeyEvent): Boolean {
        if (inputListener?.onSurfaceKeyEvent(event) == true) return true
        return super.onKeyUp(keyCode, event)
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (event.actionMasked == MotionEvent.ACTION_DOWN) {
            requestFocus()
        }
        if (inputListener?.onSurfaceTouchEvent(event) == true) return true
        return super.onTouchEvent(event)
    }

    override fun onGenericMotionEvent(event: MotionEvent): Boolean {
        if (inputListener?.onSurfaceGenericMotionEvent(event) == true) return true
        return super.onGenericMotionEvent(event)
    }

    override fun onCreateInputConnection(outAttrs: EditorInfo): InputConnection {
        outAttrs.inputType = InputType.TYPE_CLASS_TEXT
        outAttrs.imeOptions =
            EditorInfo.IME_FLAG_NO_EXTRACT_UI or
                EditorInfo.IME_FLAG_NO_FULLSCREEN or
                EditorInfo.IME_ACTION_NONE
        return object : BaseInputConnection(this, true) {
            private var composingText: String = ""

            override fun setComposingText(text: CharSequence?, newCursorPosition: Int): Boolean {
                composingText = text?.toString().orEmpty()
                return super.setComposingText(text, newCursorPosition)
            }

            override fun commitText(text: CharSequence?, newCursorPosition: Int): Boolean {
                composingText = ""
                editable?.clear()
                super.finishComposingText()
                val value = text?.toString()
                if (!value.isNullOrEmpty()) {
                    sendImeCommitSafely(value)
                }
                return true
            }

            override fun finishComposingText(): Boolean {
                val pending = composingText
                composingText = ""
                editable?.clear()
                val result = super.finishComposingText()
                if (pending.isNotEmpty()) {
                    sendImeCommitSafely(pending)
                }
                return result
            }

            override fun deleteSurroundingText(beforeLength: Int, afterLength: Int): Boolean =
                when {
                    composingText.isNotEmpty() -> {
                        val result = super.deleteSurroundingText(beforeLength, afterLength)
                        composingText = editable?.toString().orEmpty()
                        result
                    }
                    beforeLength > 0 -> {
                        repeat(beforeLength) {
                            sendBackspaceSafely()
                        }
                        true
                    }
                    else -> super.deleteSurroundingText(beforeLength, afterLength)
                }

            override fun sendKeyEvent(event: KeyEvent): Boolean {
                if (inputListener?.onSurfaceKeyEvent(event) == true) return true
                return super.sendKeyEvent(event)
            }
        }
    }

    private fun sendBackspaceSafely() {
        val overrideHandler = backspaceHandler
        if (overrideHandler != null) {
            overrideHandler()
            return
        }
        val evdev = InputEventMapper.androidKeyToEvdev(KeyEvent.KEYCODE_DEL)
        try {
            CaracalHostNative.nativeSendInput(CaracalWindowActivity.INPUT_KEY, evdev, 1, 0, 0, 0, 0)
            CaracalHostNative.nativeSendInput(CaracalWindowActivity.INPUT_KEY, evdev, 0, 0, 0, 0, 0)
        } catch (e: UnsatisfiedLinkError) {
            Log.w(TAG, "nativeSendInput unavailable: ${e.message}")
        }
    }

    private fun sendImeCommitSafely(text: String) {
        val overrideHandler = imeCommitHandler
        if (overrideHandler != null) {
            overrideHandler(text)
            return
        }
        try {
            CaracalHostNative.nativeSendImeCommit(text)
        } catch (e: UnsatisfiedLinkError) {
            Log.w(TAG, "nativeSendImeCommit unavailable: ${e.message}")
        } catch (e: IllegalStateException) {
            Log.w(TAG, "nativeSendImeCommit failed: ${e.message}")
        }
    }

    companion object {
        private const val TAG = "Caracal"
    }
}
