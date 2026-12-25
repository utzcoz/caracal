package dev.caracal.app

import android.content.Context
import android.graphics.Color
import android.text.Editable
import android.text.TextWatcher
import android.view.Gravity
import android.view.View
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView

internal class StoreTabController(
    private val context: Context,
    private val hostArch: HostArchitecture,
    private val callbacks: AppStoreViews.CardCallbacks,
) {
    private lateinit var summaryView: TextView
    private lateinit var categoryContainer: LinearLayout
    private lateinit var countView: TextView
    private lateinit var toggleLogChip: TextView
    private lateinit var logPanel: TextView
    private lateinit var listContainer: LinearLayout

    private var compatibleApps: List<CatalogManager.CatalogApp> = emptyList()
    private var hiddenCount: Int = 0
    private var installedPackages: Set<String> = emptySet()
    private var selectedCategory: String = CATEGORY_ALL
    private var searchQuery: String = ""
    private var isBusy: Boolean = false
    private var showLog: Boolean = false
    private val logLines = ArrayList<String>()

    fun buildView(): View {
        summaryView = TextView(context)
        categoryContainer = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL }
        countView = CaracalUiTokens.mutedText(context, "")
        logPanel = AppStoreViews.buildLogPanel(context).apply { visibility = View.GONE }
        toggleLogChip =
            CaracalUiTokens.chip(context, "Details", CaracalUiTokens.COLOR_SURFACE).apply {
                setOnClickListener {
                    showLog = !showLog
                    logPanel.visibility = if (showLog) View.VISIBLE else View.GONE
                    text = if (showLog) "Hide Log" else "Details"
                }
            }
        listContainer = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL }

        val searchInput =
            AppStoreViews.buildSearchInput(context).apply {
                addTextChangedListener(
                    object : TextWatcher {
                        override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) =
                            Unit

                        override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) =
                            Unit

                        override fun afterTextChanged(s: Editable?) {
                            searchQuery = s?.toString().orEmpty().trim()
                            renderApps()
                        }
                    },
                )
            }
        val metaBar =
            LinearLayout(context).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                addView(countView, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
                addView(toggleLogChip)
            }
        val content =
            LinearLayout(context).apply {
                orientation = LinearLayout.VERTICAL
                setPadding(PAD_H, PAD_TOP, PAD_H, PAD_BOTTOM)
                addView(AppStoreViews.buildHeader(context, hostArch, summaryView))
                addView(searchInput, matchWrapTop(GAP_MD))
                addView(categoryContainer, matchWrapTop(GAP_SM))
                addView(metaBar, matchWrapTop(GAP_SM))
                addView(logPanel, matchWrapTop(GAP_SM))
                addView(listContainer, matchWrapTop(GAP_SM))
            }
        renderCategories()
        renderApps()
        return ScrollView(context).apply { addView(content) }
    }

    fun updateState(
        apps: List<CatalogManager.CatalogApp>,
        hidden: Int,
        installed: Set<String>,
        busy: Boolean,
    ) {
        compatibleApps = apps
        hiddenCount = hidden
        installedPackages = installed
        isBusy = busy
        if (::listContainer.isInitialized) {
            renderCategories()
            renderApps()
        }
    }

    fun appendLog(line: String) {
        logLines.add(line)
        if (logLines.size > MAX_LOG_LINES) logLines.removeAt(0)
        if (::logPanel.isInitialized) {
            logPanel.text = logLines.joinToString("\n")
        }
    }

    private fun renderCategories() {
        categoryContainer.removeAllViews()
        categoryContainer.addView(
            AppStoreViews.buildCategoryStrip(context, CATEGORIES, selectedCategory) { chosen ->
                selectedCategory = chosen
                renderCategories()
                renderApps()
            },
        )
    }

    private fun renderApps() {
        summaryView.text = "${compatibleApps.size} compatible · $hiddenCount other-arch hidden"
        val filtered = filterApps(compatibleApps, installedPackages, hostArch, selectedCategory, searchQuery)
        countView.text = "${filtered.size} app(s) shown"
        listContainer.removeAllViews()
        if (filtered.isEmpty()) {
            listContainer.addView(
                TextView(context).apply {
                    text = "No matching ${hostArch.catalogArch} apps found."
                    setTextColor(Color.parseColor(CaracalUiTokens.COLOR_TEXT_MUTED))
                    setPadding(GAP_SM, GAP_LG, GAP_SM, GAP_LG)
                },
            )
            return
        }
        for (app in filtered) {
            val installed = AppStoreManager.isInstalled(app, installedPackages, hostArch)
            listContainer.addView(
                AppStoreViews.buildAppCard(context, app, hostArch, installed, isBusy, callbacks),
            )
        }
    }

    companion object {
        private const val CATEGORY_ALL = "All"
        private const val CATEGORY_INSTALLED = "Installed"
        private val CATEGORIES =
            listOf(
                CATEGORY_ALL,
                CATEGORY_INSTALLED,
                "Development",
                "Network",
                "Office",
                "Graphics",
                "AudioVideo",
                "System",
            )
        private const val PAD_H = 32
        private const val PAD_TOP = 28
        private const val PAD_BOTTOM = 28
        private const val GAP_SM = 12
        private const val GAP_MD = 16
        private const val GAP_LG = 24
        private const val MAX_LOG_LINES = 80

        private fun matchWrapTop(topMarginPx: Int): LinearLayout.LayoutParams =
            LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.MATCH_PARENT,
                    LinearLayout.LayoutParams.WRAP_CONTENT,
                )
                .apply { topMargin = topMarginPx }

        private fun filterApps(
            apps: List<CatalogManager.CatalogApp>,
            installedPackages: Set<String>,
            hostArch: HostArchitecture,
            selectedCategory: String,
            searchQuery: String,
        ): List<CatalogManager.CatalogApp> {
            val needle = searchQuery.lowercase()
            return apps.filter { app ->
                val catOk =
                    when (selectedCategory) {
                        CATEGORY_ALL -> true
                        CATEGORY_INSTALLED -> AppStoreManager.isInstalled(app, installedPackages, hostArch)
                        else -> app.categories.any { it.equals(selectedCategory, ignoreCase = true) }
                    }
                val textOk =
                    needle.isEmpty() ||
                        app.name.lowercase().contains(needle) ||
                        app.summary.lowercase().contains(needle) ||
                        app.packages.any { it.lowercase().contains(needle) }
                catOk && textOk
            }
        }
    }
}
