package dev.caracal.app

import android.content.Context
import android.graphics.Color
import android.graphics.Typeface
import android.view.Gravity
import android.view.View
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView

internal object HomeAppsTabView {
    private const val ICON_PX = 96
    private const val TITLE_SP = 21f
    private const val SUBTITLE_SP = 17f
    private const val PAD_H = 32
    private const val PAD_TOP = 28
    private const val PAD_BOTTOM = 28
    private const val GAP_SM = 12
    private const val GAP_MD = 18
    private const val GAP_LG = 24

    data class HomeState(
        val hostArch: HostArchitecture,
        val debianVersion: String,
        val compatibleApps: List<CatalogManager.CatalogApp>,
        val installedPackages: Set<String>,
        val busyMessage: String?,
    )

    data class HomeCallbacks(
        val onRefresh: () -> Unit,
        val onOpenStore: () -> Unit,
        val cardCallbacks: AppStoreViews.CardCallbacks,
    )

    fun buildView(context: Context, state: HomeState, callbacks: HomeCallbacks): View {
        val column =
            LinearLayout(context).apply {
                orientation = LinearLayout.VERTICAL
                setPadding(PAD_H, PAD_TOP, PAD_H, PAD_BOTTOM)
            }
        column.addView(buildHeader(context, state, callbacks.onRefresh))
        state.busyMessage?.let { column.addView(buildBusyBanner(context, it), matchWrapTop(GAP_MD)) }

        val installed =
            state.compatibleApps.filter {
                AppStoreManager.isInstalled(it, state.installedPackages, state.hostArch)
            }
        val busy = state.busyMessage != null
        if (installed.isEmpty()) {
            column.addView(buildEmptyState(context, callbacks.onOpenStore), matchWrapTop(GAP_LG))
            column.addView(CaracalUiTokens.sectionTitle(context, "Starter Apps"), matchWrapTop(GAP_LG))
            val starters = selectStarterApps(state.compatibleApps)
            for (app in starters) {
                column.addView(
                    AppStoreViews.buildAppCard(
                        context,
                        app,
                        state.hostArch,
                        installed = false,
                        busy = busy,
                        callbacks = callbacks.cardCallbacks,
                    ),
                    matchWrapTop(GAP_MD),
                )
            }
        } else {
            column.addView(CaracalUiTokens.sectionTitle(context, "Installed Apps"), matchWrapTop(GAP_LG))
            for (app in installed) {
                column.addView(
                    AppStoreViews.buildAppCard(
                        context,
                        app,
                        state.hostArch,
                        installed = true,
                        busy = busy,
                        callbacks = callbacks.cardCallbacks,
                    ),
                    matchWrapTop(GAP_MD),
                )
            }
        }
        return ScrollView(context).apply { addView(column) }
    }

    private fun buildHeader(context: Context, state: HomeState, onRefresh: () -> Unit): LinearLayout {
        val icon =
            ImageView(context).apply {
                setImageResource(R.mipmap.ic_launcher)
                scaleType = ImageView.ScaleType.FIT_CENTER
            }
        val title =
            TextView(context).apply {
                text = "Caracal"
                textSize = TITLE_SP
                setTypeface(null, Typeface.BOLD)
                setTextColor(Color.parseColor(CaracalUiTokens.COLOR_TEXT_PRIMARY))
            }
        val badge =
            CaracalUiTokens.chip(
                context,
                "Debian ${state.debianVersion} · ${state.hostArch.catalogArch}",
                CaracalUiTokens.COLOR_INSTALLED,
            )
        val meta =
            LinearLayout(context).apply {
                orientation = LinearLayout.VERTICAL
                setPadding(GAP_MD, 0, GAP_SM, 0)
                addView(title)
                addView(badge, wrapTop(GAP_SM))
            }
        val refresh =
            CaracalUiTokens.chip(context, "Refresh", CaracalUiTokens.COLOR_SURFACE).apply {
                setOnClickListener { onRefresh() }
            }
        return LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            addView(icon, LinearLayout.LayoutParams(ICON_PX, ICON_PX))
            addView(meta, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
            addView(refresh)
        }
    }

    private fun buildEmptyState(context: Context, onOpenStore: () -> Unit): LinearLayout =
        CaracalUiTokens.card(context).apply {
            addView(
                TextView(context).apply {
                    text = "Your Linux desktop is ready"
                    textSize = SUBTITLE_SP
                    setTypeface(null, Typeface.BOLD)
                    setTextColor(Color.parseColor(CaracalUiTokens.COLOR_TEXT_PRIMARY))
                },
            )
            addView(
                CaracalUiTokens.bodyText(
                    context,
                    "Install a starter app below or browse the Store to add desktop apps.",
                ),
                matchWrapTop(GAP_SM),
            )
            addView(
                CaracalUiTokens.primaryButton(context, "Browse All Apps in Store", onClick = onOpenStore),
                wrapTop(GAP_MD),
            )
        }

    private fun buildBusyBanner(context: Context, message: String): LinearLayout =
        CaracalUiTokens.card(context, CaracalUiTokens.COLOR_SURFACE).apply {
            addView(CaracalUiTokens.bodyText(context, message, CaracalUiTokens.COLOR_TEXT_PRIMARY))
        }

    private fun matchWrapTop(topMarginPx: Int): LinearLayout.LayoutParams =
        LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT,
            )
            .apply { topMargin = topMarginPx }

    private fun wrapTop(topMarginPx: Int): LinearLayout.LayoutParams =
        LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                LinearLayout.LayoutParams.WRAP_CONTENT,
            )
            .apply { topMargin = topMarginPx }
}
