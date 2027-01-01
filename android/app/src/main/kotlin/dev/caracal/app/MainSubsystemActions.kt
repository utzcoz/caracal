package dev.caracal.app

import android.content.Intent
import android.net.Uri
import android.util.Log
import androidx.activity.ComponentActivity
import dev.caracal.backend.api.BackendCapabilities
import dev.caracal.backend.api.ExecResult
import dev.caracal.backend.api.SpawnSpec
import dev.caracal.backend.shizuku.ShizukuBackend
import dev.caracal.backend.tracebox.DebianMirrorSelection
import dev.caracal.backend.tracebox.HostDnsResolver
import dev.caracal.backend.tracebox.RootfsProvisioner
import dev.caracal.backend.tracebox.RootfsSlotManager
import dev.caracal.backend.tracebox.RootfsSlotState
import dev.caracal.backend.tracebox.SubsystemMigrator
import dev.caracal.backend.tracebox.TraceboxBackend
import dev.caracal.protocol.CaracalProto
import java.io.File
import java.io.IOException
import java.util.concurrent.ExecutorService
import org.json.JSONException

internal data class MainRefreshSnapshot(
    val compatibleApps: List<CatalogManager.CatalogApp>,
    val hiddenCount: Int,
    val installedPackages: Set<String>,
    val debianVersion: String,
    val schemaVersion: Int,
    val compositorReady: Boolean,
    val dnsSummary: String,
    val landlockAbi: Int,
    val backendCapabilities: List<BackendCapabilities>,
    val mesaPackStatus: MesaPackStatus,
    val rootfsSlotState: RootfsSlotState = RootfsSlotState(),
)

internal data class MainMigrationSnapshot(
    val status: SubsystemMigrator.MigrationStatus?,
    val landlockAbi: Int,
    val dnsSummary: String,
    val schemaVersion: Int,
    val debianVersion: String,
    val compositorReady: Boolean,
    val rootfsSlotState: RootfsSlotState = RootfsSlotState(),
)

internal object MainSubsystemActions {
    private const val TAG = "Caracal"
    private const val DEFAULT_APP_VERSION = "0.5.0"

    fun openAllFilesSettings(activity: ComponentActivity) {
        runCatching {
            activity.startActivity(RuntimePermissionHelper.createAllFilesSettingsIntent(activity))
        }
            .onFailure {
                runCatching {
                    activity.startActivity(RuntimePermissionHelper.createAllFilesFallbackIntent())
                }
            }
    }

    fun handlePickedSharedFolder(
        activity: ComponentActivity,
        data: Intent?,
        existing: List<SharedFolderMount>,
    ): List<SharedFolderMount>? {
        val uri = data?.data
        val hostPath = uri?.let {
            SafMountManager.persistTreePermission(activity.applicationContext, it, data.flags)
            SafMountManager.resolveHostPathFromTreeUri(it)
        }
        return if (uri != null && hostPath != null) {
            val mount =
                SharedFolderMount(
                    uriString = uri.toString(),
                    hostPath = hostPath,
                    guestName = SafMountManager.sanitizeGuestFolderName(hostPath),
                    readOnly = true,
                )
            val updated = existing.filterNot { it.uriString == mount.uriString } + mount
            CapabilityPreferences.saveSharedFolders(activity.applicationContext, updated)
            updated
        } else {
            null
        }
    }

    fun importMesaPackAsync(
        activity: ComponentActivity,
        executor: ExecutorService,
        uri: Uri,
        onDone: (Result<MesaPackStatus>) -> Unit,
    ) {
        executor.execute {
            val rootfs = File(activity.filesDir, "rootfs")
            val result = runCatching {
                activity.contentResolver.openInputStream(uri)?.use { stream ->
                    MesaPackManager.installFromTarGz(stream, rootfs).getOrThrow()
                } ?: throw IOException("Unable to open selected Mesa archive")
            }
            activity.runOnUiThread { onDone(result) }
        }
    }

    fun removeMesaPackAsync(
        activity: ComponentActivity,
        executor: ExecutorService,
        onDone: (MesaPackStatus) -> Unit,
    ) {
        executor.execute {
            val rootfs = File(activity.filesDir, "rootfs")
            MesaPackManager.remove(rootfs)
            val status =
                BundledMesaPackInstaller.inspectWithBundled(
                    activity.applicationContext,
                    rootfs,
                    HostArchitecture.detect(),
                )
            activity.runOnUiThread { onDone(status) }
        }
    }

