package dev.caracal.app

import android.content.Context
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.view.Gravity
import android.widget.Button
import android.widget.EditText
import android.widget.HorizontalScrollView
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import androidx.core.graphics.toColorInt

internal data class StoreViewPalette(
    val bg: String,
    val card: String,
    val surface: String,
    val accent: String,
    val onAccent: String,
    val installed: String,
    val onInstalled: String,
    val textPrimary: String,
    val textSecondary: String,
    val textMuted: String,
)

internal object AppStoreViews {
    private val DARK_PALETTE =
        StoreViewPalette(
            bg = "#141A24",
            card = "#1E2636",
            surface = "#253044",
            accent = "#E87435",
            onAccent = "#1F0E05",
            installed = "#2E7D32",
            onInstalled = "#E8F5E9",
            textPrimary = "#F3F6FA",
            textSecondary = "#A9B5C9",
            textMuted = "#7F8EA6",
        )
    private val LIGHT_PALETTE =
        StoreViewPalette(
            bg = "#F8F9FC",
            card = "#ECEFF6",
            surface = "#DDE3EE",
            accent = "#C85A1E",
            onAccent = "#FFFFFF",
            installed = "#2E7D32",
            onInstalled = "#FFFFFF",
            textPrimary = "#141A24",
            textSecondary = "#4A566B",
            textMuted = "#64748B",
        )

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

    fun paletteFor(context: Context): StoreViewPalette =
        if (isDarkThemeActive(context)) DARK_PALETTE else LIGHT_PALETTE

    data class CardCallbacks(
        val onInstall: (CatalogManager.CatalogApp) -> Unit,
        val onUninstall: (CatalogManager.CatalogApp) -> Unit,
        val onLaunch: (CatalogManager.CatalogApp) -> Unit,
        val onPin: (CatalogManager.CatalogApp) -> Unit,
    )

    fun roundedBg(colorHex: String, radiusPx: Float): GradientDrawable =
        GradientDrawable().apply {
            setColor(colorHex.toColorInt())
            cornerRadius = radiusPx
        }

