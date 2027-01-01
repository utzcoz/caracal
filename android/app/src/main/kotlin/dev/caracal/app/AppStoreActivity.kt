package dev.caracal.app

import android.app.Activity
import android.content.Context
import android.os.Bundle
import android.text.Editable
import android.text.TextWatcher
import android.util.Log
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import androidx.core.graphics.toColorInt
import dev.caracal.backend.tracebox.TraceboxBackend
import java.io.File
import java.io.IOException
import java.util.concurrent.Executors
import org.json.JSONException

class AppStoreActivity : Activity() {
    private val executor = Executors.newSingleThreadExecutor()
    private lateinit var hostArch: HostArchitecture
    private lateinit var storeManager: AppStoreManager
    private lateinit var summaryView: TextView
    private lateinit var categoryContainer: LinearLayout
    private lateinit var listContainer: LinearLayout
    private lateinit var logView: TextView

    private var allCompatible: List<CatalogManager.CatalogApp> = emptyList()
    private var hiddenCount: Int = 0
    private var installedPackages: Set<String> = emptySet()
    private var selectedCategory: String = CATEGORY_ALL
    private var searchQuery: String = ""
    private var isBusy: Boolean = false
    private val bufferedLogLines = ArrayDeque<String>()
    private val logBatcher =
        UiLogBatcher.forMainLooper(maxPending = MAX_LOG_LINES) { batch ->
            bufferedLogLines.addAll(batch)
            while (bufferedLogLines.size > MAX_LOG_LINES) {
                bufferedLogLines.removeFirst()
            }
            if (::logView.isInitialized) {
                logView.text = bufferedLogLines.joinToString("\n")
            }
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        hostArch = HostArchitecture.detect()
        storeManager = AppStoreManager(applicationContext, TraceboxBackend(applicationContext))
        setContentView(buildRootLayout())
        loadCatalogAndState()
    }

    override fun onDestroy() {
        executor.shutdownNow()
        super.onDestroy()
    }