    fun exportWorkspaceAsync(
        activity: ComponentActivity,
        executor: ExecutorService,
        uri: Uri,
        arch: String,
        schemaVersion: Int,
        catalogAppIds: List<String>,
        onDone: (Result<BackupSummary>) -> Unit,
    ) {
        executor.execute {
            val rootfs = File(activity.filesDir, "rootfs")
            val result = runCatching {
                activity.contentResolver.openOutputStream(uri)?.use { out ->
                    WorkspaceBackupManager.exportBackup(rootfs, out, arch, schemaVersion, catalogAppIds)
                } ?: throw IOException("Unable to open backup destination")
            }
            activity.runOnUiThread { onDone(result) }
        }
    }

    fun restoreWorkspaceAsync(
        activity: ComponentActivity,
        executor: ExecutorService,
        uri: Uri,
        onDone: (Result<RestoreSummary>) -> Unit,
    ) {
        executor.execute {
            val rootfs = File(activity.filesDir, "rootfs")
            val result = runCatching {
                activity.contentResolver.openInputStream(uri)?.use { input ->
                    WorkspaceBackupManager.restoreBackup(input, rootfs)
                } ?: throw IOException("Unable to open backup archive")
            }
            activity.runOnUiThread { onDone(result) }
        }
    }

    fun applyShizukuReliefAsync(
        activity: ComponentActivity,
        executor: ExecutorService,
        onDone: (ExecResult) -> Unit,
    ) {
        val ctx = activity.applicationContext
        executor.execute {
            val result = ShizukuBackend(ctx).applyPhantomProcessRelief()
            activity.runOnUiThread { onDone(result) }
        }
    }

    const val EXPORT_BACKUP_FILE_NAME: String = "caracal-workspace-backup.tar.gz"
    val GZIP_MIME_TYPES: Array<String> = arrayOf("application/gzip", "application/x-gzip", "*/*")

    fun runMigrationAsync(
        activity: ComponentActivity,
        backend: TraceboxBackend,
        storeManager: AppStoreManager,
        executor: ExecutorService,
        rootfs: File,
        onStep: (String) -> Unit,
        onDone: (MainMigrationSnapshot) -> Unit,
    ) {
        val ctx = activity.applicationContext
        executor.execute {
            val pkgInfo = runCatching {
                activity.packageManager.getPackageInfo(activity.packageName, 0)
            }
                .getOrNull()
            val versionCode = pkgInfo?.longVersionCode ?: 1L
            val versionName = pkgInfo?.versionName.orEmpty().ifEmpty { DEFAULT_APP_VERSION }
            val status = runCatching {
                SubsystemMigrator.migrateIfNeeded(
                    context = ctx,
                    rootfsDir = rootfs,
                    apkVersionCode = versionCode,
                    apkVersionName = versionName,
                    expectedProtoVersion = CaracalProto.PROTO_VERSION,
                    onBeforeMutate = {
                        AppStoreManager.stopCompositor(ctx)
                        CaracalHostService.stop(ctx)
                    },
                    verifyPostMigration = { dir -> verifyCompositorAbi(backend, dir) },
                    onStep = { step ->
                        activity.runOnUiThread { onStep(localizedMigrationMessage(ctx, step)) }
                    },
                )
            }
                .onFailure { err -> Log.w(TAG, "Subsystem migration error: ${err.message}") }
                .getOrNull()
            BundledMesaPackInstaller.syncIfApplicable(ctx, rootfs, HostArchitecture.detect())
            val caps = backend.probeCapabilities()
            val dns = runCatching {
                localizedDnsSummary(ctx, HostDnsResolver.activeDnsSummary(ctx))
            }
                .getOrDefault(ctx.getString(R.string.status_unavailable))
            val snap =
                MainMigrationSnapshot(
                    status = status,
                    landlockAbi = caps.landlockAbi,
                    dnsSummary = dns,
                    schemaVersion = status?.schemaVersion ?: storeManager.readSchemaVersion(),
                    debianVersion = storeManager.readDebianVersion(),
                    compositorReady = RootfsProvisioner.isGuestRuntimePresent(rootfs),
                    rootfsSlotState = RootfsSlotManager.inspectState(ctx.filesDir),
                )
            activity.runOnUiThread { onDone(snap) }
        }
    }

