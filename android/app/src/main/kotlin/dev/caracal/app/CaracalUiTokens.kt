package dev.caracal.app

import android.content.Context
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.view.View
import android.view.WindowInsets
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView
import java.util.Locale

internal fun formatBytesMb(bytes: Long): String {
    val mb = bytes.toDouble() / CaracalUiTokens.BYTES_PER_MB
    return String.format(Locale.US, "%.1f MB", mb)
}

internal fun selectStarterApps(apps: List<CatalogManager.CatalogApp>): List<CatalogManager.CatalogApp> {
    val preferred = listOf("foot", "mousepad").mapNotNull { id -> apps.firstOrNull { it.id == id } }
    return preferred.ifEmpty { apps.take(2) }
}

internal object CaracalUiTokens {
    const val BYTES_PER_MB = 1_048_576.0

    const val COLOR_BG = "#141A24"
    const val COLOR_NAV_BG = "#10161F"
    const val COLOR_CARD = "#1E2636"
    const val COLOR_SURFACE = "#253044"
    const val COLOR_DIVIDER = "#2A3549"
    const val COLOR_ACCENT = "#E87435"
    const val COLOR_INSTALLED = "#2E7D32"
    const val COLOR_WARNING = "#D97706"
    const val COLOR_WARNING_BG = "#2D2212"
    const val COLOR_WARNING_TEXT = "#FCD34D"
    const val COLOR_DANGER = "#C62828"
    const val COLOR_TEXT_PRIMARY = "#F3F6FA"
    const val COLOR_TEXT_SECONDARY = "#A9B5C9"
    const val COLOR_TEXT_MUTED = "#7F8EA6"

    const val RADIUS_CARD = 24f
    const val RADIUS_INPUT = 16f
    const val RADIUS_BTN = 14f
    const val RADIUS_CHIP = 999f

    private const val PAD_CARD = 28
    private const val PAD_BTN_H = 28
    private const val PAD_BTN_V = 16
    private const val PAD_CHIP_H = 18
    private const val PAD_CHIP_V = 8
    private const val SECTION_SP = 12f
    private const val BODY_SP = 13.5f
    private const val MUTED_SP = 12f
    private const val BADGE_SP = 11f
    private const val BTN_SP = 13f
    private const val DISABLED_ALPHA = 0.5f

    fun roundedBg(colorHex: String, radiusPx: Float): GradientDrawable =
        GradientDrawable().apply {
            setColor(Color.parseColor(colorHex))
            cornerRadius = radiusPx
        }

    fun chip(context: Context, label: String, bgHex: String, fgHex: String = COLOR_TEXT_PRIMARY): TextView =
        TextView(context).apply {
            text = label
            textSize = BADGE_SP
            setTypeface(null, Typeface.BOLD)
            setTextColor(Color.parseColor(fgHex))
            background = roundedBg(bgHex, RADIUS_CHIP)
            setPadding(PAD_CHIP_H, PAD_CHIP_V, PAD_CHIP_H, PAD_CHIP_V)
        }

    fun primaryButton(
        context: Context,
        label: String,
        enabled: Boolean = true,
        onClick: () -> Unit,
    ): Button = styledButton(context, label, COLOR_ACCENT, enabled, onClick)

    fun secondaryButton(
        context: Context,
        label: String,
        enabled: Boolean = true,
        onClick: () -> Unit,
    ): Button = styledButton(context, label, COLOR_SURFACE, enabled, onClick)

    fun dangerButton(
        context: Context,
        label: String,
        enabled: Boolean = true,
        onClick: () -> Unit,
    ): Button = styledButton(context, label, COLOR_DANGER, enabled, onClick)

    fun card(context: Context, bgHex: String = COLOR_CARD): LinearLayout =
        LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            background = roundedBg(bgHex, RADIUS_CARD)
            setPadding(PAD_CARD, PAD_CARD, PAD_CARD, PAD_CARD)
        }

    fun sectionTitle(context: Context, label: String): TextView =
        TextView(context).apply {
            text = label.uppercase(Locale.US)
            textSize = SECTION_SP
            setTypeface(null, Typeface.BOLD)
            setTextColor(Color.parseColor(COLOR_TEXT_SECONDARY))
        }

    fun bodyText(context: Context, content: String, colorHex: String = COLOR_TEXT_SECONDARY): TextView =
        TextView(context).apply {
            text = content
            textSize = BODY_SP
            setTextColor(Color.parseColor(colorHex))
        }

    fun mutedText(context: Context, content: String): TextView =
        TextView(context).apply {
            text = content
            textSize = MUTED_SP
            setTextColor(Color.parseColor(COLOR_TEXT_MUTED))
        }

    fun applySystemBarInsets(root: View) {
        val baseLeft = root.paddingLeft
        val baseTop = root.paddingTop
        val baseRight = root.paddingRight
        val baseBottom = root.paddingBottom
        root.setOnApplyWindowInsetsListener { view, insets ->
            val bars = insets.getInsets(WindowInsets.Type.systemBars())
            view.setPadding(
                baseLeft + bars.left,
                baseTop + bars.top,
                baseRight + bars.right,
                baseBottom + bars.bottom,
            )
            insets
        }
    }

    private fun styledButton(
        context: Context,
        label: String,
        bgHex: String,
        enabled: Boolean,
        onClick: () -> Unit,
    ): Button =
        Button(context).apply {
            text = label
            isAllCaps = false
            isEnabled = enabled
            textSize = BTN_SP
            setTypeface(null, Typeface.BOLD)
            setTextColor(Color.parseColor(COLOR_TEXT_PRIMARY))
            alpha = if (enabled) 1f else DISABLED_ALPHA
            background = roundedBg(bgHex, RADIUS_BTN)
            setPadding(PAD_BTN_H, PAD_BTN_V, PAD_BTN_H, PAD_BTN_V)
            setOnClickListener { onClick() }
        }
}