    private fun buildRootLayout(): LinearLayout {
        summaryView = TextView(this)
        categoryContainer = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        listContainer = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        logView = AppStoreViews.buildLogPanel(this)

        val searchInput =
            AppStoreViews.buildSearchInput(this).apply {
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
        val listScroll = ScrollView(this).apply { addView(listContainer) }
        val logScroll = ScrollView(this).apply { addView(logView) }
        val searchLp =
            LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.MATCH_PARENT,
                    LinearLayout.LayoutParams.WRAP_CONTENT,
                )
                .apply { topMargin = MARGIN_SEARCH_TOP }
        val catLp =
            LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.MATCH_PARENT,
                    LinearLayout.LayoutParams.WRAP_CONTENT,
                )
                .apply { topMargin = MARGIN_SECTION_TOP }
        val listLp =
            LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f).apply {
                topMargin = MARGIN_SECTION_TOP
            }
        val logLp =
            LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LOG_PANEL_HEIGHT).apply {
                topMargin = MARGIN_LOG_TOP
            }

        return LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(AppStoreViews.paletteFor(this@AppStoreActivity).bg.toColorInt())
            setPadding(PAD_H, PAD_TOP, PAD_H, PAD_BOTTOM)
            addView(AppStoreViews.buildHeader(this@AppStoreActivity, hostArch, summaryView))
            addView(searchInput, searchLp)
            addView(categoryContainer, catLp)
            addView(listScroll, listLp)
            addView(logScroll, logLp)
        }
    }

    private fun loadCatalogAndState() {
        executor.execute {
            try {
                val catalog = CatalogManager.loadVerifiedCatalog(applicationContext)
                allCompatible = catalog.compatibleApps(hostArch)
                hiddenCount = catalog.incompatibleCount(hostArch)
                installedPackages = storeManager.detectInstalledPackages(hostArch)
                val readyMsg =
                    if (storeManager.isRootfsReady()) "rootfs ready" else "bootstrap required to install"
                appendLog("Verified catalog v${catalog.version} for ${hostArch.displayLabel} ($readyMsg)")
                runOnUiThread {
                    renderCategories()
                    renderApps()
                    maybeAutoLaunchShortcut()
                }
            } catch (e: IOException) {
                appendLog("Failed to load catalog: ${e.message}")
            } catch (e: SecurityException) {
                appendLog("Catalog signature invalid: ${e.message}")
            } catch (e: JSONException) {
                appendLog("Catalog JSON invalid: ${e.message}")
            }
        }
    }

    private fun maybeAutoLaunchShortcut() {
        val targetId = intent?.getStringExtra(EXTRA_LAUNCH_APP_ID) ?: return
        intent.removeExtra(EXTRA_LAUNCH_APP_ID)
        val app = allCompatible.firstOrNull { it.id == targetId }
        if (app == null) {
            appendLog("Shortcut app '$targetId' is unavailable on ${hostArch.displayLabel}")
            return
        }
        runAppOperation(app) { a, arch, log -> launchOnStarterDisplay(a, arch, log) }
    }

    private fun renderCategories() {
        categoryContainer.removeAllViews()
        val strip =
            AppStoreViews.buildCategoryStrip(this, CATEGORIES, selectedCategory) { chosen ->
                selectedCategory = chosen
                renderCategories()
                renderApps()
            }
        categoryContainer.addView(strip)
    }

    private fun renderApps() {
        val rootfsState =
            if (storeManager.isRootfsReady()) "" else getString(R.string.store_legacy_bootstrap_needed)
        summaryView.text =
            resources.getQuantityString(
                R.plurals.store_legacy_summary,
                allCompatible.size,
                allCompatible.size,
                hiddenCount,
                rootfsState,
            )
        listContainer.removeAllViews()

        val filtered =
            filterApps(this, allCompatible, installedPackages, hostArch, selectedCategory, searchQuery)
        if (filtered.isEmpty()) {
            listContainer.addView(
                TextView(this).apply {
                    text = getString(R.string.store_legacy_empty, hostArch.catalogArch)
                    setTextColor(
                        AppStoreViews.paletteFor(this@AppStoreActivity).textMuted.toColorInt(),
                    )
                    setPadding(EMPTY_PAD_H, EMPTY_PAD_V, EMPTY_PAD_H, EMPTY_PAD_V)
                },
            )
            return
        }
        val callbacks =
            AppStoreViews.CardCallbacks(
                onInstall = { runAppOperation(it, storeManager::installApp) },
                onUninstall = { runAppOperation(it, storeManager::uninstallApp) },
                onLaunch = {
                    runAppOperation(it) { app, arch, log -> launchOnStarterDisplay(app, arch, log) }
                },
                onPin = ::pinShortcut,
            )
        for (app in filtered) {
            val installed = AppStoreManager.isInstalled(app, installedPackages, hostArch)
            listContainer.addView(
                AppStoreViews.buildAppCard(this, app, hostArch, installed, isBusy, callbacks),
            )
        }
    }

    private fun runAppOperation(
        app: CatalogManager.CatalogApp,
        op: (CatalogManager.CatalogApp, HostArchitecture, (String) -> Unit) -> StoreOpResult,
    ) {
        if (isBusy) return
        isBusy = true
        renderApps()
        executor.execute {
            val result = op(app, hostArch, ::appendLog)
            installedPackages = storeManager.detectInstalledPackages(hostArch)
            runOnUiThread {
                isBusy = false
                renderApps()
                Toast.makeText(this, result.message, Toast.LENGTH_SHORT).show()
            }
        }
    }

    private fun launchOnStarterDisplay(
        app: CatalogManager.CatalogApp,
        hostArch: HostArchitecture,
        log: (String) -> Unit,
    ): StoreOpResult =
        storeManager.launchApp(
            app = app,
            hostArch = hostArch,
            onOutput = log,
            launchDisplayId = safeDisplayId(),
        )

    private fun pinShortcut(app: CatalogManager.CatalogApp) {
        executor.execute {
            val launchIntent = AppStoreManager.buildShortcutLaunchIntent(this, app.id)
            val icon = LinuxAppIconResolver.loadAdaptiveIcon(File(filesDir, "rootfs"), app)
            val pinned =
                ShortcutHelper.pinAppShortcut(
                    context = this,
                    shortcutId = "caracal-app-${app.id}",
                    label = app.name,
                    launchIntent = launchIntent,
                    icon = icon,
                )
            val msg =
                if (pinned) {
                    getString(R.string.msg_shortcut_added, app.name)
                } else {
                    getString(R.string.msg_shortcut_unsupported)
                }
            appendLog(msg)
            runOnUiThread { Toast.makeText(this, msg, Toast.LENGTH_SHORT).show() }
        }
    }

    private fun appendLog(line: String) {
        Log.i(TAG, line)
        logBatcher.enqueue(line)
    }

    companion object {
        private const val TAG = "CaracalStore"
        const val EXTRA_LAUNCH_APP_ID = "dev.caracal.app.EXTRA_LAUNCH_APP_ID"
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
        private const val PAD_TOP = 44
        private const val PAD_BOTTOM = 28
        private const val MARGIN_SEARCH_TOP = 18
        private const val MARGIN_SECTION_TOP = 14
        private const val MARGIN_LOG_TOP = 12
        private const val EMPTY_PAD_H = 8
        private const val EMPTY_PAD_V = 24
        private const val LOG_PANEL_HEIGHT = 240
        private const val MAX_LOG_LINES = 200

        private fun filterApps(
            context: Context,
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
                        localizedAppSummary(context, app).lowercase().contains(needle) ||
                        app.categories.any {
                            localizedCategoryLabel(context, it).lowercase().contains(needle)
                        } ||
                        app.packages.any { it.lowercase().contains(needle) }
                catOk && textOk
            }
        }
    }
}
