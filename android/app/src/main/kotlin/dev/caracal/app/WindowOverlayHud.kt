package dev.caracal.app

import android.content.Context
import android.graphics.Color
import android.graphics.Rect
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.text.TextUtils
import android.view.Gravity
import android.view.View
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView

internal data class WindowSwitchEntry(
    val token: Long,
    val title: String,
    val selected: Boolean,
)

internal object WindowHudFormatter {
    const val MAX_VISIBLE_SWITCHER_ENTRIES = 6

    fun buildSwitcherEntries(
        orderedTokens: List<Long>,
        titles: Map<Long, String>,
        selectedToken: Long,
        fallbackTitle: String,
    ): List<WindowSwitchEntry> {
        if (orderedTokens.isEmpty()) return emptyList()
        val selIdx = orderedTokens.indexOf(selectedToken).coerceAtLeast(0)
        val count = orderedTokens.size.coerceAtMost(MAX_VISIBLE_SWITCHER_ENTRIES)
        val start = (selIdx - count / 2).coerceIn(0, (orderedTokens.size - count).coerceAtLeast(0))
        val slice = orderedTokens.subList(start, start + count)
        return slice.map { token ->
            val label = titles[token]?.takeIf { it.isNotBlank() } ?: fallbackTitle
            WindowSwitchEntry(token = token, title = label, selected = token == orderedTokens[selIdx])
        }
    }

    fun tileLabelResId(position: WindowTilePosition): Int =
        when (position) {
            WindowTilePosition.LEFT_HALF -> R.string.window_tile_left_half
            WindowTilePosition.RIGHT_HALF -> R.string.window_tile_right_half
            WindowTilePosition.MAXIMIZE -> R.string.window_tile_maximize
            WindowTilePosition.CENTER -> R.string.window_tile_center
        }

    fun formatBoundsBadge(label: String, bounds: Rect): String =
        "$label · ${bounds.width()}×${bounds.height()}"
}

