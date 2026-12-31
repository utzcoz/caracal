package dev.caracal.app

import android.app.Activity
import android.graphics.drawable.GradientDrawable
import android.view.Gravity
import android.view.View
import android.widget.Button
import android.widget.HorizontalScrollView
import android.widget.LinearLayout
import androidx.core.graphics.toColorInt
import dev.caracal.protocol.CaracalHostNative

internal data class QuickKeysViews(
    val container: HorizontalScrollView,
    val buttons: List<Button>,
    val ctrlButton: Button,
    val altButton: Button,
)

internal class StickyModifierController(
    private val activateWindow: () -> Unit,
    private val sendKey: (Int, Int) -> Unit = { code, pressed ->
        CaracalHostNative.nativeSendInput(CaracalWindowActivity.INPUT_KEY, code, pressed, 0, 0, 0, 0)
    },
) {
    var onStickyModsChanged: ((Boolean, Boolean) -> Unit)? = null
    @Volatile
    var stickyCtrl: Boolean = false
        private set

    @Volatile
    var stickyAlt: Boolean = false
        private set

    fun toggleStickyCtrl(): Boolean {
        val next = !stickyCtrl
        stickyCtrl = next
        sendKey(WindowQuickKeysBar.EVDEV_LEFTCTRL, if (next) 1 else 0)
        onStickyModsChanged?.invoke(stickyCtrl, stickyAlt)
        return next
    }

    fun toggleStickyAlt(): Boolean {
        val next = !stickyAlt
        stickyAlt = next
        sendKey(WindowQuickKeysBar.EVDEV_LEFTALT, if (next) 1 else 0)
        onStickyModsChanged?.invoke(stickyCtrl, stickyAlt)
        return next
    }

    fun sendQuickKey(evdevCode: Int) {
        activateWindow()
        sendKey(evdevCode, 1)
        sendKey(evdevCode, 0)
        releaseAll()
    }

    fun releaseAll() {
        val hadCtrl = stickyCtrl
        val hadAlt = stickyAlt
        stickyCtrl = false
        stickyAlt = false
        if (hadCtrl) sendKey(WindowQuickKeysBar.EVDEV_LEFTCTRL, 0)
        if (hadAlt) sendKey(WindowQuickKeysBar.EVDEV_LEFTALT, 0)
        if (hadCtrl || hadAlt) onStickyModsChanged?.invoke(false, false)
    }
}

/** Compact touch quick-key strip (`Esc`, `Tab`, sticky `Ctrl`, sticky `Alt`) for phone/tablet windows. */
internal object WindowQuickKeysBar {
    const val QUICK_KEYS_TAG = "caracal_quick_keys_bar"
    const val EVDEV_ESC = 1
    const val EVDEV_TAB = 15
    const val EVDEV_LEFTCTRL = 29
    const val EVDEV_LEFTALT = 56
    private const val BAR_PAD_H_DP = 10
    private const val BAR_PAD_V_DP = 4
    private const val BUTTON_GAP_DP = 6
    private const val BUTTON_PAD_H_DP = 10
    private const val BUTTON_HEIGHT_DP = 28
    private const val BUTTON_RADIUS_DP = 14f
    private const val BUTTON_SP = 11f

    fun build(
        activity: Activity,
        quickKeys: StickyModifierController,
        palette: ChromePalette,
    ): QuickKeysViews {
        val density = activity.resources.displayMetrics.density
        val row =
            LinearLayout(activity).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                val padH = (BAR_PAD_H_DP * density).toInt()
                val padV = (BAR_PAD_V_DP * density).toInt()
                setPaddingRelative(padH, padV, padH, padV)
            }
        val escBtn =
            buildKeyButton(activity, R.string.window_btn_esc, density, palette) {
                quickKeys.sendQuickKey(EVDEV_ESC)
            }
        val tabBtn =
            buildKeyButton(activity, R.string.window_btn_tab, density, palette) {
                quickKeys.sendQuickKey(EVDEV_TAB)
            }
        val ctrlBtn =
            buildKeyButton(activity, R.string.window_btn_ctrl, density, palette) {
                quickKeys.toggleStickyCtrl()
            }
        val altBtn =
            buildKeyButton(activity, R.string.window_btn_alt, density, palette) {
                quickKeys.toggleStickyAlt()
            }
        val gap = (BUTTON_GAP_DP * density).toInt()
        listOf(escBtn, tabBtn, ctrlBtn, altBtn).forEachIndexed { idx, btn ->
            val lp =
                LinearLayout.LayoutParams(
                        LinearLayout.LayoutParams.WRAP_CONTENT,
                        LinearLayout.LayoutParams.WRAP_CONTENT,
                    )
                    .apply { if (idx > 0) marginStart = gap }
            row.addView(btn, lp)
        }
        quickKeys.onStickyModsChanged = { ctrlActive, altActive ->
            val cur = PhoneWindowChrome.paletteFor(isDarkThemeActive(activity))
            styleKeyButton(ctrlBtn, density, cur, ctrlActive)
            styleKeyButton(altBtn, density, cur, altActive)
        }
        val scroll =
            HorizontalScrollView(activity).apply {
                tag = QUICK_KEYS_TAG
                isHorizontalScrollBarEnabled = false
                setBackgroundColor(palette.bar.toColorInt())
                layoutParams =
                    LinearLayout.LayoutParams(
                        LinearLayout.LayoutParams.MATCH_PARENT,
                        LinearLayout.LayoutParams.WRAP_CONTENT,
                    )
                addView(row)
            }
        return QuickKeysViews(
            container = scroll,
            buttons = listOf(escBtn, tabBtn, ctrlBtn, altBtn),
            ctrlButton = ctrlBtn,
            altButton = altBtn,
        )
    }

    fun applyTheme(
        activity: Activity,
        views: QuickKeysViews,
        ctrlActive: Boolean,
        altActive: Boolean,
    ) {
        val density = activity.resources.displayMetrics.density
        val palette = PhoneWindowChrome.paletteFor(isDarkThemeActive(activity))
        views.container.setBackgroundColor(palette.bar.toColorInt())
        views.buttons.forEach { btn ->
            val active = (btn === views.ctrlButton && ctrlActive) || (btn === views.altButton && altActive)
            styleKeyButton(btn, density, palette, active)
        }
    }

    fun setVisibility(views: QuickKeysViews, visible: Boolean) {
        views.container.visibility = if (visible) View.VISIBLE else View.GONE
    }

    private fun buildKeyButton(
        activity: Activity,
        labelRes: Int,
        density: Float,
        palette: ChromePalette,
        onClick: () -> Unit,
    ): Button =
        Button(activity).apply {
            text = activity.getString(labelRes)
            isAllCaps = false
            textSize = BUTTON_SP
            isSingleLine = true
            minWidth = 0
            minimumWidth = 0
            minHeight = (BUTTON_HEIGHT_DP * density).toInt()
            minimumHeight = (BUTTON_HEIGHT_DP * density).toInt()
            val padH = (BUTTON_PAD_H_DP * density).toInt()
            setPaddingRelative(padH, 0, padH, 0)
            styleKeyButton(this, density, palette, active = false)
            setOnClickListener { onClick() }
        }

    private fun styleKeyButton(button: Button, density: Float, palette: ChromePalette, active: Boolean) {
        val bg =
            GradientDrawable().apply {
                cornerRadius = BUTTON_RADIUS_DP * density
                setColor((if (active) palette.accent else palette.button).toColorInt())
            }
        button.background = bg
        button.setTextColor((if (active) palette.onAccent else palette.text).toColorInt())
    }
}
