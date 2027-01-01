package dev.caracal.app

import android.content.Intent
import android.os.Bundle
import android.util.Log
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.annotation.StringRes
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Apps
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material.icons.rounded.Storefront
import androidx.compose.material3.Badge
import androidx.compose.material3.BadgedBox
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationDrawerItem
import androidx.compose.material3.NavigationDrawerItemDefaults
import androidx.compose.material3.NavigationRail
import androidx.compose.material3.NavigationRailDefaults
import androidx.compose.material3.NavigationRailItem
import androidx.compose.material3.PermanentDrawerSheet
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
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.caracal.backend.api.BackendCapabilities
import dev.caracal.backend.api.BackendTier
import dev.caracal.backend.tracebox.DebianMirrorSelection
import dev.caracal.backend.tracebox.RootfsProvisioner
import dev.caracal.backend.tracebox.RootfsSlotManager
import dev.caracal.backend.tracebox.RootfsSlotState
import dev.caracal.backend.tracebox.SubsystemMigrator
import dev.caracal.backend.tracebox.TraceboxBackend
import dev.caracal.protocol.CaracalHostNative
import java.io.File
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors

class MainActivity : ComponentActivity() {
    internal enum class Tab(@get:StringRes val labelRes: Int, val icon: ImageVector) {
        APPS(R.string.nav_apps, Icons.Rounded.Apps),
        STORE(R.string.nav_store, Icons.Rounded.Storefront),
        SETTINGS(R.string.nav_settings, Icons.Rounded.Settings),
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
    private var migrationStep by mutableStateOf("")
    private var compatibleApps by mutableStateOf<List<CatalogManager.CatalogApp>>(emptyList())
    private var hiddenCount by mutableIntStateOf(0)
    private var installedPackages by mutableStateOf<Set<String>>(emptySet())
    private var debianVersion by mutableStateOf("13")
    private var schemaVersion by mutableIntStateOf(SubsystemMigrator.CURRENT_SCHEMA_VERSION)
    private var compositorReady by mutableStateOf(false)
    private var dnsSummary by mutableStateOf("")
    private var landlockAbi by mutableIntStateOf(0)
    private var updateInfo by mutableStateOf<SystemUpdateInfo?>(null)
    private var isCheckingUpdates by mutableStateOf(false)
    private var activeOperation by mutableStateOf<ActiveAppOperation?>(null)
    private var dynamicColorEnabled by mutableStateOf(false)
    private var upscaleEnabled by mutableStateOf(false)
    private var selectedLanguage by mutableStateOf(AppLanguage.SYSTEM)
    private var selectedThemeMode by mutableStateOf(AppThemeMode.SYSTEM)
    private var mirrorSelection by mutableStateOf(DebianMirrorSelection.DEFAULT)
    private var appVersionName by mutableStateOf(DEFAULT_APP_VERSION)
    private var permissionsState by mutableStateOf(CapabilityPermissionsState())
    private var cameraBridgeEnabled by mutableStateOf(false)
    private var usbBridgeEnabled by mutableStateOf(false)
    private var guestNetworkEnabled by mutableStateOf(true)
    private var sudoPolicy by mutableStateOf(SudoPolicyState())
    private var sharedFolders by mutableStateOf<List<SharedFolderMount>>(emptyList())
    private var preferredBackend by mutableStateOf(BackendTier.TRACEBOX)
    private var backendCapabilities by mutableStateOf<List<BackendCapabilities>>(emptyList())
    private var gpuDriverPreference by mutableStateOf(GpuDriverPreference.AUTO)
    private var turnipDisabledByPolicy by mutableStateOf(false)
    private var mesaPackStatus by mutableStateOf(MesaPackStatus(false, "", false, false, 0L))
    private var lastBackupSummary by mutableStateOf("")
    private var displayLaunchPreference by mutableStateOf(DisplayLaunchPreference.AUTO)
    private var savedWindowBoundsCount by mutableIntStateOf(0)
    private var rootfsSlotState by mutableStateOf(RootfsSlotState())
    private var batteryUnrestricted by mutableStateOf(true)
    private var pendingRestoreApps by mutableStateOf<List<CatalogManager.CatalogApp>>(emptyList())
    private var pendingSnackbar by mutableStateOf<Pair<Long, String>?>(null)
    private var snackbarSeq = 0L
    private val storeLogLines = mutableStateListOf<String>()
    private val autostartLogLines = mutableStateListOf<String>()

    private val permissionLauncher =
        registerForActivityResult(ActivityResultContracts.RequestPermission()) {
            permissionsState = RuntimePermissionHelper.queryPermissions(applicationContext)
        }