    fun refreshStateAsync(
        activity: ComponentActivity,
        backend: TraceboxBackend,
        storeManager: AppStoreManager,
        hostArch: HostArchitecture,
        executor: ExecutorService,
        onDone: (MainRefreshSnapshot) -> Unit,
    ) {
        val ctx = activity.applicationContext
        executor.execute {
            val rootfs = File(activity.filesDir, "rootfs")
            val deb = storeManager.readDebianVersion()
            val schema = storeManager.readSchemaVersion()
            val compReady = RootfsProvisioner.isGuestRuntimePresent(rootfs)
            val dns = runCatching {
                localizedDnsSummary(ctx, HostDnsResolver.activeDnsSummary(ctx))
            }
                .getOrDefault(ctx.getString(R.string.status_unavailable))
            val caps = backend.probeCapabilities()
            val allCaps = BackendSelector(ctx).probeAll()
            val mesaStatus = BundledMesaPackInstaller.inspectWithBundled(ctx, rootfs, hostArch)
            try {
                RemoteCatalogUpdater.refreshFromPolicyIfConfigured(
                    ctx,
                    CaracalPreferences.getMirrorSelection(ctx),
                )
                val catalog = CatalogManager.loadVerifiedCatalog(ctx)
                val snap =
                    MainRefreshSnapshot(
                        compatibleApps = catalog.compatibleApps(hostArch),
                        hiddenCount = catalog.incompatibleCount(hostArch),
                        installedPackages = storeManager.detectInstalledPackages(hostArch),
                        debianVersion = deb,
                        schemaVersion = schema,
                        compositorReady = compReady,
                        dnsSummary = dns,
                        landlockAbi = caps.landlockAbi,
                        backendCapabilities = allCaps,
                        mesaPackStatus = mesaStatus,
                        rootfsSlotState = RootfsSlotManager.inspectState(ctx.filesDir),
                    )
                activity.runOnUiThread { onDone(snap) }
            } catch (e: IOException) {
                Log.w(TAG, "Failed to load catalog: ${e.message}")
            } catch (e: SecurityException) {
                Log.w(TAG, "Catalog signature invalid: ${e.message}")
            } catch (e: JSONException) {
                Log.w(TAG, "Catalog JSON invalid: ${e.message}")
            }
        }
    }
}

internal object SubsystemResultFormatters {
    fun formatBackupExportResult(
        activity: ComponentActivity,
        result: Result<BackupSummary>,
    ): Pair<Boolean, String> =
        result.fold(
            onSuccess = { sum ->
                true to
                    activity.resources.getQuantityString(
                        R.plurals.settings_backup_exported_summary,
                        sum.fileCount,
                        sum.fileCount,
                        formatBytesMb(sum.totalBytes),
                    )
            },
            onFailure = { err ->
                false to activity.getString(R.string.settings_backup_failed, err.message.orEmpty())
            },
        )

    fun formatBackupRestoreResult(
        activity: ComponentActivity,
        result: Result<RestoreSummary>,
    ): Pair<Boolean, String> =
        result.fold(
            onSuccess = { sum ->
                true to
                    activity.resources.getQuantityString(
                        R.plurals.settings_backup_restored_summary,
                        sum.restoredFiles,
                        sum.restoredFiles,
                        sum.manifest.catalogAppIds.size,
                    )
            },
            onFailure = { err ->
                false to activity.getString(R.string.settings_backup_failed, err.message.orEmpty())
            },
        )

    fun formatMesaImportResult(
        activity: ComponentActivity,
        result: Result<MesaPackStatus>,
    ): Pair<MesaPackStatus?, String> =
        result.fold(
            onSuccess = { status -> status to activity.getString(R.string.settings_mesa_installed_toast) },
            onFailure = { err ->
                null to activity.getString(R.string.settings_mesa_install_failed, err.message.orEmpty())
            },
        )
}

internal data class StoreOpSnapshot(
    val result: StoreOpResult,
    val installed: Set<String>,
    val debianVersion: String,
    val schemaVersion: Int,
)

