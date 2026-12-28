package dev.caracal.app

import android.content.Intent
import android.net.Uri
import android.util.Log
import androidx.activity.ComponentActivity
import dev.caracal.backend.api.BackendCapabilities
import dev.caracal.backend.tracebox.HostDnsResolver
import dev.caracal.backend.tracebox.RootfsProvisioner
import dev.caracal.backend.tracebox.SubsystemMigrator
import dev.caracal.backend.tracebox.TraceboxBackend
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
)

internal data class MainMigrationSnapshot(
    val status: SubsystemMigrator.MigrationStatus?,
    val landlockAbi: Int,
    val dnsSummary: String,
    val schemaVersion: Int,
    val debianVersion: String,
    val compositorReady: Boolean,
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
            val status = MesaPackManager.inspect(rootfs)
            activity.runOnUiThread { onDone(status) }
        }
    }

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
                    onStep = { step ->
                        activity.runOnUiThread { onStep(localizedMigrationMessage(ctx, step)) }
                    },
                )
            }
                .onFailure { err -> Log.w(TAG, "Subsystem migration error: ${err.message}") }
                .getOrNull()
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
            val mesaStatus = MesaPackManager.inspect(rootfs)
            try {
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