    private val folderPickerLauncher =
        registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
            if (result.resultCode == RESULT_OK) {
                MainSubsystemActions.handlePickedSharedFolder(this, result.data, sharedFolders)?.let {
                    sharedFolders = it
                }
            }
        }

    private val mesaPackPickerLauncher =
        registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
            if (uri != null && activeOperation == null) {
                activeOperation =
                    ActiveAppOperation(
                        null,
                        getString(R.string.settings_mesa_installing),
                        getString(R.string.op_working),
                    )
                MainSubsystemActions.importMesaPackAsync(this, executor, uri) { result ->
                    activeOperation = null
                    val (status, msg) = SubsystemResultFormatters.formatMesaImportResult(this, result)
                    if (status != null) mesaPackStatus = status
                    enqueueSnackbar(msg)
                }
            }
        }

    private val exportBackupLauncher =
        registerForActivityResult(ActivityResultContracts.CreateDocument("application/gzip")) { uri ->
            if (uri != null && activeOperation == null) {
                activeOperation =
                    ActiveAppOperation(
                        null,
                        getString(R.string.settings_backup_exporting),
                        getString(R.string.op_working),
                    )
                val ids =
                    compatibleApps
                        .filter { AppStoreManager.isInstalled(it, installedPackages, hostArch) }
                        .map { it.id }
                MainSubsystemActions.exportWorkspaceAsync(
                    this,
                    executor,
                    uri,
                    hostArch.catalogArch,
                    schemaVersion,
                    ids,
                ) { res ->
                    activeOperation = null
                    val (ok, text) = SubsystemResultFormatters.formatBackupExportResult(this, res)
                    if (ok) lastBackupSummary = text
                    enqueueSnackbar(text)
                }
            }
        }

    private val restoreBackupLauncher =
        registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
            if (uri != null && activeOperation == null) {
                activeOperation =
                    ActiveAppOperation(
                        null,
                        getString(R.string.settings_backup_restoring),
                        getString(R.string.op_working),
                    )
                MainSubsystemActions.restoreWorkspaceAsync(this, executor, uri) { res ->
                    activeOperation = null
                    val (ok, text) = SubsystemResultFormatters.formatBackupRestoreResult(this, res)
                    if (ok) {
                        lastBackupSummary = text
                        val ids = res.getOrNull()?.manifest?.catalogAppIds.orEmpty()
                        pendingRestoreApps =
                            WorkspaceRestorePlanner.findMissingApps(
                                ids,
                                compatibleApps,
                                installedPackages,
                                hostArch,
                            )
                    }
                    enqueueSnackbar(text)
                }
            }
        }

    private val mirrorSettingsLauncher =
        registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
            mirrorSelection = CaracalPreferences.getMirrorSelection(applicationContext)
            val shouldRefresh =
                result.resultCode == RESULT_OK &&
                    result.data?.getBooleanExtra(MirrorSettingsActivity.EXTRA_REFRESH_APT, false) == true
            if (shouldRefresh && activeOperation == null) {
                runStoreOp(
                    label = getString(R.string.op_refreshing_apt),
                    buttonLabel = getString(R.string.op_working),
                ) { log ->
                    storeManager.updatePackages(log)
                }
            }
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        backend = TraceboxBackend(applicationContext)
        hostArch = HostArchitecture.detect()
        storeManager = AppStoreManager(applicationContext, backend)
        dynamicColorEnabled = CaracalPreferences.isDynamicColorEnabled(applicationContext)
        upscaleEnabled = CaracalPreferences.isUpscaleEnabled(applicationContext)
        selectedLanguage = AppLanguageManager.currentLanguage(applicationContext)
        selectedThemeMode = CaracalPreferences.getThemeMode(applicationContext)
        mirrorSelection = CaracalPreferences.getMirrorSelection(applicationContext)
        permissionsState = RuntimePermissionHelper.queryPermissions(applicationContext)
        cameraBridgeEnabled = CapabilityPreferences.isCameraBridgeEnabled(applicationContext)
        usbBridgeEnabled = CapabilityPreferences.isUsbBridgeEnabled(applicationContext)
        guestNetworkEnabled = CapabilityPreferences.isGuestNetworkEnabled(applicationContext)
        sudoPolicy = TerminalSudoPreferences.readPolicy(applicationContext)
        sharedFolders = CapabilityPreferences.getSharedFolders(applicationContext)
        preferredBackend = CapabilityPreferences.getPreferredBackendTier(applicationContext)
        gpuDriverPreference = BackendSelector.getGpuDriverPreference(applicationContext)
        turnipDisabledByPolicy = EnterprisePolicyManager.readPolicy(applicationContext).disableTurnip
        displayLaunchPreference = DisplayPreferenceStore.getGlobalPreference(applicationContext)
        savedWindowBoundsCount = WindowBoundsStore.count(applicationContext)
        batteryUnrestricted = SubsystemRepairHelper.isIgnoringBatteryOptimizations(applicationContext)
        appVersionName = readAppVersionName(this)
        migrationStep = getString(R.string.migrating_verifying)
        dnsSummary = getString(R.string.status_unknown)

        if (hasAutostartIntent(intent)) {
            screenMode = ScreenMode.AUTOSTART
            val autostartBatcher = UiLogBatcher.forMainLooper { lines -> autostartLogLines.addAll(lines) }
            runAutostartFlow(this, backend, executor, autostartBatcher) { line ->
                Log.i(TAG, line)
                autostartBatcher.enqueue(line)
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
            val darkTheme = resolveDarkTheme(selectedThemeMode, isSystemInDarkTheme())
            SyncSystemBars(this, darkTheme)
            CaracalExpressiveTheme(darkTheme = darkTheme, dynamicColor = dynamicColorEnabled) {
                MainContent()
            }
        }
    }

    override fun onResume() {
        super.onResume()
        ForegroundActivityTracker.set(this)
        selectedLanguage = AppLanguageManager.currentLanguage(applicationContext)
        selectedThemeMode = CaracalPreferences.getThemeMode(applicationContext)
        mirrorSelection = CaracalPreferences.getMirrorSelection(applicationContext)
        permissionsState = RuntimePermissionHelper.queryPermissions(applicationContext)
        displayLaunchPreference = DisplayPreferenceStore.getGlobalPreference(applicationContext)
        savedWindowBoundsCount = WindowBoundsStore.count(applicationContext)
        batteryUnrestricted = SubsystemRepairHelper.isIgnoringBatteryOptimizations(applicationContext)
        if (screenMode == ScreenMode.SHELL) refreshState()
    }

    override fun onDestroy() {
        executor.shutdownNow()
        super.onDestroy()
    }

    @Composable
    private fun MainContent() {
        val adaptiveState = rememberCaracalAdaptiveState()
        val snackbarHostState = remember { SnackbarHostState() }
        val snackbarEvent = pendingSnackbar
        LaunchedEffect(snackbarEvent) {
            if (snackbarEvent != null) {
                snackbarHostState.showSnackbar(snackbarEvent.second)
            }
        }

        val appActions =
            buildMainAppActions(
                activity = this,
                storeManager = storeManager,
                hostArch = hostArch,
                runOp = { label, appId, btn, op -> runStoreOp(label, appId, btn, op = op) },
                onPin = { app ->
                    executor.execute {
                        val msg = pinAppShortcut(this, app)
                        runOnUiThread { enqueueSnackbar(msg) }
                    }
                },
            )

        val installedAppCount =
            remember(compatibleApps, installedPackages, hostArch) {
                compatibleApps.count { AppStoreManager.isInstalled(it, installedPackages, hostArch) }
            }
        val hasUpdates = (updateInfo?.upgradableCount ?: 0) > 0

        when (screenMode) {
            ScreenMode.AUTOSTART -> AutostartLogScreen(logLines = autostartLogLines)
            ScreenMode.SETUP ->
                SetupScreen(
                    hostArch = hostArch,
                    state = setupState,
                    onInitialize = ::startSetupInitialization,
                    selectedMirrorLabel = mirrorPresetLabel(this, mirrorSelection.preset),
                    onConfigureMirror = {
                        mirrorSettingsLauncher.launch(MirrorSettingsActivity.createIntent(this))
                    },
                )
            ScreenMode.MIGRATING -> MigratingScreen(stepMessage = migrationStep)
            ScreenMode.SHELL ->
                AdaptiveShell(
                    adaptiveState = adaptiveState,
                    activeTab = activeTab,
                    installedAppCount = installedAppCount,
                    hasUpdates = hasUpdates,
                    appVersionName = appVersionName,
                    onSelectTab = { activeTab = it },
                    snackbarHostState = snackbarHostState,
                ) { contentModifier ->
                    when (activeTab) {
                        Tab.APPS ->
                            AppsScreen(
                                adaptiveState = adaptiveState,
                                hostArch = hostArch,
                                debianVersion = debianVersion,
                                compatibleApps = compatibleApps,
                                installedPackages = installedPackages,
                                activeOperation = activeOperation,
                                onRefresh = ::refreshState,
                                onOpenStore = { activeTab = Tab.STORE },
                                actions = appActions,
                                modifier = contentModifier,
                            )
                        Tab.STORE ->
                            StoreScreen(
                                adaptiveState = adaptiveState,
                                hostArch = hostArch,
                                compatibleApps = compatibleApps,
                                hiddenCount = hiddenCount,
                                installedPackages = installedPackages,
                                activeOperation = activeOperation,
                                logLines = storeLogLines,
                                actions = appActions,
                                modifier = contentModifier,
                            )
                        Tab.SETTINGS ->
                            SettingsScreen(
                                adaptiveState = adaptiveState,
                                state =
                                    SettingsUiState(
                                        hostArch = hostArch,
                                        debianVersion = debianVersion,
                                        schemaVersion = schemaVersion,
                                        compositorReady = compositorReady,
                                        dnsSummary = dnsSummary,
                                        landlockAbi = landlockAbi,
                                        updateInfo = updateInfo,
                                        isBusy = activeOperation != null,
                                        isCheckingUpdates = isCheckingUpdates,
                                        appVersionName = appVersionName,
                                        dynamicColorEnabled = dynamicColorEnabled,
                                        upscaleEnabled = upscaleEnabled,
                                        selectedLanguage = selectedLanguage,
                                        selectedThemeMode = selectedThemeMode,
                                        mirrorLabel = mirrorPresetLabel(this, mirrorSelection.preset),
                                        activeOperation = activeOperation,
                                        permissions = permissionsState,
                                        cameraBridgeEnabled = cameraBridgeEnabled,
                                        usbBridgeEnabled = usbBridgeEnabled,
                                        guestNetworkEnabled = guestNetworkEnabled,
                                        terminalSudoEnabled = sudoPolicy.enabled,
                                        terminalSudoConfirmNonApt = sudoPolicy.confirmNonApt,
                                        sharedFolders = sharedFolders,
                                        preferredBackend = preferredBackend,
                                        backendCapabilities = backendCapabilities,
                                        gpuDriverConfig =
                                            GpuDriverConfig(
                                                preference = gpuDriverPreference,
                                                disabledByPolicy = turnipDisabledByPolicy,
                                            ),
                                        mesaPackStatus = mesaPackStatus,
                                        lastBackupSummary = lastBackupSummary,
                                        displayLaunchPreference = displayLaunchPreference,
                                        savedWindowBoundsCount = savedWindowBoundsCount,
                                        rootfsSlotState = rootfsSlotState,
                                        batteryUnrestricted = batteryUnrestricted,
                                    ),
                                onCheckUpdates = ::checkSystemUpdates,
                                onUpgradePackages = ::upgradeSystemPackages,
                                onToggleDynamicColor = { enabled ->
                                    dynamicColorEnabled = enabled
                                    CaracalPreferences.setDynamicColorEnabled(applicationContext, enabled)
                                },
                                onToggleUpscale = { enabled ->
                                    upscaleEnabled = enabled
                                    CaracalPreferences.setUpscaleEnabled(applicationContext, enabled)
                                    try {
                                        CaracalHostNative.nativeSetUpscaleEnabled(enabled)
                                    } catch (_: UnsatisfiedLinkError) {
                                        // Native host library may not be loaded yet.
                                    }
                                },
                                onSelectLanguage = { language ->
                                    selectedLanguage = language
                                    AppLanguageManager.applyLanguage(this, language)
                                },
                                onSelectThemeMode = { mode ->
                                    selectedThemeMode = mode
                                    CaracalPreferences.setThemeMode(applicationContext, mode)
                                },
                                onOpenMirrors = {
                                    mirrorSettingsLauncher.launch(MirrorSettingsActivity.createIntent(this))
                                },
                                onOpenLicenses = { entryId -> openLicenses(this, entryId) },
                                onResetConfirmed = ::resetEnvironment,
                                onOpenDiagnostics = {
                                    startActivity(Intent(this, DiagnosticsActivity::class.java))
                                },
                                permissionsCallbacks =
                                    buildMainPermissionsCallbacks(
                                        activity = this,
                                        onRequestPermission = { perm -> permissionLauncher.launch(perm) },
                                        onCameraChanged = { cameraBridgeEnabled = it },
                                        onUsbChanged = { usbBridgeEnabled = it },
                                        onNetworkChanged = { guestNetworkEnabled = it },
                                        onSudoChanged = { sudoPolicy = sudoPolicy.copy(enabled = it) },
                                        onSudoConfirmChanged = {
                                            sudoPolicy = sudoPolicy.copy(confirmNonApt = it)
                                        },
                                    ),
                                onMountSharedFolder = {
                                    runCatching {
                                        folderPickerLauncher.launch(SafMountManager.createOpenTreeIntent())
                                    }
                                },
                                onToggleSharedFolderReadOnly = { uriStr, ro ->
                                    val updated = sharedFolders.map {
                                        if (it.uriString == uriStr) it.copy(readOnly = ro) else it
                                    }
                                    sharedFolders = updated
                                    CapabilityPreferences.saveSharedFolders(applicationContext, updated)
                                },
                                onRemoveSharedFolder = { uriStr ->
                                    val updated = sharedFolders.filterNot { it.uriString == uriStr }
                                    sharedFolders = updated
                                    CapabilityPreferences.saveSharedFolders(applicationContext, updated)
                                },
                                onSelectBackend = { tier ->
                                    preferredBackend = tier
                                    CapabilityPreferences.setPreferredBackendTier(applicationContext, tier)
                                },
                                onSelectGpuDriver = { pref ->
                                    gpuDriverPreference = pref
                                    BackendSelector.setGpuDriverPreference(applicationContext, pref)
                                },
                                subsystemCallbacks =
                                    buildMainSubsystemCallbacks(
                                        MainSubsystemCallbackHost(
                                            activity = this,
                                            executor = executor,
                                            hostArch = hostArch,
                                            mirrorSelection = mirrorSelection,
                                            isBusy = { activeOperation != null },
                                            onOperationChanged = { activeOperation = it },
                                            onMesaStatus = { mesaPackStatus = it },
                                            mesaPackBundled = mesaPackStatus.bundledAvailable,
                                            onImportMesaPack = {
                                                runCatching {
                                                    mesaPackPickerLauncher.launch(
                                                        MainSubsystemActions.GZIP_MIME_TYPES,
                                                    )
                                                }
                                            },
                                            onExportWorkspace = {
                                                runCatching {
                                                    exportBackupLauncher.launch(
                                                        MainSubsystemActions.EXPORT_BACKUP_FILE_NAME,
                                                    )
                                                }
                                            },
                                            onRestoreWorkspace = {
                                                runCatching {
                                                    restoreBackupLauncher.launch(
                                                        MainSubsystemActions.GZIP_MIME_TYPES,
                                                    )
                                                }
                                            },
                                            onDisplayPref = { displayLaunchPreference = it },
                                            onBoundsCleared = { savedWindowBoundsCount = 0 },
                                            onSlotStateChanged = {
                                                rootfsSlotState = it
                                                refreshState()
                                            },
                                            onMessage = enqueueSnackbar,
                                        ),
                                    ),
                                modifier = contentModifier,
                            )
                    }
                }
        }
        if (pendingRestoreApps.isNotEmpty()) {
            val targets = pendingRestoreApps
            RestoreAppsPromptDialog(
                apps = targets,
                onDismiss = { pendingRestoreApps = emptyList() },
                onConfirm = {
                    pendingRestoreApps = emptyList()
                    runStoreOp(getString(R.string.settings_backup_reinstalling)) { log ->
                        val out = WorkspaceRestorePlanner.reinstallApps(storeManager, targets, hostArch, log)
                        WorkspaceRestorePlanner.formatReinstallResult(this, out)
                    }
                },
            )
        }
    }

    private val enqueueSnackbar: (String) -> Unit = { message ->
        snackbarSeq += 1L
        pendingSnackbar = snackbarSeq to message
    }

    private fun startMigrationThenShell(rootfs: File) {
        screenMode = ScreenMode.MIGRATING
        migrationStep = getString(R.string.migrating_verifying)
        MainSubsystemActions.runMigrationAsync(
            activity = this,
            backend = backend,
            storeManager = storeManager,
            executor = executor,
            rootfs = rootfs,
            onStep = { migrationStep = it },
        ) { snap ->
            landlockAbi = snap.landlockAbi
            dnsSummary = snap.dnsSummary
            schemaVersion = snap.schemaVersion
            debianVersion = snap.debianVersion
            compositorReady = snap.compositorReady
            rootfsSlotState = snap.rootfsSlotState
            screenMode = ScreenMode.SHELL
            snap.status
                ?.takeIf { it.migrated }
                ?.let { status ->
                    snackbarSeq += 1L
                    pendingSnackbar =
                        snackbarSeq to localizedMigrationMessage(applicationContext, status.summary)
                }
            refreshState()
        }
    }

    private fun startSetupInitialization() {
        if (setupState.isRunning) return
        setupState = SetupUiState(true, PROGRESS_START, getString(R.string.setup_progress_prepare), null)
        runSetupAsync(
            this,
            executor,
            hostArch,
            mirrorSelection,
            onProgress = { p, m -> setupState = setupState.copy(progress = p, statusMessage = m) },
            onDone = { result ->
                result
                    .onSuccess {
                        setupState = SetupUiState(isRunning = false, progress = 1f)
                        activeTab = Tab.APPS
                        screenMode = ScreenMode.SHELL
                        refreshState()
                    }
                    .onFailure { err ->
                        val reason = err.message ?: getString(R.string.setup_err_unexpected)
                        setupState =
                            setupState.copy(
                                isRunning = false,
                                errorMessage = getString(R.string.setup_err_failed, reason),
                            )
                    }
            },
        )
    }

    private fun refreshState() {
        MainSubsystemActions.refreshStateAsync(this, backend, storeManager, hostArch, executor) { snap ->
            compatibleApps = snap.compatibleApps
            hiddenCount = snap.hiddenCount
            installedPackages = snap.installedPackages
            debianVersion = snap.debianVersion
            schemaVersion = snap.schemaVersion
            compositorReady = snap.compositorReady
            dnsSummary = snap.dnsSummary
            landlockAbi = snap.landlockAbi
            backendCapabilities = snap.backendCapabilities
            mesaPackStatus = snap.mesaPackStatus
            rootfsSlotState = snap.rootfsSlotState
        }
    }

    private fun runStoreOp(
        label: String,
        appId: String? = null,
        buttonLabel: String = getString(R.string.op_working),
        onComplete: ((StoreOpResult) -> Unit)? = null,
        op: ((String) -> Unit) -> StoreOpResult,
    ) {
        if (activeOperation != null) return
        activeOperation = ActiveAppOperation(appId = appId, message = label, buttonLabel = buttonLabel)
        MainStoreOps.runStoreOpAsync(
            this,
            executor,
            storeManager,
            hostArch,
            op,
            onLogBatch = { lines ->
                UiLogBatcher.appendBounded(storeLogLines, lines, MAX_LOG_LINES)
                UiLogBatcher.latestNonBlank(lines)?.let {
                    activeOperation = activeOperation?.copy(detail = it)
                }
            },
        ) { snap ->
            activeOperation = null
            installedPackages = snap.installed
            debianVersion = snap.debianVersion
            schemaVersion = snap.schemaVersion
            onComplete?.invoke(snap.result)
            enqueueSnackbar(snap.result.message)
        }
    }

    private fun checkSystemUpdates() {
        if (activeOperation != null || isCheckingUpdates) return
        isCheckingUpdates = true
        MainStoreOps.runCheckUpdatesAsync(
            this,
            executor,
            storeManager,
            onLogBatch = { lines -> UiLogBatcher.appendBounded(storeLogLines, lines, MAX_LOG_LINES) },
        ) { info ->
            isCheckingUpdates = false
            updateInfo = info
            enqueueSnackbar(info.summary)
        }
    }

    private fun upgradeSystemPackages() {
        if (activeOperation != null || isCheckingUpdates) return
        val done = SystemUpdateInfo(0, emptyList(), getString(R.string.msg_all_up_to_date))
        runStoreOp(
            getString(R.string.op_updating_sys),
            buttonLabel = getString(R.string.op_updating),
            onComplete = { result -> if (result.success) updateInfo = done },
        ) { log ->
            storeManager.upgradeSystemPackages(log)
        }
    }

    private fun resetEnvironment() {
        MainStoreOps.runResetEnvAsync(this, executor) {
            installedPackages = emptySet()
            updateInfo = null
            rootfsSlotState = RootfsSlotState()
            storeLogLines.clear()
            setupState = SetupUiState()
            screenMode = ScreenMode.SETUP
            enqueueSnackbar(getString(R.string.msg_env_reset))
        }
    }

    companion object {
        private const val TAG = "Caracal"
        const val GUEST_PATH =
            "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:/usr/local/games:/usr/games"
        private const val MAX_LOG_LINES = 80
        private const val DEFAULT_APP_VERSION = "0.5.0"
    }
}

