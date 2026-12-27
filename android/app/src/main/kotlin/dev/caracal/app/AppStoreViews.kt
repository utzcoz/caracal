package dev.caracal.app

import android.content.Context
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.view.Gravity
import android.widget.Button
import android.widget.EditText
import android.widget.HorizontalScrollView
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView

internal object AppStoreViews {
    const val COLOR_BG = "#141A24"
    const val COLOR_CARD = "#1E2636"
    const val COLOR_SURFACE = "#253044"
    const val COLOR_ACCENT = "#E87435"
    const val COLOR_INSTALLED = "#2E7D32"
    const val COLOR_TEXT_PRIMARY = "#F3F6FA"
    const val COLOR_TEXT_SECONDARY = "#A9B5C9"
    const val COLOR_TEXT_MUTED = "#7F8EA6"

    private const val ICON_SIZE_PX = 108
    private const val TITLE_SP = 21f
    private const val SUBTITLE_SP = 12f
    private const val CARD_TITLE_SP = 16f
    private const val BODY_SP = 13f
    private const val BADGE_SP = 11f
    private const val LOG_SP = 11.5f
    private const val RADIUS_CARD = 24f
    private const val RADIUS_INPUT = 16f
    private const val RADIUS_BTN = 14f
    private const val RADIUS_CHIP = 999f
    private const val PAD_CARD = 28
    private const val PAD_INPUT_H = 24
    private const val PAD_INPUT_V = 18
    private const val PAD_CHIP_H = 18
    private const val PAD_CHIP_V = 8
    private const val PAD_CAT_EXTRA = 8
    private const val PAD_LOG_H = 20
    private const val PAD_LOG_V = 14
    private const val PAD_BTN_H = 26
    private const val PAD_BTN_V = 12
    private const val MARGIN_CARD_BOTTOM = 20
    private const val MARGIN_GAP = 14
    private const val MARGIN_CAT_GAP = 12
    private const val MARGIN_BADGE_LEFT = 8
    private const val MARGIN_META_TOP = 8
    private const val MARGIN_SUMMARY_TOP = 10
    private const val MARGIN_ACTIONS_TOP = 16
    private const val MARGIN_HEADER_TOP = 6
    private const val MARGIN_HEADER_LEFT = 18
    private const val DISABLED_ALPHA = 0.5f
    private const val LOG_HEIGHT_PX = 260

    data class CardCallbacks(
        val onInstall: (CatalogManager.CatalogApp) -> Unit,
        val onUninstall: (CatalogManager.CatalogApp) -> Unit,
        val onLaunch: (CatalogManager.CatalogApp) -> Unit,
        val onPin: (CatalogManager.CatalogApp) -> Unit,
    )

    fun roundedBg(colorHex: String, radiusPx: Float): GradientDrawable =
        GradientDrawable().apply {
            setColor(Color.parseColor(colorHex))
            cornerRadius = radiusPx
        }

    fun buildHeader(context: Context, hostArch: HostArchitecture, summaryView: TextView): LinearLayout {
        val icon =
            ImageView(context).apply {
                setImageResource(R.mipmap.ic_launcher)
                scaleType = ImageView.ScaleType.FIT_CENTER
            }
        val title =
            TextView(context).apply {
                text = context.getString(R.string.activity_app_store)
                textSize = TITLE_SP
                setTypeface(null, Typeface.BOLD)
                setTextColor(Color.parseColor(COLOR_TEXT_PRIMARY))
            }
        val archPill =
            chip(
                context,
                context.getString(R.string.store_legacy_host_arch, hostArch.displayLabel),
                COLOR_SURFACE,
                COLOR_TEXT_PRIMARY,
            )
        summaryView.apply {
            textSize = SUBTITLE_SP
            setTextColor(Color.parseColor(COLOR_TEXT_SECONDARY))
        }
        val metaCol =
            LinearLayout(context).apply {
                orientation = LinearLayout.VERTICAL
                setPaddingRelative(MARGIN_HEADER_LEFT, 0, 0, 0)
                addView(title)
                addView(archPill, wrapWithTopMargin(MARGIN_HEADER_TOP))
                addView(summaryView, wrapWithTopMargin(MARGIN_HEADER_TOP))
            }
        return LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            addView(icon, LinearLayout.LayoutParams(ICON_SIZE_PX, ICON_SIZE_PX))
            addView(metaCol, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        }
    }