internal object MainStoreOps {
    fun runStoreOpAsync(
        activity: ComponentActivity,
        executor: ExecutorService,
        storeManager: AppStoreManager,
        hostArch: HostArchitecture,
        op: ((String) -> Unit) -> StoreOpResult,
        onLogBatch: (List<String>) -> Unit,
        onDone: (StoreOpSnapshot) -> Unit,
    ) {
        val logBatcher = UiLogBatcher.forMainLooper(deliver = onLogBatch)
        executor.execute {
            val result = op { line -> logBatcher.enqueue(line) }
            val snap =
                StoreOpSnapshot(
                    result = result,
                    installed = storeManager.detectInstalledPackages(hostArch),
                    debianVersion = storeManager.readDebianVersion(),
                    schemaVersion = storeManager.readSchemaVersion(),
                )
            logBatcher.flushNow()
            activity.runOnUiThread { onDone(snap) }
        }
    }

    fun runCheckUpdatesAsync(
        activity: ComponentActivity,
        executor: ExecutorService,
        storeManager: AppStoreManager,
        onLogBatch: (List<String>) -> Unit,
        onDone: (SystemUpdateInfo) -> Unit,
    ) {
        val logBatcher = UiLogBatcher.forMainLooper(deliver = onLogBatch)
        executor.execute {
            val baseInfo = storeManager.checkSystemUpdates { line -> logBatcher.enqueue(line) }
            val appUpdate = AppUpdateChecker.checkPolicyUpdate(activity.applicationContext)
            val info =
                if (appUpdate != null) {
                    val label =
                        activity.getString(R.string.settings_updates_app_available, appUpdate.versionName)
                    baseInfo.copy(
                        summary = "${baseInfo.summary} · $label",
                        availableAppUpdate = appUpdate,
                    )
                } else {
                    baseInfo
                }
            logBatcher.flushNow()
            activity.runOnUiThread { onDone(info) }
        }
    }

    fun runResetEnvAsync(
        activity: ComponentActivity,
        executor: ExecutorService,
        onDone: () -> Unit,
    ) {
        executor.execute {
            AppStoreManager.stopCompositor(activity)
            activity.stopService(Intent(activity, CaracalHostService::class.java))
            RootfsSlotManager.resetAll(activity.filesDir)
            activity.runOnUiThread { onDone() }
        }
    }

    fun rollbackOsSlotAsync(
        activity: ComponentActivity,
        executor: ExecutorService,
        onDone: (Result<RootfsSlotState>) -> Unit,
    ) {
        executor.execute {
            val result = runCatching {
                AppStoreManager.stopCompositor(activity)
                activity.stopService(Intent(activity, CaracalHostService::class.java))
                RootfsSlotManager.rollbackToPreviousSlot(activity.filesDir)
            }
            activity.runOnUiThread { onDone(result) }
        }
    }

    fun deleteInactiveOsSlotAsync(
        activity: ComponentActivity,
        executor: ExecutorService,
        slotId: String,
        onDone: (Result<RootfsSlotState>) -> Unit,
    ) {
        executor.execute {
            val result = runCatching { RootfsSlotManager.deleteInactiveSlot(activity.filesDir, slotId) }
            activity.runOnUiThread { onDone(result) }
        }
    }

    fun downloadMesaPackAsync(
        activity: ComponentActivity,
        executor: ExecutorService,
        hostArch: HostArchitecture,
        mirrorSelection: DebianMirrorSelection,
        onProgress: (Long, Long) -> Unit,
        onDone: (Result<MesaPackStatus>) -> Unit,
    ) {
        val rootfs = File(activity.filesDir, "rootfs")
        val ctx = activity.applicationContext
        val progressCoalescer =
            UiProgressCoalescer.forMainLooper<Pair<Long, Long>> { (done, total) ->
                onProgress(done, total)
            }
        executor.execute {
            val result =
                if (BundledMesaPackInstaller.isBundled(ctx, hostArch)) {
                    BundledMesaPackInstaller.installFromApk(ctx, rootfs, hostArch)
                } else {
                    val url = MesaPackDownloader.defaultManifestUrl(hostArch)
                    MesaPackDownloader.downloadAndInstall(ctx, url, rootfs, mirrorSelection) { done, total ->
                        progressCoalescer.submit(done to total)
                    }
                }
            progressCoalescer.flushNow()
            activity.runOnUiThread { onDone(result) }
        }
    }
}

