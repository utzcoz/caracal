package dev.caracal.app

import android.app.Activity
import android.content.Intent
import android.graphics.Color
import android.graphics.Typeface
import android.os.Bundle
import android.util.Log
import android.view.Gravity
import android.view.View
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import dev.caracal.backend.tracebox.RootfsProvisioner
import dev.caracal.backend.tracebox.TraceboxBackend
import java.io.File
import java.io.IOException
import java.util.concurrent.Executors
import org.json.JSONException

class MainActivity : Activity() {
    internal enum class Tab {
        APPS,
        STORE,
        SETTINGS,
    }

    private val executor = Executors.newSingleThreadExecutor()
    private lateinit var backend: TraceboxBackend
    private lateinit var hostArch: HostArchitecture
    private lateinit var storeManager: AppStoreManager
    private lateinit var cardCallbacks: AppStoreViews.CardCallbacks
    private lateinit var storeController: StoreTabController
    private var storeView: View? = null
    private lateinit var contentFrame: FrameLayout
    private lateinit var navRow: LinearLayout

    private var activeTab: Tab = Tab.APPS
    private var inShell: Boolean = false
    private var compatibleApps: List<CatalogManager.CatalogApp> = emptyList()
    private var hiddenCount: Int = 0
    private var installedPackages: Set<String> = emptySet()
    private var busyMessage: String? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        backend = TraceboxBackend(applicationContext)
        hostArch = HostArchitecture.detect()
        storeManager = AppStoreManager(applicationContext, backend)
        cardCallbacks =
            AppStoreViews.CardCallbacks(
                onInstall = {
                    runStoreOp("Installing ${it.name}...") { log ->
                        storeManager.installApp(it, hostArch, log)
                    }
                },
                onUninstall = {
                    runStoreOp("Uninstalling ${it.name}...") { log ->
                        storeManager.uninstallApp(it, hostArch, log)
                    }
                },
                onLaunch = {
                    runStoreOp("Launching ${it.name}...") { log -> storeManager.launchApp(it, hostArch, log) }
                },
                onPin = ::pinShortcut,
            )
        storeController = StoreTabController(this, hostArch, cardCallbacks)

        if (hasAutostartIntent(intent)) {
            startHeadlessAutostart()
            return
        }

