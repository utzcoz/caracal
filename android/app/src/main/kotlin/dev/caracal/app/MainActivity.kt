package dev.caracal.app

import android.content.Intent
import android.os.Bundle
import android.util.Log
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Apps
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material.icons.rounded.Storefront
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationRail
import androidx.compose.material3.NavigationRailDefaults
import androidx.compose.material3.NavigationRailItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import dev.caracal.backend.tracebox.HostDnsResolver
import dev.caracal.backend.tracebox.RootfsProvisioner
import dev.caracal.backend.tracebox.SubsystemMigrator
import dev.caracal.backend.tracebox.TraceboxBackend
import java.io.File
import java.io.IOException
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import org.json.JSONException

class MainActivity : ComponentActivity() {
    internal enum class Tab(val label: String, val icon: ImageVector) {
        APPS("Apps", Icons.Rounded.Apps),
        STORE("Store", Icons.Rounded.Storefront),
        SETTINGS("Settings", Icons.Rounded.Settings),
    }

    private enum class ScreenMode {
        SETUP,
        MIGRATING,
        SHELL,
        AUTOSTART,
    }

    private val executor = Executors.newSingleThreadExecutor()
    private lateinit var backend: TraceboxBackend
    private lateinit var hostArch: HostArchitecture
    private lateinit var storeManager: AppStoreManager

    private var screenMode by mutableStateOf(ScreenMode.SETUP)
    private var activeTab by mutableStateOf(Tab.APPS)
    private var setupState by mutableStateOf(SetupUiState())
    private var migrationStep by mutableStateOf("Checking Linux subsystem...")
    private var compatibleApps by mutableStateOf<List<CatalogManager.CatalogApp>>(emptyList())
    private var hiddenCount by mutableIntStateOf(0)
    private var installedPackages by mutableStateOf<Set<String>>(emptySet())
    private var debianVersion by mutableStateOf("13")
    private var schemaVersion by mutableIntStateOf(SubsystemMigrator.CURRENT_SCHEMA_VERSION)
    private var compositorReady by mutableStateOf(false)
    private var dnsSummary by mutableStateOf("Unknown")
    private var landlockAbi by mutableIntStateOf(0)
    private var updateInfo by mutableStateOf<SystemUpdateInfo?>(null)
    private var isCheckingUpdates by mutableStateOf(false)
    private var busyMessage by mutableStateOf<String?>(null)
    private var pendingSnackbar by mutableStateOf<Pair<Long, String>?>(null)
    private var snackbarSeq = 0L
    private val storeLogLines = mutableStateListOf<String>()
    private val autostartLogLines = mutableStateListOf<String>()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        backend = TraceboxBackend(applicationContext)
        hostArch = HostArchitecture.detect()
        storeManager = AppStoreManager(applicationContext, backend)

        if (hasAutostartIntent(intent)) {
            screenMode = ScreenMode.AUTOSTART
            runAutostartFlow(this, backend, executor) { line ->
                Log.i(TAG, line)
                runOnUiThread { autostartLogLines.add(line) }
            }
        } else {
            val rootfs = File(filesDir, "rootfs")
            if (storeManager.isRootfsReady() && RootfsProvisioner.isGuestRuntimePresent(rootfs)) {
                startMigrationThenShell(rootfs)
            } else {
                screenMode = ScreenMode.SETUP
            }
        }