internal fun buildMainPermissionsCallbacks(
    activity: ComponentActivity,
    onRequestPermission: (String) -> Unit,
    onCameraChanged: (Boolean) -> Unit,
    onUsbChanged: (Boolean) -> Unit,
    onNetworkChanged: (Boolean) -> Unit,
    onSudoChanged: (Boolean) -> Unit = {},
    onSudoConfirmChanged: (Boolean) -> Unit = {},
): PermissionsCardCallbacks {
    val ctx = activity.applicationContext
    return PermissionsCardCallbacks(
        onRequestPermission = onRequestPermission,
        onToggleCameraBridge = { enabled ->
            onCameraChanged(enabled)
            CapabilityPreferences.setCameraBridgeEnabled(ctx, enabled)
        },
        onToggleUsbBridge = { enabled ->
            onUsbChanged(enabled)
            CapabilityPreferences.setUsbBridgeEnabled(ctx, enabled)
        },
        onToggleGuestNetwork = { enabled ->
            onNetworkChanged(enabled)
            CapabilityPreferences.setGuestNetworkEnabled(ctx, enabled)
        },
        onToggleTerminalSudo = { enabled ->
            onSudoChanged(enabled)
            TerminalSudoPreferences.setEnabled(ctx, enabled)
        },
        onToggleTerminalSudoConfirm = { enabled ->
            onSudoConfirmChanged(enabled)
            TerminalSudoPreferences.setConfirmNonApt(ctx, enabled)
        },
        onOpenAllFilesSettings = { MainSubsystemActions.openAllFilesSettings(activity) },
    )
}

internal data class MainSubsystemCallbackHost(
    val activity: ComponentActivity,
    val executor: ExecutorService,
    val hostArch: HostArchitecture,
    val mirrorSelection: DebianMirrorSelection,
    val isBusy: () -> Boolean,
    val onOperationChanged: (ActiveAppOperation?) -> Unit,
    val onMesaStatus: (MesaPackStatus) -> Unit,
    val mesaPackBundled: Boolean = false,
    val onImportMesaPack: () -> Unit,
    val onExportWorkspace: () -> Unit,
    val onRestoreWorkspace: () -> Unit,
    val onDisplayPref: (DisplayLaunchPreference) -> Unit,
    val onBoundsCleared: () -> Unit,
    val onSlotStateChanged: (RootfsSlotState) -> Unit = {},
    val onMessage: (String) -> Unit,
)

internal fun buildMainSubsystemCallbacks(host: MainSubsystemCallbackHost): SubsystemActionCallbacks {
    val ctx = host.activity.applicationContext
    return SubsystemActionCallbacks(
        onDownloadMesaPack = {
            if (!host.isBusy()) {
                startMesaDownloadFlow(
                    host.activity,
                    host.executor,
                    host.hostArch,
                    host.mirrorSelection,
                    host.mesaPackBundled,
                    host.onOperationChanged,
                    host.onMesaStatus,
                    host.onMessage,
                )
            }
        },
        onImportMesaPack = host.onImportMesaPack,
        onRemoveMesaPack = {
            MainSubsystemActions.removeMesaPackAsync(host.activity, host.executor) { s ->
                host.onMesaStatus(s)
                host.onMessage(host.activity.getString(R.string.settings_mesa_removed_toast))
            }
        },
        onExportWorkspace = host.onExportWorkspace,
        onRestoreWorkspace = host.onRestoreWorkspace,
        onApplyShizukuPhantomRelief = {
            MainSubsystemActions.applyShizukuReliefAsync(host.activity, host.executor) { r ->
                host.onMessage(r.output)
            }
        },
        onSelectDisplayPreference = { pref ->
            host.onDisplayPref(pref)
            DisplayPreferenceStore.setGlobalPreference(ctx, pref)
        },
        onResetWindowBounds = {
            val cleared = WindowBoundsStore.clearAll(ctx)
            host.onBoundsCleared()
            host.onMessage(
                host.activity.resources.getQuantityString(
                    R.plurals.settings_bounds_cleared,
                    cleared,
                    cleared,
                ),
            )
        },
        onRollbackOsSlot = { handleRollbackOsSlot(host) },
        onDeleteInactiveOsSlot = { slotId -> handleDeleteInactiveOsSlot(host, slotId) },
        onRepairSubsystem = { handleRepairSubsystem(host) },
        onOpenBatterySettings = {
            runCatching {
                host.activity.startActivity(SubsystemRepairHelper.createBatteryOptimizationSettingsIntent())
            }
        },
        onInstallAppUpdate = { manifest -> startAppUpdateInstallFlow(host, manifest) },
    )
}

