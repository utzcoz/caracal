package dev.caracal.app

import android.content.Context
import android.text.InputType
import android.util.Log
import android.view.DragEvent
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

        fun onSurfaceCapturedPointerEvent(event: MotionEvent): Boolean = false
    }

    var inputListener: InputListener? = null
    internal var dropHandler: ((DragEvent) -> Boolean)? = null
    internal var imeCommitHandler: ((String) -> Unit)? = null
    internal var imePreeditHandler: ((String, Int, Int) -> Unit)? = null
    internal var imeDeleteSurroundingHandler: ((Int, Int) -> Unit)? = null
    internal var backspaceHandler: (() -> Unit)? = null

    init {
        setOnContextClickListener { true }
        setOnDragListener { _, event -> dropHandler?.invoke(event) ?: false }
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
        } else if (event.actionMasked == MotionEvent.ACTION_UP) {
            performClick()
        }
        if (inputListener?.onSurfaceTouchEvent(event) == true) return true
        return super.onTouchEvent(event)
    }

    override fun performClick(): Boolean = super.performClick()

    override fun onGenericMotionEvent(event: MotionEvent): Boolean {
        if (inputListener?.onSurfaceGenericMotionEvent(event) == true) return true
        return super.onGenericMotionEvent(event)
    }

    override fun onCapturedPointerEvent(event: MotionEvent): Boolean {
        if (inputListener?.onSurfaceCapturedPointerEvent(event) == true) return true
        return super.onCapturedPointerEvent(event)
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
                val bytePos = utf8CursorByteOffset(composingText, newCursorPosition)
                sendImePreeditSafely(imePreeditHandler, composingText, bytePos, bytePos)
                return super.setComposingText(text, newCursorPosition)
            }

            override fun commitText(text: CharSequence?, newCursorPosition: Int): Boolean {
                val hadComposing = composingText.isNotEmpty()
                composingText = ""
                editable?.clear()
                super.finishComposingText()
                val value = text?.toString()
                if (!value.isNullOrEmpty()) {
                    sendImeCommitSafely(imeCommitHandler, value)
                } else if (hadComposing) {
                    sendImePreeditSafely(imePreeditHandler, "", 0, 0)
                }
                return true
            }

            override fun finishComposingText(): Boolean {
                val pending = composingText
                composingText = ""
                editable?.clear()
                val result = super.finishComposingText()
                if (pending.isNotEmpty()) {
                    sendImeCommitSafely(imeCommitHandler, pending)
                } else {
                    sendImePreeditSafely(imePreeditHandler, "", 0, 0)
                }
                return result
            }

            override fun deleteSurroundingText(beforeLength: Int, afterLength: Int): Boolean =
                when {
                    composingText.isNotEmpty() -> {
                        val result = super.deleteSurroundingText(beforeLength, afterLength)
                        composingText = editable?.toString().orEmpty()
                        val endBytes = composingText.toByteArray(Charsets.UTF_8).size
                        sendImePreeditSafely(imePreeditHandler, composingText, endBytes, endBytes)
                        result
                    }
                    beforeLength > 0 || afterLength > 0 ->
                        handleDeleteOutsideComposing(
                            imeDeleteSurroundingHandler,
                            backspaceHandler,
                            beforeLength,
                            afterLength,
                        )
                    else -> super.deleteSurroundingText(beforeLength, afterLength)
                }

            override fun sendKeyEvent(event: KeyEvent): Boolean {
                if (inputListener?.onSurfaceKeyEvent(event) == true) return true
                return super.sendKeyEvent(event)
            }
        }
    }

    companion object {
        internal const val TAG = "Caracal"

        internal fun utf8CursorByteOffset(text: String, newCursorPosition: Int): Int {
            val charIndex = if (newCursorPosition > 0) text.length else 0
            return text.substring(0, charIndex).toByteArray(Charsets.UTF_8).size
        }
    }
}

private fun handleDeleteOutsideComposing(
    overrideDelete: ((Int, Int) -> Unit)?,
    overrideBackspace: (() -> Unit)?,
    beforeLength: Int,
    afterLength: Int,
): Boolean {
    val before = beforeLength.coerceAtLeast(0)
    val after = afterLength.coerceAtLeast(0)
    when {
        overrideDelete != null -> overrideDelete(before, after)
        after == 0 && before > 0 -> repeat(before) { sendBackspaceSafely(overrideBackspace) }
        else -> sendImeDeleteSurroundingSafely(before, after)
    }
    return true
}

private fun sendImePreeditSafely(
    overrideHandler: ((String, Int, Int) -> Unit)?,
    text: String,
    cursorBegin: Int,
    cursorEnd: Int,
) {
    if (overrideHandler != null) {
        overrideHandler(text, cursorBegin, cursorEnd)
        return
    }
    try {
        CaracalHostNative.nativeSendImePreedit(text, cursorBegin, cursorEnd)
    } catch (e: LinkageError) {
        Log.w(CaracalSurfaceView.TAG, "nativeSendImePreedit unavailable: ${e.message}")
    } catch (e: IllegalStateException) {
        Log.w(CaracalSurfaceView.TAG, "nativeSendImePreedit failed: ${e.message}")
    }
}

private fun sendImeDeleteSurroundingSafely(beforeBytes: Int, afterBytes: Int) {
    try {
        CaracalHostNative.nativeSendImeDeleteSurrounding(beforeBytes, afterBytes)
    } catch (e: LinkageError) {
        Log.w(CaracalSurfaceView.TAG, "nativeSendImeDeleteSurrounding unavailable: ${e.message}")
    } catch (e: IllegalStateException) {
        Log.w(CaracalSurfaceView.TAG, "nativeSendImeDeleteSurrounding failed: ${e.message}")
    }
}

private fun sendBackspaceSafely(overrideHandler: (() -> Unit)?) {
    if (overrideHandler != null) {
        overrideHandler()
        return
    }
    val evdev = InputEventMapper.androidKeyToEvdev(KeyEvent.KEYCODE_DEL)
    try {
        CaracalHostNative.nativeSendInput(CaracalWindowActivity.INPUT_KEY, evdev, 1, 0, 0, 0, 0)
        CaracalHostNative.nativeSendInput(CaracalWindowActivity.INPUT_KEY, evdev, 0, 0, 0, 0, 0)
    } catch (e: LinkageError) {
        Log.w(CaracalSurfaceView.TAG, "nativeSendInput unavailable: ${e.message}")
    }
}

private fun sendImeCommitSafely(overrideHandler: ((String) -> Unit)?, text: String) {
    if (overrideHandler != null) {
        overrideHandler(text)
        return
    }
    try {
        CaracalHostNative.nativeSendImeCommit(text)
    } catch (e: LinkageError) {
        Log.w(CaracalSurfaceView.TAG, "nativeSendImeCommit unavailable: ${e.message}")
    } catch (e: IllegalStateException) {
        Log.w(CaracalSurfaceView.TAG, "nativeSendImeCommit failed: ${e.message}")
    }
}