    fun buildHeader(context: Context, hostArch: HostArchitecture, summaryView: TextView): LinearLayout {
        val p = paletteFor(context)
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
                setTextColor(p.textPrimary.toColorInt())
            }
        val archPill =
            chip(
                context,
                context.getString(R.string.store_legacy_host_arch, hostArch.displayLabel),
                p.surface,
                p.textPrimary,
            )
        summaryView.apply {
            textSize = SUBTITLE_SP
            setTextColor(p.textSecondary.toColorInt())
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

    fun buildSearchInput(context: Context): EditText {
        val p = paletteFor(context)
        return EditText(context).apply {
            hint = context.getString(R.string.store_legacy_search_hint)
            setSingleLine(true)
            setTextColor(p.textPrimary.toColorInt())
            setHintTextColor(p.textMuted.toColorInt())
            background = roundedBg(p.card, RADIUS_INPUT)
            setPadding(PAD_INPUT_H, PAD_INPUT_V, PAD_INPUT_H, PAD_INPUT_V)
        }
    }

    fun buildCategoryStrip(
        context: Context,
        categories: List<String>,
        selected: String,
        onSelect: (String) -> Unit,
    ): HorizontalScrollView {
        val p = paletteFor(context)
        val row = LinearLayout(context).apply { orientation = LinearLayout.HORIZONTAL }
        for (cat in categories) {
            val active = cat == selected
            val btn =
                Button(context).apply {
                    text = localizedCategoryLabel(context, cat)
                    isAllCaps = false
                    textSize = SUBTITLE_SP
                    setTextColor((if (active) p.onAccent else p.textSecondary).toColorInt())
                    background = roundedBg(if (active) p.accent else p.surface, RADIUS_CHIP)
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
        val p = paletteFor(context)
        val spec = app.resolveFor(hostArch)
        val sourceLine =
            when {
                spec.archiveUrl != null -> "archive (${hostArch.catalogArch}): ${spec.app.id}"
                spec.npmPackage != null -> "npm: ${spec.npmPackage}"
                spec.debUrl != null -> "deb (${hostArch.catalogArch}): ${spec.packages.joinToString(", ")}"
                else -> "apt (${hostArch.debianArch}): ${spec.packages.joinToString(", ")}"
            }
        val summary =
            TextView(context).apply {
                text = localizedAppSummary(context, app)
                textSize = BODY_SP
                setTextColor(p.textSecondary.toColorInt())
            }
        val meta =
            TextView(context).apply {
                val cats = app.categories.joinToString(" · ") { localizedCategoryLabel(context, it) }
                text = context.getString(R.string.store_card_meta_format, cats, sourceLine)
                textSize = SUBTITLE_SP
                setTextColor(p.textMuted.toColorInt())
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
            background = roundedBg(p.card, RADIUS_CARD)
            setPadding(PAD_CARD, PAD_CARD, PAD_CARD, PAD_CARD)
            addView(buildCardHeader(context, app.name, hostArch, installed, p))
            addView(summary, wrapWithTopMargin(MARGIN_SUMMARY_TOP))
            addView(meta, wrapWithTopMargin(MARGIN_META_TOP))
            addView(
                buildActionRow(context, app, installed, busy, p, callbacks),
                wrapWithTopMargin(MARGIN_ACTIONS_TOP),
            )
        }
    }

    fun buildLogPanel(context: Context): TextView {
        val p = paletteFor(context)
        return TextView(context).apply {
            textSize = LOG_SP
            typeface = Typeface.MONOSPACE
            setTextColor(p.textSecondary.toColorInt())
            background = roundedBg(p.card, RADIUS_INPUT)
            setPadding(PAD_LOG_H, PAD_LOG_V, PAD_LOG_H, PAD_LOG_V)
            minHeight = LOG_HEIGHT_PX
            setTextIsSelectable(true)
        }
    }

    private fun buildCardHeader(
        context: Context,
        appName: String,
        hostArch: HostArchitecture,
        installed: Boolean,
        p: StoreViewPalette,
    ): LinearLayout =
        LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            addView(
                TextView(context).apply {
                    text = appName
                    textSize = CARD_TITLE_SP
                    setTypeface(null, Typeface.BOLD)
                    setTextColor(p.textPrimary.toColorInt())
                },
                LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f),
            )
            addView(chip(context, hostArch.catalogArch, p.surface, p.textSecondary))
            addView(
                chip(
                    context,
                    context.getString(if (installed) R.string.badge_installed else R.string.badge_available),
                    if (installed) p.installed else p.surface,
                    if (installed) p.onInstalled else p.textPrimary,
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
        p: StoreViewPalette,
        callbacks: CardCallbacks,
    ): HorizontalScrollView {
        val row =
            LinearLayout(context).apply {
                orientation = LinearLayout.HORIZONTAL
                if (installed) {
                    addInstalledActionButtons(this, context, app, busy, p, callbacks)
                } else {
                    addView(
                        storeActionBtn(
                            context,
                            context.getString(R.string.action_install),
                            p.accent,
                            p.onAccent,
                            !busy,
                        ) {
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
}

private const val STORE_SUBTITLE_SP = 12f
private const val STORE_BADGE_SP = 11f
private const val STORE_RADIUS_BTN = 14f
private const val STORE_RADIUS_CHIP = 999f
private const val STORE_PAD_CHIP_H = 18
private const val STORE_PAD_CHIP_V = 8
private const val STORE_PAD_BTN_H = 26
private const val STORE_PAD_BTN_V = 12
private const val STORE_MARGIN_GAP = 14
private const val STORE_DISABLED_ALPHA = 0.5f

private fun addInstalledActionButtons(
    row: LinearLayout,
    context: Context,
    app: CatalogManager.CatalogApp,
    busy: Boolean,
    p: StoreViewPalette,
    callbacks: AppStoreViews.CardCallbacks,
) {
    val gap = {
        LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                LinearLayout.LayoutParams.WRAP_CONTENT,
            )
            .apply { marginStart = STORE_MARGIN_GAP }
    }
    row.addView(
        storeActionBtn(context, context.getString(R.string.action_launch), p.accent, p.onAccent, !busy) {
            callbacks.onLaunch(app)
        },
    )
    row.addView(
        storeActionBtn(context, context.getString(R.string.action_pin), p.surface, p.textPrimary, !busy) {
            callbacks.onPin(app)
        },
        gap(),
    )
    row.addView(
        storeActionBtn(
            context,
            context.getString(R.string.action_uninstall),
            p.surface,
            p.textPrimary,
            !busy,
        ) {
            callbacks.onUninstall(app)
        },
        gap(),
    )
}

private fun storeActionBtn(
    context: Context,
    label: String,
    bgHex: String,
    fgHex: String,
    enabled: Boolean,
    onClick: () -> Unit,
): Button =
    Button(context).apply {
        text = label
        isAllCaps = false
        isEnabled = enabled
        textSize = STORE_SUBTITLE_SP
        setTextColor(fgHex.toColorInt())
        alpha = if (enabled) 1f else STORE_DISABLED_ALPHA
        background = AppStoreViews.roundedBg(bgHex, STORE_RADIUS_BTN)
        setPadding(STORE_PAD_BTN_H, STORE_PAD_BTN_V, STORE_PAD_BTN_H, STORE_PAD_BTN_V)
        setOnClickListener { onClick() }
    }

private fun chip(context: Context, label: String, bgHex: String, fgHex: String): TextView =
    TextView(context).apply {
        text = label
        textSize = STORE_BADGE_SP
        setTextColor(fgHex.toColorInt())
        background = AppStoreViews.roundedBg(bgHex, STORE_RADIUS_CHIP)
        setPadding(STORE_PAD_CHIP_H, STORE_PAD_CHIP_V, STORE_PAD_CHIP_H, STORE_PAD_CHIP_V)
    }

private fun wrapWithTopMargin(topMarginPx: Int): LinearLayout.LayoutParams =
    LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT,
            LinearLayout.LayoutParams.WRAP_CONTENT,
        )
        .apply { topMargin = topMarginPx }