private const val PROGRESS_START = 0.05f
private const val PROGRESS_DOWNLOAD_END = 0.70f
private const val PROGRESS_DOWNLOAD_SPAN = 0.65f
private const val PROGRESS_EXTRACT = 0.82f
private const val PROGRESS_OVERLAY = 0.92f
private const val PROGRESS_MIGRATE = 0.97f

private fun runSetupAsync(
    activity: ComponentActivity,
    executor: ExecutorService,
    hostArch: HostArchitecture,
    mirrorSelection: DebianMirrorSelection,
    onProgress: (Float, String) -> Unit,
    onDone: (Result<Unit>) -> Unit,
) {
    val coalescer = UiProgressCoalescer.forMainLooper<Pair<Float, String>> { (p, m) -> onProgress(p, m) }
    executor.execute {
        val result =
            executeSetupPipeline(activity, hostArch, mirrorSelection) { p, m ->
                coalescer.submit(p to m)
            }
        coalescer.flushNow()
        activity.runOnUiThread { onDone(result) }
    }
}

private fun readAppVersionName(activity: ComponentActivity): String = runCatching {
    activity.packageManager.getPackageInfo(activity.packageName, 0).versionName
}
    .getOrNull()
    .orEmpty()
    .ifEmpty { "0.5.0" }