        setContent {
            CaracalExpressiveTheme {
                MainContent()
            }
        }
    }

    override fun onResume() {
        super.onResume()
        if (screenMode == ScreenMode.SHELL) refreshState()
    }

    override fun onDestroy() {
        executor.shutdownNow()
        super.onDestroy()
    }

    @Composable
    private fun MainContent() {
        val snackbarHostState = remember { SnackbarHostState() }
        val snackbarEvent = pendingSnackbar
        LaunchedEffect(snackbarEvent) {
            if (snackbarEvent != null) {
                snackbarHostState.showSnackbar(snackbarEvent.second)
            }
        }

        when (screenMode) {
            ScreenMode.AUTOSTART -> AutostartLogScreen(logLines = autostartLogLines)
            ScreenMode.SETUP ->
                SetupScreen(
                    hostArch = hostArch,
                    state = setupState,
                    onInitialize = ::startSetupInitialization,
                )
            ScreenMode.MIGRATING -> MigratingScreen(stepMessage = migrationStep)
            ScreenMode.SHELL ->
                AdaptiveShell(
                    activeTab = activeTab,
                    onSelectTab = { activeTab = it },
                    snackbarHostState = snackbarHostState,
                ) { contentModifier ->
                    when (activeTab) {
                        Tab.APPS ->
                            AppsScreen(
                                hostArch = hostArch,
                                debianVersion = debianVersion,
                                compatibleApps = compatibleApps,
                                installedPackages = installedPackages,
                                busyMessage = busyMessage,
                                onRefresh = ::refreshState,
                                onOpenStore = { activeTab = Tab.STORE },
                                onInstall = { app ->
                                    runStoreOp("Installing ${app.name}...") { log ->
                                        storeManager.installApp(app, hostArch, log)
                                    }
                                },
                                onUninstall = { app ->
                                    runStoreOp("Uninstalling ${app.name}...") { log ->
                                        storeManager.uninstallApp(app, hostArch, log)
                                    }
                                },
                                onLaunch = { app ->
                                    runStoreOp("Launching ${app.name}...") { log ->
                                        storeManager.launchApp(app, hostArch, log)
                                    }
                                },
                                onPin = { app ->
                                    snackbarSeq += 1L
                                    pendingSnackbar = snackbarSeq to pinAppShortcut(this, app)
                                },
                                modifier = contentModifier,
                            )
                        Tab.STORE ->
                            StoreScreen(
                                hostArch = hostArch,
                                compatibleApps = compatibleApps,
                                hiddenCount = hiddenCount,
                                installedPackages = installedPackages,
                                busyMessage = busyMessage,
                                logLines = storeLogLines,
                                onInstall = { app ->
                                    runStoreOp("Installing ${app.name}...") { log ->
                                        storeManager.installApp(app, hostArch, log)
                                    }
                                },
                                onUninstall = { app ->
                                    runStoreOp("Uninstalling ${app.name}...") { log ->
                                        storeManager.uninstallApp(app, hostArch, log)
                                    }
                                },
                                onLaunch = { app ->
                                    runStoreOp("Launching ${app.name}...") { log ->
                                        storeManager.launchApp(app, hostArch, log)
                                    }
                                },
                                onPin = { app ->
                                    snackbarSeq += 1L
                                    pendingSnackbar = snackbarSeq to pinAppShortcut(this, app)
                                },
                                modifier = contentModifier,
                            )
                        Tab.SETTINGS ->
                            SettingsScreen(
                                state =
                                    SettingsUiState(
                                        hostArch = hostArch,
                                        debianVersion = debianVersion,
                                        schemaVersion = schemaVersion,
                                        compositorReady = compositorReady,
                                        dnsSummary = dnsSummary,
                                        landlockAbi = landlockAbi,
                                        updateInfo = updateInfo,
                                        isBusy = busyMessage != null,
                                        isCheckingUpdates = isCheckingUpdates,
                                    ),
                                onCheckUpdates = ::checkSystemUpdates,
                                onUpgradePackages = ::upgradeSystemPackages,
                                onResetConfirmed = ::resetEnvironment,
                                onOpenDiagnostics = {
                                    startActivity(Intent(this, DiagnosticsActivity::class.java))
                                },
                                modifier = contentModifier,
                            )
                    }
                }
        }
    }

    private fun startMigrationThenShell(rootfs: File) {
        screenMode = ScreenMode.MIGRATING
        migrationStep = "Verifying Linux subsystem..."
        executor.execute {
            val pkgInfo = runCatching { packageManager.getPackageInfo(packageName, 0) }.getOrNull()
            val versionCode = pkgInfo?.longVersionCode ?: 1L
            val versionName = pkgInfo?.versionName.orEmpty().ifEmpty { "0.5.0" }
            val status = runCatching {
                SubsystemMigrator.migrateIfNeeded(
                    context = applicationContext,
                    rootfsDir = rootfs,
                    apkVersionCode = versionCode,
                    apkVersionName = versionName,
                    onStep = { step -> runOnUiThread { migrationStep = step } },
                )
            }
                .onFailure { err -> Log.w(TAG, "Subsystem migration error: ${err.message}") }
                .getOrNull()
            val caps = backend.probeCapabilities()
            val dns = runCatching {
                HostDnsResolver.activeDnsSummary(applicationContext)
            }
                .getOrDefault("Unavailable")
            runOnUiThread {
                landlockAbi = caps.landlockAbi
                dnsSummary = dns
                schemaVersion = status?.schemaVersion ?: storeManager.readSchemaVersion()
                debianVersion = storeManager.readDebianVersion()
                compositorReady = RootfsProvisioner.isGuestRuntimePresent(rootfs)
                screenMode = ScreenMode.SHELL
                if (status != null && status.migrated) {
                    snackbarSeq += 1L
                    pendingSnackbar = snackbarSeq to status.summary
                }
                refreshState()
            }
        }
    }

    private fun startSetupInitialization() {
        if (setupState.isRunning) return
        setupState =
            SetupUiState(
                isRunning = true,
                progress = PROGRESS_START,
                statusMessage = "Starting download...",
                errorMessage = null,
            )
        executor.execute {
            val result =
                executeSetupPipeline(
                    activity = this,
                    hostArch = hostArch,
                    onProgress = { progress, message ->
                        runOnUiThread {
                            setupState = setupState.copy(progress = progress, statusMessage = message)
                        }
                    },
                )
            runOnUiThread {
                result
                    .onSuccess {
                        setupState = SetupUiState(isRunning = false, progress = 1f)
                        activeTab = Tab.APPS
                        screenMode = ScreenMode.SHELL
                        refreshState()
                    }
                    .onFailure { err ->
                        setupState =
                            setupState.copy(
                                isRunning = false,
                                errorMessage = "Initialization failed: ${err.message ?: "unknown error"}",
                            )
                    }
            }
        }
    }

    private fun refreshState() {
        executor.execute {
            val rootfs = File(filesDir, "rootfs")
            val deb = storeManager.readDebianVersion()
            val schema = storeManager.readSchemaVersion()
            val compReady = RootfsProvisioner.isGuestRuntimePresent(rootfs)
            val dns = runCatching {
                HostDnsResolver.activeDnsSummary(applicationContext)
            }
                .getOrDefault("Unavailable")
            val caps = backend.probeCapabilities()
            try {
                val catalog = CatalogManager.loadVerifiedCatalog(applicationContext)
                val apps = catalog.compatibleApps(hostArch)
                val hidden = catalog.incompatibleCount(hostArch)
                val installed = storeManager.detectInstalledPackages(hostArch)
                runOnUiThread {
                    compatibleApps = apps
                    hiddenCount = hidden
                    installedPackages = installed
                    debianVersion = deb
                    schemaVersion = schema
                    compositorReady = compReady
                    dnsSummary = dns
                    landlockAbi = caps.landlockAbi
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

    private fun runStoreOp(
        label: String,
        onComplete: ((StoreOpResult) -> Unit)? = null,
        op: ((String) -> Unit) -> StoreOpResult,
    ) {
        if (busyMessage != null) return
        busyMessage = label
        executor.execute {
            val result = op { line ->
                runOnUiThread {
                    storeLogLines.add(line)
                    if (storeLogLines.size > MAX_LOG_LINES) storeLogLines.removeAt(0)
                }
            }
            val installed = storeManager.detectInstalledPackages(hostArch)
            val deb = storeManager.readDebianVersion()
            val schema = storeManager.readSchemaVersion()
            runOnUiThread {
                busyMessage = null
                installedPackages = installed
                debianVersion = deb
                schemaVersion = schema
                onComplete?.invoke(result)
                snackbarSeq += 1L
                pendingSnackbar = snackbarSeq to result.message
            }
        }
    }

    private fun checkSystemUpdates() {
        if (busyMessage != null || isCheckingUpdates) return
        isCheckingUpdates = true
        executor.execute {
            val info = storeManager.checkSystemUpdates { line ->
                runOnUiThread {
                    storeLogLines.add(line)
                    if (storeLogLines.size > MAX_LOG_LINES) storeLogLines.removeAt(0)
                }
            }
            runOnUiThread {
                isCheckingUpdates = false
                updateInfo = info
                snackbarSeq += 1L
                pendingSnackbar = snackbarSeq to info.summary
            }
        }
    }

    private fun upgradeSystemPackages() {
        if (busyMessage != null || isCheckingUpdates) return
        runStoreOp(
            label = "Upgrading system packages...",
            onComplete = { result ->
                if (result.success) {
                    updateInfo =
                        SystemUpdateInfo(
                            upgradableCount = 0,
                            packageNames = emptyList(),
                            summary = "All Debian packages are up to date.",
                        )
                }
            },
        ) { log ->
            storeManager.upgradeSystemPackages(log)
        }
    }

    private fun resetEnvironment() {
        executor.execute {
            stopService(Intent(this, CaracalHostService::class.java))
            File(filesDir, "rootfs").deleteRecursively()
            File(filesDir, "rootfs.tar.gz").delete()
            runOnUiThread {
                installedPackages = emptySet()
                updateInfo = null
                storeLogLines.clear()
                setupState = SetupUiState()
                screenMode = ScreenMode.SETUP
                snackbarSeq += 1L
                pendingSnackbar = snackbarSeq to "Environment reset"
            }
        }
    }

    companion object {
        private const val TAG = "Caracal"
        const val GUEST_PATH = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
        private const val MAX_LOG_LINES = 80
    }
}

private const val PROGRESS_START = 0.05f
private const val PROGRESS_DOWNLOAD_END = 0.70f
private const val PROGRESS_DOWNLOAD_SPAN = 0.65f
private const val PROGRESS_EXTRACT = 0.82f
private const val PROGRESS_OVERLAY = 0.92f
private const val PROGRESS_MIGRATE = 0.97f

private fun runAutostartFlow(
    activity: ComponentActivity,
    backend: TraceboxBackend,
    executor: ExecutorService,
    appendLog: (String) -> Unit,
) {
    val caps = backend.probeCapabilities()
    appendLog(
        "probe: available=${caps.available} abi=${caps.abi} " +
            "pageSize=${caps.pageSizeBytes} landlockAbi=${caps.landlockAbi} note=${caps.note}",
    )
    dispatchAutostartIntent(activity, backend, executor, appendLog) { cmd ->
        runGuestPtyCommand(activity, backend, cmd, appendLog)
    }
}

private fun executeSetupPipeline(
    activity: ComponentActivity,
    hostArch: HostArchitecture,
    onProgress: (Float, String) -> Unit,
): Result<Unit> = runCatching {
    val tar = File(activity.filesDir, "rootfs.tar.gz")
    val rootfs = File(activity.filesDir, "rootfs")
    if (!tar.isFile) {
        RootfsProvisioner.downloadPinnedRootfs(tar, hostArch.debianArch) { done, total ->
            val frac =
                if (total > 0L) {
                    PROGRESS_START + (done.toFloat() / total.toFloat()) * PROGRESS_DOWNLOAD_SPAN
                } else {
                    PROGRESS_START
                }
            onProgress(
                frac.coerceIn(PROGRESS_START, PROGRESS_DOWNLOAD_END),
                "Downloading Debian 13... ${formatBytesMb(done)} / ${formatBytesMb(total)}",
            )
        }
    }
    onProgress(PROGRESS_EXTRACT, "Verifying SHA-256 & extracting rootfs...")
    RootfsProvisioner.extractTarGz(tar, rootfs)
    onProgress(PROGRESS_OVERLAY, "Installing runtime overlay & Wayland compositor...")
    RootfsProvisioner.applyGuestOverlay(activity.applicationContext, rootfs)
    onProgress(PROGRESS_MIGRATE, "Finalizing subsystem layout...")
    val pkgInfo = runCatching { activity.packageManager.getPackageInfo(activity.packageName, 0) }.getOrNull()
    SubsystemMigrator.migrateIfNeeded(
        context = activity.applicationContext,
        rootfsDir = rootfs,
        apkVersionCode = pkgInfo?.longVersionCode ?: 1L,
        apkVersionName = pkgInfo?.versionName.orEmpty().ifEmpty { "0.5.0" },
    )
    onProgress(1f, "Linux environment ready!")
}

private fun pinAppShortcut(activity: ComponentActivity, app: CatalogManager.CatalogApp): String {
    val launchIntent = AppStoreManager.buildShortcutLaunchIntent(activity, app.id)
    val pinned = ShortcutHelper.pinAppShortcut(activity, "caracal-app-${app.id}", app.name, launchIntent)
    return if (pinned) "Pinned ${app.name}" else "Shortcut pinning unsupported by launcher"
}

@Composable
private fun AdaptiveShell(
    activeTab: MainActivity.Tab,
    onSelectTab: (MainActivity.Tab) -> Unit,
    snackbarHostState: SnackbarHostState,
    content: @Composable (Modifier) -> Unit,
) {
    BoxWithConstraints(modifier = Modifier.fillMaxSize()) {
        val useRail = maxWidth >= 600.dp
        if (useRail) {
            Row(modifier = Modifier.fillMaxSize()) {
                NavigationRail(
                    containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
                    windowInsets = NavigationRailDefaults.windowInsets,
                ) {
                    MainActivity.Tab.entries.forEach { tab ->
                        NavigationRailItem(
                            selected = tab == activeTab,
                            onClick = { onSelectTab(tab) },
                            icon = { Icon(imageVector = tab.icon, contentDescription = tab.label) },
                            label = { Text(text = tab.label) },
                        )
                    }
                }
                Scaffold(
                    modifier = Modifier.weight(1f),
                    containerColor = MaterialTheme.colorScheme.background,
                    contentWindowInsets = WindowInsets.safeDrawing,
                    snackbarHost = { SnackbarHost(hostState = snackbarHostState) },
                ) { innerPadding ->
                    Box(
                        modifier =
                            Modifier.fillMaxSize().padding(innerPadding).consumeWindowInsets(innerPadding),
                    ) {
                        content(Modifier.fillMaxSize())
                    }
                }
            }
        } else {
            Scaffold(
                containerColor = MaterialTheme.colorScheme.background,
                contentWindowInsets = WindowInsets.safeDrawing,
                snackbarHost = { SnackbarHost(hostState = snackbarHostState) },
                bottomBar = {
                    NavigationBar(containerColor = MaterialTheme.colorScheme.surfaceContainerLow) {
                        MainActivity.Tab.entries.forEach { tab ->
                            NavigationBarItem(
                                selected = tab == activeTab,
                                onClick = { onSelectTab(tab) },
                                icon = { Icon(imageVector = tab.icon, contentDescription = tab.label) },
                                label = { Text(text = tab.label) },
                            )
                        }
                    }
                },
            ) { innerPadding ->
                Box(
                    modifier = Modifier.fillMaxSize().padding(innerPadding).consumeWindowInsets(innerPadding),
                ) {
                    content(Modifier.fillMaxSize())
                }
            }
        }
    }
}

@Composable
private fun AutostartLogScreen(logLines: List<String>) {
    Surface(
        modifier = Modifier.fillMaxSize(),
        color = MaterialTheme.colorScheme.background,
    ) {
        Column(
            modifier = Modifier.fillMaxSize().safeDrawingPadding().padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = "Caracal Autostart",
                style = MaterialTheme.typography.titleLarge,
                color = MaterialTheme.colorScheme.onBackground,
            )
            Surface(
                modifier = Modifier.fillMaxWidth().weight(1f),
                shape = RoundedCornerShape(16.dp),
                color = MaterialTheme.colorScheme.surfaceContainerLowest,
            ) {
                SelectionContainer {
                    Text(
                        text = logLines.joinToString("\n"),
                        style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.verticalScroll(rememberScrollState()).padding(14.dp),
                    )
                }
            }
        }
    }
}