    fun buildSearchInput(context: Context): EditText =
        EditText(context).apply {
            hint = context.getString(R.string.store_legacy_search_hint)
            setSingleLine(true)
            setTextColor(Color.parseColor(COLOR_TEXT_PRIMARY))
            setHintTextColor(Color.parseColor(COLOR_TEXT_MUTED))
            background = roundedBg(COLOR_CARD, RADIUS_INPUT)
            setPadding(PAD_INPUT_H, PAD_INPUT_V, PAD_INPUT_H, PAD_INPUT_V)
        }

    fun buildCategoryStrip(
        context: Context,
        categories: List<String>,
        selected: String,
        onSelect: (String) -> Unit,
    ): HorizontalScrollView {
        val row = LinearLayout(context).apply { orientation = LinearLayout.HORIZONTAL }
        for (cat in categories) {
            val active = cat == selected
            val btn =
                Button(context).apply {
                    text = localizedCategoryLabel(context, cat)
                    isAllCaps = false
                    textSize = SUBTITLE_SP
                    setTextColor(Color.parseColor(if (active) COLOR_TEXT_PRIMARY else COLOR_TEXT_SECONDARY))
                    background = roundedBg(if (active) COLOR_ACCENT else COLOR_SURFACE, RADIUS_CHIP)
                    setPadding(PAD_CHIP_H + PAD_CAT_EXTRA, PAD_CHIP_V, PAD_CHIP_H + PAD_CAT_EXTRA, PAD_CHIP_V)
                    setOnClickListener { onSelect(cat) }
                }
            val lp =
                LinearLayout.LayoutParams(
                        LinearLayout.LayoutParams.WRAP_CONTENT,
                        LinearLayout.LayoutParams.WRAP_CONTENT,
                    )
                    .apply { marginEnd = MARGIN_CAT_GAP }
            row.addView(btn, lp)
        }
        return HorizontalScrollView(context).apply {
            isHorizontalScrollBarEnabled = false
            addView(row)
        }
    }