private fun openLicenses(activity: ComponentActivity, entryId: String?) {
    val intent = Intent(activity, LicensesActivity::class.java)
    if (entryId != null) {
        intent.putExtra(LicensesActivity.EXTRA_INITIAL_ENTRY_ID, entryId)
    }
    activity.startActivity(intent)
}

private fun runAutostartFlow(
    activity: ComponentActivity,
    backend: TraceboxBackend,
    executor: ExecutorService,
    logBatcher: UiLogBatcher,
    appendLog: (String) -> Unit,
) {
    val caps = backend.probeCapabilities()
    appendLog(
        "probe: available=${caps.available} abi=${caps.abi} " +
            "pageSize=${caps.pageSizeBytes} landlockAbi=${caps.landlockAbi} note=${caps.note}",
    )
    logBatcher.flushNow()
    dispatchAutostartIntent(
        activity = activity,
        backend = backend,
        executor = executor,
        appendLog = appendLog,
        runInPty = { cmd -> runGuestPtyCommand(activity, backend, cmd, appendLog) },
    )
}

private fun executeSetupPipeline(
    activity: ComponentActivity,
    hostArch: HostArchitecture,
    mirrorSelection: DebianMirrorSelection,
    onProgress: (Float, String) -> Unit,
): Result<Unit> = runCatching {
    val tar = File(activity.filesDir, "rootfs.tar.gz")
    if (!tar.isFile) {
        RootfsProvisioner.downloadFromSignedManifest(
            activity.applicationContext,
            tar,
            hostArch.debianArch,
            mirrorSelection,
        ) { done, total ->
            val frac =
                if (total > 0L) {
                    PROGRESS_START + (done.toFloat() / total.toFloat()) * PROGRESS_DOWNLOAD_SPAN
                } else {
                    PROGRESS_START
                }
            onProgress(
                frac.coerceIn(PROGRESS_START, PROGRESS_DOWNLOAD_END),
                activity.getString(
                    R.string.setup_progress_download,
                    formatBytesMb(done),
                    formatBytesMb(total),
                ),
            )
        }
    }
    val pkgInfo = runCatching { activity.packageManager.getPackageInfo(activity.packageName, 0) }.getOrNull()
    RootfsSlotManager.stageAndActivateSlot(
        context = activity.applicationContext,
        filesDir = activity.filesDir,
        slotId = RootfsSlotManager.DEFAULT_SLOT_ID,
        tarGzFile = tar,
        mirrorSelection = mirrorSelection,
        apkVersionCode = pkgInfo?.longVersionCode ?: 1L,
        apkVersionName = pkgInfo?.versionName.orEmpty().ifEmpty { "0.5.0" },
        onStep = { step ->
            when (step) {
                "extract" -> onProgress(PROGRESS_EXTRACT, activity.getString(R.string.setup_progress_extract))
                "overlay" -> onProgress(PROGRESS_OVERLAY, activity.getString(R.string.setup_progress_overlay))
                "migrate" -> onProgress(PROGRESS_MIGRATE, activity.getString(R.string.setup_progress_migrate))
            }
        },
    )
    if (BundledMesaPackInstaller.isBundled(activity.applicationContext, hostArch)) {
        onProgress(PROGRESS_MIGRATE, activity.getString(R.string.settings_mesa_installing))
        BundledMesaPackInstaller.syncIfApplicable(
            activity.applicationContext,
            File(activity.filesDir, "rootfs"),
            hostArch,
        )
    }
    onProgress(1f, activity.getString(R.string.setup_progress_done))
}

