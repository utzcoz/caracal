package dev.caracal.app

import android.app.Activity
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.text.TextUtils
import android.view.Gravity
import android.view.View
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView
import androidx.core.graphics.toColorInt

private const val BAR_HEIGHT_DP = 44
private const val BAR_PAD_H_DP = 10
private const val BAR_PAD_V_DP = 6
private const val TITLE_MIN_WIDTH_DP = 48
private const val BUTTON_GAP_DP = 6
private const val BUTTON_PAD_H_DP = 10
private const val BUTTON_HEIGHT_DP = 32
private const val BUTTON_RADIUS_DP = 16f
private const val TITLE_SP = 14f
private const val BUTTON_SP = 12f

internal fun chromeDpToPx(dp: Int, density: Float): Int = (dp * density).toInt()

internal fun buildWindowTitleView(
    activity: Activity,
    title: String,
    density: Float,
    palette: ChromePalette,
): TextView =
    TextView(activity).apply {
        text = title
        setTextColor(palette.text.toColorInt())
        textSize = TITLE_SP
        typeface = Typeface.DEFAULT_BOLD
        maxLines = 1
        ellipsize = TextUtils.TruncateAt.END
        minimumWidth = chromeDpToPx(TITLE_MIN_WIDTH_DP, density)
        textAlignment = View.TEXT_ALIGNMENT_VIEW_START
        layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
    }

internal fun buildTopBarContainer(
    activity: Activity,
    density: Float,
    palette: ChromePalette,
): LinearLayout {
    val padH = chromeDpToPx(BAR_PAD_H_DP, density)
    val padV = chromeDpToPx(BAR_PAD_V_DP, density)
    return LinearLayout(activity).apply {
        tag = PhoneWindowChrome.PHONE_BAR_TAG
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        setBackgroundColor(palette.bar.toColorInt())
        setPaddingRelative(padH, padV, padH, padV)
        minimumHeight = chromeDpToPx(BAR_HEIGHT_DP, density)
        layoutParams =
            LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT,
            )
    }
}

internal fun buildActionButton(
    activity: Activity,
    label: String,
    density: Float,
    palette: ChromePalette,
    onClick: () -> Unit,
): Button =
    Button(activity).apply {
        text = label
        isAllCaps = false
        textSize = BUTTON_SP
        isSingleLine = true
        ellipsize = TextUtils.TruncateAt.END
        minWidth = 0
        minimumWidth = 0
        minHeight = chromeDpToPx(BUTTON_HEIGHT_DP, density)
        minimumHeight = chromeDpToPx(BUTTON_HEIGHT_DP, density)
        val padH = chromeDpToPx(BUTTON_PAD_H_DP, density)
        setPaddingRelative(padH, 0, padH, 0)
        styleActionButton(this, density, palette, active = false)
        setOnClickListener { onClick() }
    }

internal fun styleActionButton(button: Button, density: Float, palette: ChromePalette, active: Boolean) {
    val bg =
        GradientDrawable().apply {
            cornerRadius = BUTTON_RADIUS_DP * density
            setColor((if (active) palette.accent else palette.button).toColorInt())
        }
    button.background = bg
    button.setTextColor((if (active) palette.onAccent else palette.text).toColorInt())
}

internal fun chromeButtonLp(density: Float): LinearLayout.LayoutParams =
    LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.WRAP_CONTENT,
            LinearLayout.LayoutParams.WRAP_CONTENT,
        )
        .apply { marginStart = chromeDpToPx(BUTTON_GAP_DP, density) }
