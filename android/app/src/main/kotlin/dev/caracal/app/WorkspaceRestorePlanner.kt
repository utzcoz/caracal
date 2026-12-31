package dev.caracal.app

import androidx.activity.ComponentActivity

internal data class BatchInstallOutcome(
    val installed: List<String>,
    val failed: List<Pair<String, String>>,
)

internal object WorkspaceRestorePlanner {
    fun findMissingApps(
        restoredAppIds: List<String>,
        compatibleApps: List<CatalogManager.CatalogApp>,
        installedPackages: Set<String>,
        hostArch: HostArchitecture,
    ): List<CatalogManager.CatalogApp> {
        val byId = compatibleApps.associateBy { it.id }
        val seen = LinkedHashSet<String>()
        val missing = mutableListOf<CatalogManager.CatalogApp>()
        for (rawId in restoredAppIds) {
            val id = rawId.trim()
            if (id.isNotEmpty() && seen.add(id)) {
                val app = byId[id]
                if (app != null && !AppStoreManager.isInstalled(app, installedPackages, hostArch)) {
                    missing.add(app)
                }
            }
        }
        return missing
    }

    fun reinstallApps(
        storeManager: AppStoreManager,
        apps: List<CatalogManager.CatalogApp>,
        hostArch: HostArchitecture,
        onOutput: (String) -> Unit = {},
    ): BatchInstallOutcome {
        val installed = mutableListOf<String>()
        val failed = mutableListOf<Pair<String, String>>()
        for (app in apps) {
            onOutput("Reinstalling ${app.name} (${app.id})...")
            val result = storeManager.installApp(app, hostArch, onOutput)
            if (result.success) {
                installed.add(app.id)
            } else {
                failed.add(app.id to result.message)
            }
        }
        return BatchInstallOutcome(installed, failed)
    }

    fun formatReinstallResult(
        activity: ComponentActivity,
        outcome: BatchInstallOutcome,
    ): StoreOpResult =
        StoreOpResult(
            success = outcome.failed.isEmpty(),
            exitCode = if (outcome.failed.isEmpty()) 0 else -1,
            message =
                activity.resources.getQuantityString(
                    R.plurals.settings_backup_reinstall_done,
                    outcome.installed.size,
                    outcome.installed.size,
                    outcome.failed.size,
                ),
        )
}