private fun startAppUpdateInstallFlow(
    host: MainSubsystemCallbackHost,
    manifest: AppUpdateManifest,
) {
    if (host.isBusy()) return
    val artifact = AppUpdateChecker.selectArtifactForArch(manifest, host.hostArch)
    if (artifact == null) {
        host.onMessage(
            host.activity.getString(R.string.settings_updates_app_install_failed, "no matching ABI"),
        )
        return
    }
    val baseOp =
        ActiveAppOperation(
            null,
            host.activity.getString(R.string.settings_updates_downloading_app, manifest.versionName),
            host.activity.getString(R.string.op_working),
        )
    host.onOperationChanged(baseOp)
    val ctx = host.activity.applicationContext
    val progressCoalescer =
        UiProgressCoalescer.forMainLooper<Pair<Long, Long>> { (done, total) ->
            host.onOperationChanged(
                baseOp.copy(detail = "${formatBytesMb(done)} / ${formatBytesMb(total)}"),
            )
        }
    host.executor.execute {
        val result =
            AppUpdateChecker.downloadVerifiedApk(ctx, artifact) { done, total ->
                progressCoalescer.submit(done to total)
            }
        progressCoalescer.flushNow()
        host.activity.runOnUiThread {
            host.onOperationChanged(null)
            result.fold(
                onSuccess = { apk ->
                    runCatching {
                        host.activity.startActivity(AppUpdateChecker.createInstallIntent(ctx, apk))
                    }
                        .onFailure { err ->
                            host.onMessage(
                                host.activity.getString(
                                    R.string.settings_updates_app_install_failed,
                                    err.message.orEmpty(),
                                ),
                            )
                        }
                },
                onFailure = { err ->
                    host.onMessage(
                        host.activity.getString(
                            R.string.settings_updates_app_install_failed,
                            err.message.orEmpty(),
                        ),
                    )
                },
            )
        }
    }
}

private fun handleRepairSubsystem(host: MainSubsystemCallbackHost) {
    if (host.isBusy()) return
    val ctx = host.activity.applicationContext
    val op =
        ActiveAppOperation(
            null,
            host.activity.getString(R.string.settings_env_repairing),
            host.activity.getString(R.string.op_working),
        )
    host.onOperationChanged(op)
    host.executor.execute {
        val result = SubsystemRepairHelper.repairSubsystem(ctx, TraceboxBackend(ctx)) {}
        host.activity.runOnUiThread {
            host.onOperationChanged(null)
            host.onMessage(result.message)
        }
    }
}

private fun verifyCompositorAbi(backend: TraceboxBackend, rootfsDir: File): String? =
    when {
        !backend.traceboxFile.isFile || !backend.loaderFile.isFile -> null
        !File(rootfsDir, "usr/local/bin/caracal-compositor").isFile ->
            "Missing /usr/local/bin/caracal-compositor"
        else -> runCompositorVersionCheck(backend, rootfsDir)
    }

private fun runCompositorVersionCheck(backend: TraceboxBackend, rootfsDir: File): String? {
    val probe = runCatching {
        backend.runCommand(
            SpawnSpec(
                rootfsPath = rootfsDir.absolutePath,
                command = listOf("/usr/local/bin/caracal-compositor", "--version-json"),
                fakeRoot = false,
                anonExec = true,
            ),
        )
    }
    val res = probe.getOrElse { err ->
        return "Compositor ABI probe failed: ${err.message}"
    }
    val info = if (res.exitCode == 0) SubsystemMigrator.parseCompositorVersionJson(res.output) else null
    val expected = CaracalProto.PROTO_VERSION
    return when {
        res.exitCode != 0 -> "Compositor --version-json exited ${res.exitCode}"
        info == null -> "Invalid compositor --version-json output"
        info.component != "caracal-compositor" -> "Unexpected component '${info.component}'"
        info.protoVersion != expected -> "Compositor protoVersion=${info.protoVersion}, expected $expected"
        expected !in info.minProtoVersion..info.maxProtoVersion ->
            "Compositor proto range ${info.minProtoVersion}..${info.maxProtoVersion} excludes $expected"
        else -> null
    }
}

