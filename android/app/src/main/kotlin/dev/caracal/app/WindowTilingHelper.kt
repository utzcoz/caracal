package dev.caracal.app

import android.app.ActivityManager
import android.content.Intent
import android.graphics.Rect
import android.view.Gravity
import android.view.KeyEvent

internal enum class WindowTilePosition {
    LEFT_HALF,
    RIGHT_HALF,
    MAXIMIZE,
    CENTER,
}

internal object WindowTilingHelper {
    private const val DEFAULT_MARGIN_PX = 16
    private const val CENTER_WIDTH_NUM = 3
    private const val CENTER_WIDTH_DEN = 4
    private const val CENTER_HEIGHT_NUM = 4
    private const val CENTER_HEIGHT_DEN = 5

    fun computeTileBounds(
        displayWidth: Int,
        displayHeight: Int,
        position: WindowTilePosition,
        marginPx: Int = DEFAULT_MARGIN_PX,
    ): Rect {
        val safeW = displayWidth.coerceAtLeast(WindowBoundsStore.MIN_WIDTH)
        val safeH = displayHeight.coerceAtLeast(WindowBoundsStore.MIN_HEIGHT)
        val m = marginPx.coerceIn(0, minOf(safeW, safeH) / 8)
        val usableW = (safeW - m * 2).coerceAtLeast(1)
        val usableH = (safeH - m * 2).coerceAtLeast(1)
        val halfW = (usableW - m).coerceAtLeast(1) / 2
        return when (position) {
            WindowTilePosition.LEFT_HALF -> Rect(m, m, m + halfW, m + usableH)
            WindowTilePosition.RIGHT_HALF -> Rect(safeW - m - halfW, m, safeW - m, m + usableH)
            WindowTilePosition.MAXIMIZE -> Rect(m, m, safeW - m, safeH - m)
            WindowTilePosition.CENTER -> {
                val cw = (usableW * CENTER_WIDTH_NUM) / CENTER_WIDTH_DEN
                val ch = (usableH * CENTER_HEIGHT_NUM) / CENTER_HEIGHT_DEN
                val left = (safeW - cw) / 2
                val top = (safeH - ch) / 2
                Rect(left, top, left + cw, top + ch)
            }
        }
    }

    fun resolveNextWindowToken(
        orderedTokens: List<Long>,
        currentToken: Long,
        reverse: Boolean = false,
    ): Long? {
        if (orderedTokens.size < 2) return null
        val idx = orderedTokens.indexOf(currentToken)
        val step = if (reverse) -1 else 1
        val nextIdx =
            if (idx < 0) {
                0
            } else {
                (idx + step + orderedTokens.size) % orderedTokens.size
            }
        return orderedTokens[nextIdx]
    }

    fun handleDesktopShortcut(
        activity: CaracalWindowActivity,
        currentToken: Long,
        event: KeyEvent,
    ): Boolean {
        if (event.action != KeyEvent.ACTION_DOWN || event.repeatCount != 0) return false
        return when {
            event.isAltPressed && event.keyCode == KeyEvent.KEYCODE_TAB ->
                switchWindow(currentToken, reverse = event.isShiftPressed)
            event.isMetaPressed && activity.isInMultiWindowMode -> handleTileShortcut(activity, event.keyCode)
            else -> false
        }
    }

    private fun switchWindow(currentToken: Long, reverse: Boolean): Boolean {
        val tokens = CaracalWindowActivity.trackedActivities.keys.toList().sorted()
        val target =
            resolveNextWindowToken(tokens, currentToken, reverse)?.let {
                CaracalWindowActivity.trackedActivities[it]?.get()
            } ?: return false
        val am = target.getSystemService(ActivityManager::class.java)
        val appTask = am?.appTasks?.firstOrNull { it.taskInfo?.taskId == target.taskId }
        val moved = appTask != null && runCatching { appTask.moveToFront() }.isSuccess
        if (!moved) {
            val intent =
                Intent(target, CaracalWindowActivity::class.java).apply {
                    addFlags(Intent.FLAG_ACTIVITY_REORDER_TO_FRONT)
                }
            runCatching { target.startActivity(intent) }
        }
        return true
    }

    private fun handleTileShortcut(activity: CaracalWindowActivity, keyCode: Int): Boolean {
        val position =
            when (keyCode) {
                KeyEvent.KEYCODE_DPAD_LEFT -> WindowTilePosition.LEFT_HALF
                KeyEvent.KEYCODE_DPAD_RIGHT -> WindowTilePosition.RIGHT_HALF
                KeyEvent.KEYCODE_DPAD_UP -> WindowTilePosition.MAXIMIZE
                KeyEvent.KEYCODE_DPAD_DOWN -> WindowTilePosition.CENTER
                else -> return false
            }
        val metrics = activity.resources.displayMetrics
        val bounds = computeTileBounds(metrics.widthPixels, metrics.heightPixels, position)
        val attrs = activity.window.attributes
        attrs.x = bounds.left
        attrs.y = bounds.top
        attrs.gravity = Gravity.TOP or Gravity.START
        activity.window.attributes = attrs
        activity.window.setLayout(bounds.width(), bounds.height())
        WindowBoundsStore.save(activity, activity.windowTitle, bounds.width(), bounds.height())
        return true
    }
}
