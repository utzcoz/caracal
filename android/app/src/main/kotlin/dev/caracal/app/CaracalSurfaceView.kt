package dev.caracal.app

import android.content.Context
import android.text.InputType
import android.util.Log
import android.view.SurfaceView
import android.view.inputmethod.BaseInputConnection
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import dev.caracal.protocol.CaracalHostNative

internal class CaracalSurfaceView(
    context: Context,
) : SurfaceView(context) {
    override fun onCheckIsTextEditor(): Boolean = true

    override fun onCreateInputConnection(outAttrs: EditorInfo): InputConnection {
        outAttrs.inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
        outAttrs.imeOptions = EditorInfo.IME_FLAG_NO_EXTRACT_UI or EditorInfo.IME_ACTION_NONE
        return object : BaseInputConnection(this, true) {
            override fun commitText(text: CharSequence?, newCursorPosition: Int): Boolean {
                val value = text?.toString()
                if (!value.isNullOrEmpty()) {
                    sendImeCommitSafely(value)
                }
                return true
            }
        }
    }

    private fun sendImeCommitSafely(text: String) {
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