        val rootfs = File(filesDir, "rootfs")
        if (storeManager.isRootfsReady() && RootfsProvisioner.isGuestRuntimePresent(rootfs)) {
            showMainShell()
        } else {
            showSetup()
        }
    }

    override fun onResume() {
        super.onResume()
        if (inShell) refreshState()
    }

    override fun onDestroy() {
        executor.shutdownNow()
        super.onDestroy()
    }

    private fun startHeadlessAutostart() {
        val logView = AppStoreViews.buildLogPanel(this)
        val root =
            LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                setBackgroundColor(Color.parseColor(CaracalUiTokens.COLOR_BG))
                setPadding(PAD_H, PAD_H, PAD_H, PAD_H)
                addView(
                    ScrollView(this@MainActivity).apply { addView(logView) },
                    LinearLayout.LayoutParams(-1, -1),
                )
            }
        CaracalUiTokens.applySystemBarInsets(root)
        setContentView(root)
        val appendLog: (String) -> Unit = { line ->
            Log.i(TAG, line)
            runOnUiThread { logView.append("$line\n") }
        }
        val caps = backend.probeCapabilities()
        appendLog(
            "probe: available=${caps.available} abi=${caps.abi} " +
                "pageSize=${caps.pageSizeBytes} landlockAbi=${caps.landlockAbi} note=${caps.note}",
        )
        dispatchAutostartIntent(this, backend, executor, appendLog) { cmd ->
            runGuestPtyCommand(this, backend, cmd, appendLog)
        }
    }

    private fun showSetup() {
        inShell = false
        val view =
            SetupViewController(this, executor, hostArch) {
                    activeTab = Tab.APPS
                    showMainShell()
                }
                .buildView()
        CaracalUiTokens.applySystemBarInsets(view)
        setContentView(view)
    }

    private fun showMainShell() {
        inShell = true
        storeView = storeController.buildView()
        contentFrame = FrameLayout(this)
        val divider = View(this).apply { setBackgroundColor(Color.parseColor(CaracalUiTokens.COLOR_DIVIDER)) }
        navRow =
            LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                setBackgroundColor(Color.parseColor(CaracalUiTokens.COLOR_NAV_BG))
                setPadding(0, NAV_PAD_V, 0, NAV_PAD_V)
            }
        val root =
            LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                setBackgroundColor(Color.parseColor(CaracalUiTokens.COLOR_BG))
                addView(contentFrame, LinearLayout.LayoutParams(-1, 0, 1f))
                addView(divider, LinearLayout.LayoutParams(-1, DIVIDER_PX))
                addView(navRow, LinearLayout.LayoutParams(-1, LinearLayout.LayoutParams.WRAP_CONTENT))
            }
        CaracalUiTokens.applySystemBarInsets(root)
        setContentView(root)
        renderShell()
        refreshState()
    }

    private fun renderShell() {
        populateNavRow(this, navRow, activeTab) { chosen ->
            if (activeTab != chosen) {
                activeTab = chosen
                renderShell()
            }
        }
        val debVer = storeManager.readDebianVersion()
        val busy = busyMessage != null
        val view =
            when (activeTab) {
                Tab.APPS ->
                    HomeAppsTabView.buildView(
                        this,
                        HomeAppsTabView.HomeState(
                            hostArch,
                            debVer,
                            compatibleApps,
                            installedPackages,
                            busyMessage,
                        ),
                        HomeAppsTabView.HomeCallbacks(
                            onRefresh = ::refreshState,
                            onOpenStore = {
                                activeTab = Tab.STORE
                                renderShell()
                            },
                            cardCallbacks = cardCallbacks,
                        ),
                    )
                Tab.STORE ->
                    (storeView ?: storeController.buildView().also { storeView = it }).also {
                        storeController.updateState(compatibleApps, hiddenCount, installedPackages, busy)
                    }
                Tab.SETTINGS ->
                    SettingsTabView.buildView(
                        this,
                        SettingsTabView.SettingsState(
                            hostArch,
                            debVer,
                            RootfsProvisioner.isGuestRuntimePresent(File(filesDir, "rootfs")),
                            busy,
                        ),
                        SettingsTabView.SettingsCallbacks(
                            onUpdatePackages = {
                                runStoreOp("Updating package index...") { log ->
                                    storeManager.updatePackages(log)
                                }
                            },
                            onResetConfirmed = ::resetEnvironment,
                            onOpenDiagnostics = {
                                startActivity(Intent(this, DiagnosticsActivity::class.java))
                            },
                        ),
                    )
            }
        contentFrame.removeAllViews()
        contentFrame.addView(view, FrameLayout.LayoutParams(-1, -1))
    }

    private fun refreshState() {
        executor.execute {
            try {
                val catalog = CatalogManager.loadVerifiedCatalog(applicationContext)
                compatibleApps = catalog.compatibleApps(hostArch)
                hiddenCount = catalog.incompatibleCount(hostArch)
                installedPackages = storeManager.detectInstalledPackages(hostArch)
                runOnUiThread {
                    if (inShell) {
                        storeController.updateState(
                            compatibleApps,
                            hiddenCount,
                            installedPackages,
                            busyMessage != null,
                        )
                        renderShell()
                    }
                }
            } catch (e: IOException) {
                Log.w(TAG, "Failed to load catalog: ${e.message}")
            } catch (e: SecurityException) {
                Log.w(TAG, "Catalog signature invalid: ${e.message}")
            } catch (e: JSONException) {
                Log.w(TAG, "Catalog JSON invalid: ${e.message}")
            }
        }
    }

    private fun runStoreOp(label: String, op: ((String) -> Unit) -> StoreOpResult) {
        if (busyMessage != null) return
        busyMessage = label
        if (inShell) renderShell()
        executor.execute {
            val result = op { line -> runOnUiThread { storeController.appendLog(line) } }
            installedPackages = storeManager.detectInstalledPackages(hostArch)
            runOnUiThread {
                busyMessage = null
                Toast.makeText(this, result.message, Toast.LENGTH_SHORT).show()
                if (inShell) {
                    storeController.updateState(compatibleApps, hiddenCount, installedPackages, busy = false)
                    renderShell()
                }
            }
        }
    }

    private fun pinShortcut(app: CatalogManager.CatalogApp) {
        val launchIntent = AppStoreManager.buildShortcutLaunchIntent(this, app.id)
        val pinned = ShortcutHelper.pinAppShortcut(this, "caracal-app-${app.id}", app.name, launchIntent)
        val msg = if (pinned) "Pinned ${app.name}" else "Shortcut pinning unsupported by launcher"
        Toast.makeText(this, msg, Toast.LENGTH_SHORT).show()
    }

    private fun resetEnvironment() {
        executor.execute {
            stopService(Intent(this, CaracalHostService::class.java))
            File(filesDir, "rootfs").deleteRecursively()
            File(filesDir, "rootfs.tar.gz").delete()
            installedPackages = emptySet()
            runOnUiThread {
                Toast.makeText(this, "Environment reset", Toast.LENGTH_SHORT).show()
                showSetup()
            }
        }
    }

    companion object {
        private const val TAG = "Caracal"
        const val GUEST_PATH = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
        private const val PAD_H = 24
        private const val NAV_PAD_V = 12
        private const val DIVIDER_PX = 2
    }
}

private const val NAV_TEXT_SP = 13f
private const val NAV_ITEM_PAD_V = 16

private fun populateNavRow(
    context: MainActivity,
    row: LinearLayout,
    activeTab: MainActivity.Tab,
    onSelect: (MainActivity.Tab) -> Unit,
) {
    row.removeAllViews()
    val tabs =
        listOf(
            MainActivity.Tab.APPS to "Apps",
            MainActivity.Tab.STORE to "Store",
            MainActivity.Tab.SETTINGS to "Settings",
        )
    for ((tab, label) in tabs) {
        val active = tab == activeTab
        val item =
            TextView(context).apply {
                text = label
                textSize = NAV_TEXT_SP
                gravity = Gravity.CENTER
                setTypeface(null, if (active) Typeface.BOLD else Typeface.NORMAL)
                setTextColor(
                    Color.parseColor(
                        if (active) CaracalUiTokens.COLOR_ACCENT else CaracalUiTokens.COLOR_TEXT_MUTED,
                    ),
                )
                setPadding(0, NAV_ITEM_PAD_V, 0, NAV_ITEM_PAD_V)
                setOnClickListener { onSelect(tab) }
            }
        row.addView(item, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
    }
}