internal class WindowOverlayHud(
    context: Context,
) : FrameLayout(context) {
    private val hideRunnable = Runnable { dismiss() }
    internal var lastTileBadgeText: String? = null
        private set

    internal var lastSwitcherTitles: List<String> = emptyList()
        private set

    init {
        tag = HUD_TAG
        visibility = View.GONE
        isFocusable = false
        isFocusableInTouchMode = false
        isClickable = false
        importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
    }

    fun showSwitcher(entries: List<WindowSwitchEntry>, darkTheme: Boolean) {
        if (entries.isEmpty()) return
        removeCallbacks(hideRunnable)
        removeAllViews()
        val density = resources.displayMetrics.density
        val palette = HudColors.forTheme(darkTheme)
        val card = buildCard(density, palette.cardBg, palette.stroke, CARD_RADIUS_DP, CARD_PAD_DP)
        val header =
            TextView(context).apply {
                text = context.getString(R.string.window_switcher_title)
                setTextColor(palette.mutedText)
                textSize = HEADER_SP
                typeface = Typeface.DEFAULT_BOLD
                setPadding(0, 0, 0, dp(HEADER_GAP_DP, density))
            }
        card.addView(header)
        for (entry in entries) {
            card.addView(buildSwitcherRow(entry, density, palette))
        }
        val lp =
            LayoutParams(dp(CARD_WIDTH_DP, density), LayoutParams.WRAP_CONTENT).apply {
                gravity = Gravity.CENTER
            }
        addView(card, lp)
        lastSwitcherTitles = entries.map { it.title }
        visibility = View.VISIBLE
        postDelayed(hideRunnable, SWITCHER_HIDE_DELAY_MS)
    }

    fun showTileBadge(text: String, darkTheme: Boolean) {
        removeCallbacks(hideRunnable)
        removeAllViews()
        val density = resources.displayMetrics.density
        val palette = HudColors.forTheme(darkTheme)
        val badge =
            TextView(context).apply {
                this.text = text
                setTextColor(palette.text)
                textSize = BADGE_SP
                typeface = Typeface.DEFAULT_BOLD
                maxLines = 1
                ellipsize = TextUtils.TruncateAt.END
                val padH = dp(BADGE_PAD_H_DP, density)
                val padV = dp(BADGE_PAD_V_DP, density)
                setPadding(padH, padV, padH, padV)
                background =
                    GradientDrawable().apply {
                        cornerRadius = BADGE_RADIUS_DP * density
                        setColor(palette.cardBg)
                        setStroke(dp(STROKE_DP, density).coerceAtLeast(1), palette.accent)
                    }
            }
        val lp =
            LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT).apply {
                gravity = Gravity.TOP or Gravity.CENTER_HORIZONTAL
                topMargin = dp(BADGE_TOP_MARGIN_DP, density)
            }
        addView(badge, lp)
        lastTileBadgeText = text
        visibility = View.VISIBLE
        postDelayed(hideRunnable, TILE_BADGE_HIDE_DELAY_MS)
    }

    fun dismiss() {
        removeCallbacks(hideRunnable)
        removeAllViews()
        visibility = View.GONE
    }

    private fun buildCard(
        density: Float,
        bgColor: Int,
        strokeColor: Int,
        radiusDp: Float,
        padDp: Int,
    ): LinearLayout {
        val pad = dp(padDp, density)
        return LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(pad, pad, pad, pad)
            background =
                GradientDrawable().apply {
                    cornerRadius = radiusDp * density
                    setColor(bgColor)
                    setStroke(dp(STROKE_DP, density).coerceAtLeast(1), strokeColor)
                }
        }
    }

    private fun buildSwitcherRow(
        entry: WindowSwitchEntry,
        density: Float,
        palette: HudColors,
    ): TextView =
        TextView(context).apply {
            text = entry.title
            textSize = ROW_SP
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
            typeface = if (entry.selected) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
            setTextColor(if (entry.selected) palette.onAccent else palette.text)
            val padH = dp(ROW_PAD_H_DP, density)
            val padV = dp(ROW_PAD_V_DP, density)
            setPadding(padH, padV, padH, padV)
            background =
                GradientDrawable().apply {
                    cornerRadius = ROW_RADIUS_DP * density
                    setColor(if (entry.selected) palette.accent else Color.TRANSPARENT)
                }
            layoutParams =
                LinearLayout.LayoutParams(
                        LinearLayout.LayoutParams.MATCH_PARENT,
                        LinearLayout.LayoutParams.WRAP_CONTENT,
                    )
                    .apply { topMargin = dp(ROW_GAP_DP, density) }
        }

    private fun dp(value: Int, density: Float): Int = (value * density).toInt()

    private class HudColors(
        val cardBg: Int,
        val stroke: Int,
        val text: Int,
        val mutedText: Int,
        val accent: Int,
        val onAccent: Int,
    ) {
        companion object {
            fun forTheme(darkTheme: Boolean): HudColors =
                if (darkTheme) {
                    HudColors(
                        cardBg = Color.parseColor("#E6141A24"),
                        stroke = Color.parseColor("#44F3F6FA"),
                        text = Color.parseColor("#F3F6FA"),
                        mutedText = Color.parseColor("#B8C4D9"),
                        accent = Color.parseColor("#E87435"),
                        onAccent = Color.parseColor("#1F0E05"),
                    )
                } else {
                    HudColors(
                        cardBg = Color.parseColor("#ECF8F9FC"),
                        stroke = Color.parseColor("#33141A24"),
                        text = Color.parseColor("#141A24"),
                        mutedText = Color.parseColor("#4A5568"),
                        accent = Color.parseColor("#C85A1E"),
                        onAccent = Color.parseColor("#FFFFFF"),
                    )
                }
        }
    }

    companion object {
        const val HUD_TAG = "caracal_window_overlay_hud"
        private const val SWITCHER_HIDE_DELAY_MS = 1200L
        private const val TILE_BADGE_HIDE_DELAY_MS = 900L
        private const val CARD_WIDTH_DP = 320
        private const val CARD_RADIUS_DP = 20f
        private const val CARD_PAD_DP = 14
        private const val HEADER_GAP_DP = 6
        private const val HEADER_SP = 12f
        private const val ROW_SP = 14f
        private const val ROW_PAD_H_DP = 12
        private const val ROW_PAD_V_DP = 8
        private const val ROW_RADIUS_DP = 12f
        private const val ROW_GAP_DP = 4
        private const val BADGE_SP = 13f
        private const val BADGE_PAD_H_DP = 16
        private const val BADGE_PAD_V_DP = 8
        private const val BADGE_RADIUS_DP = 18f
        private const val BADGE_TOP_MARGIN_DP = 20
        private const val STROKE_DP = 1
    }
}
