package dev.caracal.app

import android.content.Context
import android.content.Intent
import android.os.PowerManager
import android.provider.Settings
import dev.caracal.backend.tracebox.SubsystemMigrator
import dev.caracal.backend.tracebox.TraceboxBackend
import dev.caracal.protocol.CaracalProto
import java.io.File

internal object SubsystemRepairHelper {
    private const val DEFAULT_APP_VERSION = "0.5.0"

    fun isIgnoringBatteryOptimizations(context: Context): Boolean = runCatching {
        val pm = context.getSystemService(PowerManager::class.java)
        pm?.isIgnoringBatteryOptimizations(context.packageName) ?: true
    }
        .getOrDefault(true)

    fun createBatteryOptimizationSettingsIntent(): Intent =
        Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS)

    fun repairSubsystem(
        context: Context,
        backend: TraceboxBackend,
        onOutput: (String) -> Unit,
    ): StoreOpResult {
        AppStoreManager.stopCompositor(context)
        val pkgResult = AppStoreManager(context, backend).repairPackages(onOutput)
        val rootfs = File(context.filesDir, "rootfs")
        val pkgInfo = runCatching {
            context.packageManager.getPackageInfo(context.packageName, 0)
        }
            .getOrNull()
        val versionCode = pkgInfo?.longVersionCode ?: 1L
        val versionName = pkgInfo?.versionName.orEmpty().ifEmpty { DEFAULT_APP_VERSION }
        val migration = runCatching {
            SubsystemMigrator.migrateIfNeeded(
                context = context,
                rootfsDir = rootfs,
                apkVersionCode = versionCode,
                apkVersionName = versionName,
                expectedProtoVersion = CaracalProto.PROTO_VERSION,
                onStep = onOutput,
            )
        }
        val migErr = migration.exceptionOrNull()
        return when {
            !pkgResult.success -> pkgResult
            migErr != null ->
                StoreOpResult(
                    success = false,
                    exitCode = -1,
                    message =
                        context.getString(R.string.settings_env_repair_failed, migErr.message.orEmpty()),
                )
            else ->
                StoreOpResult(
                    success = true,
                    exitCode = 0,
                    message = context.getString(R.string.settings_env_repaired),
                )
        }
    }

    fun runRepairPackages(context: Context, runShell: (String) -> Int): StoreOpResult {
        val cmd =
            "DEBIAN_FRONTEND=noninteractive /usr/bin/dpkg --configure -a && " +
                "DEBIAN_FRONTEND=noninteractive /usr/bin/apt-get install -f -y --no-install-recommends"
        val exitCode = runShell(cmd)
        val msg =
            if (exitCode == 0) {
                context.getString(R.string.settings_env_repaired)
            } else {
                context.getString(R.string.settings_env_repair_failed, "exit=$exitCode")
            }
        return StoreOpResult(success = exitCode == 0, exitCode = exitCode, message = msg)
    }
}