private fun pinAppShortcut(activity: ComponentActivity, app: CatalogManager.CatalogApp): String {
    val launchIntent = AppStoreManager.buildShortcutLaunchIntent(activity, app.id)
    val icon = LinuxAppIconResolver.loadAdaptiveIcon(File(activity.filesDir, "rootfs"), app)
    val pinned =
        ShortcutHelper.pinAppShortcut(
            context = activity,
            shortcutId = "caracal-app-${app.id}",
            label = app.name,
            launchIntent = launchIntent,
            icon = icon,
        )
    return if (pinned) {
        activity.getString(R.string.msg_shortcut_added, app.name)
    } else {
        activity.getString(R.string.msg_shortcut_unsupported)
    }
}

@Composable
internal fun AdaptiveShell(
    adaptiveState: CaracalAdaptiveState,
    activeTab: MainActivity.Tab,
    installedAppCount: Int,
    hasUpdates: Boolean,
    appVersionName: String,
    onSelectTab: (MainActivity.Tab) -> Unit,
    snackbarHostState: SnackbarHostState,
    content: @Composable (Modifier) -> Unit,
) {
    when {
        adaptiveState.usePermanentDrawer ->
            Row(modifier = Modifier.fillMaxSize()) {
                CaracalPermanentDrawer(
                    activeTab = activeTab,
                    installedAppCount = installedAppCount,
                    hasUpdates = hasUpdates,
                    appVersionName = appVersionName,
                    onSelectTab = onSelectTab,
                )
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
        adaptiveState.widthClass != AdaptiveWidthClass.COMPACT ->
            Row(modifier = Modifier.fillMaxSize()) {
                NavigationRail(
                    containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
                    windowInsets = NavigationRailDefaults.windowInsets,
                    header = {
                        Surface(
                            modifier = Modifier.padding(vertical = 12.dp),
                            shape = RoundedCornerShape(14.dp),
                            color = MaterialTheme.colorScheme.surfaceContainerHigh,
                        ) {
                            CaracalBrandIcon(modifier = Modifier.padding(6.dp).size(32.dp))
                        }
                    },
                ) {
                    MainActivity.Tab.entries.forEach { tab ->
                        NavigationRailItem(
                            selected = tab == activeTab,
                            onClick = { onSelectTab(tab) },
                            icon = {
                                TabIconWithBadge(
                                    tab = tab,
                                    hasUpdates = hasUpdates,
                                )
                            },
                            label = {
                                Text(
                                    text = stringResource(tab.labelRes),
                                    maxLines = 1,
                                    softWrap = false,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            },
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
        else ->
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
                                icon = {
                                    TabIconWithBadge(
                                        tab = tab,
                                        hasUpdates = hasUpdates,
                                    )
                                },
                                label = {
                                    Text(
                                        text = stringResource(tab.labelRes),
                                        maxLines = 1,
                                        softWrap = false,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                },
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

@Composable
private fun CaracalPermanentDrawer(
    activeTab: MainActivity.Tab,
    installedAppCount: Int,
    hasUpdates: Boolean,
    appVersionName: String,
    onSelectTab: (MainActivity.Tab) -> Unit,
) {
    PermanentDrawerSheet(
        modifier = Modifier.width(248.dp).fillMaxHeight(),
        drawerContainerColor = MaterialTheme.colorScheme.surfaceContainerLow,
    ) {
        Column(
            modifier = Modifier.fillMaxSize().safeDrawingPadding().padding(horizontal = 12.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Row(
                modifier = Modifier.padding(horizontal = 8.dp, vertical = 16.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Surface(
                    shape = RoundedCornerShape(14.dp),
                    color = MaterialTheme.colorScheme.surfaceContainerHigh,
                ) {
                    CaracalBrandIcon(modifier = Modifier.padding(6.dp).size(36.dp))
                }
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = stringResource(R.string.app_name),
                        style = MaterialTheme.typography.titleMedium,
                        color = MaterialTheme.colorScheme.onSurface,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        text = stringResource(R.string.drawer_subtitle),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }

            Column(
                modifier = Modifier.weight(1f).verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                MainActivity.Tab.entries.forEach { tab ->
                    NavigationDrawerItem(
                        label = {
                            Text(
                                text = stringResource(tab.labelRes),
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        },
                        selected = tab == activeTab,
                        onClick = { onSelectTab(tab) },
                        icon = { Icon(imageVector = tab.icon, contentDescription = null) },
                        badge = {
                            when {
                                tab == MainActivity.Tab.APPS && installedAppCount > 0 ->
                                    Text(
                                        text = installedAppCount.toString(),
                                        style = MaterialTheme.typography.labelMedium,
                                    )
                                tab == MainActivity.Tab.SETTINGS && hasUpdates -> Badge()
                            }
                        },
                        modifier = Modifier.padding(NavigationDrawerItemDefaults.ItemPadding),
                    )
                }
            }

            HorizontalDivider(
                color = MaterialTheme.colorScheme.outlineVariant,
                modifier = Modifier.padding(horizontal = 8.dp),
            )
            Text(
                text = stringResource(R.string.version_label, appVersionName),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(horizontal = 12.dp, vertical = 12.dp),
            )
        }
    }
}

@Composable
private fun TabIconWithBadge(
    tab: MainActivity.Tab,
    hasUpdates: Boolean,
) {
    val label = stringResource(tab.labelRes)
    if (tab == MainActivity.Tab.SETTINGS && hasUpdates) {
        BadgedBox(badge = { Badge() }) {
            Icon(imageVector = tab.icon, contentDescription = label)
        }
    } else {
        Icon(imageVector = tab.icon, contentDescription = label)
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
                text = stringResource(R.string.autostart_log_title),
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