private fun handleRollbackOsSlot(host: MainSubsystemCallbackHost) {
    if (host.isBusy()) return
    MainStoreOps.rollbackOsSlotAsync(host.activity, host.executor) { res ->
        res.fold(
            onSuccess = { next ->
                host.onSlotStateChanged(next)
                host.onMessage(host.activity.getString(R.string.msg_slot_rolled_back, next.activeSlot))
            },
            onFailure = { err ->
                host.onMessage(host.activity.getString(R.string.msg_slot_op_failed, err.message.orEmpty()))
            },
        )
    }
}

private fun handleDeleteInactiveOsSlot(host: MainSubsystemCallbackHost, slotId: String) {
    if (host.isBusy()) return
    MainStoreOps.deleteInactiveOsSlotAsync(host.activity, host.executor, slotId) { res ->
        res.fold(
            onSuccess = { next ->
                host.onSlotStateChanged(next)
                host.onMessage(host.activity.getString(R.string.msg_slot_deleted, slotId))
            },
            onFailure = { err ->
                host.onMessage(host.activity.getString(R.string.msg_slot_op_failed, err.message.orEmpty()))
            },
        )
    }
}

internal fun startMesaDownloadFlow(
    activity: ComponentActivity,
    executor: ExecutorService,
    hostArch: HostArchitecture,
    mirrorSelection: DebianMirrorSelection,
    mesaPackBundled: Boolean,
    onOperationChanged: (ActiveAppOperation?) -> Unit,
    onStatus: (MesaPackStatus) -> Unit,
    onMessage: (String) -> Unit,
) {
    val opMsg =
        if (mesaPackBundled) {
            R.string.settings_mesa_installing
        } else {
            R.string.settings_mesa_downloading
        }
    val baseOp =
        ActiveAppOperation(
            null,
            activity.getString(opMsg),
            activity.getString(R.string.op_working),
        )
    onOperationChanged(baseOp)
    MainStoreOps.downloadMesaPackAsync(
        activity,
        executor,
        hostArch,
        mirrorSelection,
        onProgress = { done, total ->
            onOperationChanged(baseOp.copy(detail = "${formatBytesMb(done)} / ${formatBytesMb(total)}"))
        },
    ) { res ->
        onOperationChanged(null)
        val (status, msg) = SubsystemResultFormatters.formatMesaImportResult(activity, res)
        if (status != null) onStatus(status)
        onMessage(msg)
    }
}

internal fun buildMainAppActions(
    activity: ComponentActivity,
    storeManager: AppStoreManager,
    hostArch: HostArchitecture,
    runOp: (String, String, String, ((String) -> Unit) -> StoreOpResult) -> Unit,
    onPin: (CatalogManager.CatalogApp) -> Unit,
): AppActionCallbacks =
    AppActionCallbacks(
        onInstall = { app ->
            runOp(
                activity.getString(R.string.op_installing_app, app.name),
                app.id,
                activity.getString(R.string.op_installing),
            ) { log ->
                storeManager.installApp(app, hostArch, log)
            }
        },
        onUninstall = { app ->
            runOp(
                activity.getString(R.string.op_uninstalling_app, app.name),
                app.id,
                activity.getString(R.string.op_removing),
            ) { log ->
                storeManager.uninstallApp(app, hostArch, log)
            }
        },
        onLaunch = { app ->
            val displayId = activity.safeDisplayId()
            runOp(
                activity.getString(R.string.op_launching_app, app.name),
                app.id,
                activity.getString(R.string.op_opening),
            ) { log ->
                storeManager.launchApp(app, hostArch, log, launchDisplayId = displayId)
            }
        },
        onPin = onPin,
    )