    fun buildAppCard(
        context: Context,
        app: CatalogManager.CatalogApp,
        hostArch: HostArchitecture,
        installed: Boolean,
        busy: Boolean,
        callbacks: CardCallbacks,
    ): LinearLayout {
        val spec = app.resolveFor(hostArch)
        val sourceLine =
            if (spec.debUrl != null) {
                "deb (${hostArch.catalogArch}): ${spec.packages.joinToString(", ")}"
            } else {
                "apt (${hostArch.debianArch}): ${spec.packages.joinToString(", ")}"
            }
        val summary =
            TextView(context).apply {
                text = localizedAppSummary(context, app)
                textSize = BODY_SP
                setTextColor(Color.parseColor(COLOR_TEXT_SECONDARY))
            }
        val meta =
            TextView(context).apply {
                val cats = app.categories.joinToString(" · ") { localizedCategoryLabel(context, it) }
                text = "$cats  •  $sourceLine"
                textSize = SUBTITLE_SP
                setTextColor(Color.parseColor(COLOR_TEXT_MUTED))
            }
        val cardLp =
            LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.MATCH_PARENT,
                    LinearLayout.LayoutParams.WRAP_CONTENT,
                )
                .apply { bottomMargin = MARGIN_CARD_BOTTOM }
        return LinearLayout(context).apply {
            layoutParams = cardLp
            orientation = LinearLayout.VERTICAL
            background = roundedBg(COLOR_CARD, RADIUS_CARD)
            setPadding(PAD_CARD, PAD_CARD, PAD_CARD, PAD_CARD)
            addView(buildCardHeader(context, app.name, hostArch, installed))
            addView(summary, wrapWithTopMargin(MARGIN_SUMMARY_TOP))
            addView(meta, wrapWithTopMargin(MARGIN_META_TOP))
            addView(
                buildActionRow(context, app, installed, busy, callbacks),
                wrapWithTopMargin(MARGIN_ACTIONS_TOP),
            )
        }
    }

    fun buildLogPanel(context: Context): TextView =
        TextView(context).apply {
            textSize = LOG_SP
            typeface = Typeface.MONOSPACE
            setTextColor(Color.parseColor(COLOR_TEXT_SECONDARY))
            background = roundedBg(COLOR_CARD, RADIUS_INPUT)
            setPadding(PAD_LOG_H, PAD_LOG_V, PAD_LOG_H, PAD_LOG_V)
            minHeight = LOG_HEIGHT_PX
            setTextIsSelectable(true)
        }

    private fun buildCardHeader(
        context: Context,
        appName: String,
        hostArch: HostArchitecture,
        installed: Boolean,
    ): LinearLayout =
        LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            addView(
                TextView(context).apply {
                    text = appName
                    textSize = CARD_TITLE_SP
                    setTypeface(null, Typeface.BOLD)
                    setTextColor(Color.parseColor(COLOR_TEXT_PRIMARY))
                },
                LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f),
            )
            addView(chip(context, hostArch.catalogArch, COLOR_SURFACE, COLOR_TEXT_SECONDARY))
            addView(
                chip(
                    context,
                    context.getString(if (installed) R.string.badge_installed else R.string.badge_available),
                    if (installed) COLOR_INSTALLED else COLOR_SURFACE,
                    COLOR_TEXT_PRIMARY,
                ),
                LinearLayout.LayoutParams(
                        LinearLayout.LayoutParams.WRAP_CONTENT,
                        LinearLayout.LayoutParams.WRAP_CONTENT,
                    )
                    .apply { marginStart = MARGIN_BADGE_LEFT },
            )
        }

    private fun buildActionRow(
        context: Context,
        app: CatalogManager.CatalogApp,
        installed: Boolean,
        busy: Boolean,
        callbacks: CardCallbacks,
    ): HorizontalScrollView {
        val row =
            LinearLayout(context).apply {
                orientation = LinearLayout.HORIZONTAL
                if (installed) {
                    val gap = {
                        LinearLayout.LayoutParams(
                                LinearLayout.LayoutParams.WRAP_CONTENT,
                                LinearLayout.LayoutParams.WRAP_CONTENT,
                            )
                            .apply { marginStart = MARGIN_GAP }
                    }
                    addView(
                        actionBtn(context, context.getString(R.string.action_launch), COLOR_ACCENT, !busy) {
                            callbacks.onLaunch(app)
                        },
                    )
                    addView(
                        actionBtn(context, context.getString(R.string.action_pin), COLOR_SURFACE, !busy) {
                            callbacks.onPin(app)
                        },
                        gap(),
                    )
                    addView(
                        actionBtn(
                            context,
                            context.getString(R.string.action_uninstall),
                            COLOR_SURFACE,
                            !busy,
                        ) {
                            callbacks.onUninstall(app)
                        },
                        gap(),
                    )
                } else {
                    addView(
                        actionBtn(context, context.getString(R.string.action_install), COLOR_ACCENT, !busy) {
                            callbacks.onInstall(app)
                        },
                    )
                }
            }
        return HorizontalScrollView(context).apply {
            isHorizontalScrollBarEnabled = false
            addView(row)
        }
    }

    private fun actionBtn(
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
            textSize = SUBTITLE_SP
            setTextColor(Color.parseColor(COLOR_TEXT_PRIMARY))
            alpha = if (enabled) 1f else DISABLED_ALPHA
            background = roundedBg(bgHex, RADIUS_BTN)
            setPadding(PAD_BTN_H, PAD_BTN_V, PAD_BTN_H, PAD_BTN_V)
            setOnClickListener { onClick() }
        }

    private fun chip(context: Context, label: String, bgHex: String, fgHex: String): TextView =
        TextView(context).apply {
            text = label
            textSize = BADGE_SP
            setTextColor(Color.parseColor(fgHex))
            background = roundedBg(bgHex, RADIUS_CHIP)
            setPadding(PAD_CHIP_H, PAD_CHIP_V, PAD_CHIP_H, PAD_CHIP_V)
        }

    private fun wrapWithTopMargin(topMarginPx: Int): LinearLayout.LayoutParams =
        LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT,
            )
            .apply { topMargin = topMarginPx }
}
