package dev.caracal.backend.shizuku

import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import dev.caracal.backend.api.BackendCapabilities
import dev.caracal.backend.api.BackendTier
import dev.caracal.backend.api.ExecResult
import dev.caracal.backend.api.RuntimeBackend
import dev.caracal.backend.api.SpawnSpec
import dev.caracal.backend.tracebox.TraceboxBackend

class ShizukuBackend(private val context: Context) : RuntimeBackend {
    override val tier: BackendTier = BackendTier.SHIZUKU

    override fun probeCapabilities(): BackendCapabilities {
        val abi = Build.SUPPORTED_ABIS.firstOrNull() ?: "unknown"
        return try {
            val flags = PackageManager.PackageInfoFlags.of(0L)
            context.packageManager.getPackageInfo(SHIZUKU_PACKAGE, flags)
            capabilities(abi = abi, available = true, note = "Shizuku package installed ($SHIZUKU_PACKAGE)")
        } catch (_: PackageManager.NameNotFoundException) {
            capabilities(
                abi = abi,
                available = false,
                note = "Shizuku package not installed ($SHIZUKU_PACKAGE)",
            )
        } catch (e: SecurityException) {
            capabilities(abi = abi, available = false, note = "Cannot query $SHIZUKU_PACKAGE: ${e.message}")
        }
    }

    override fun runCommand(spec: SpawnSpec): ExecResult = TraceboxBackend(context).runCommand(spec)

    private fun capabilities(abi: String, available: Boolean, note: String): BackendCapabilities =
        BackendCapabilities(
            tier = tier,
            abi = abi,
            pageSizeBytes = 0L,
            landlockAbi = 0,
            available = available,
            note = note,
        )

    companion object {
        const val SHIZUKU_PACKAGE = "moe.shizuku.privileged.api"
        private const val MAX_PHANTOM_PROCESSES = Int.MAX_VALUE

        fun buildDisablePhantomProcsCommands(): List<String> =
            listOf(
                "device_config set_sync_disabled_for_tests persistent",
                "device_config put activity_manager max_phantom_processes $MAX_PHANTOM_PROCESSES",
                "settings put global settings_enable_monitor_phantom_procs false",
            )

        fun buildSilentBridgeInstallCommand(apkPath: String): String {
            require(apkPath.isNotBlank()) { "APK path must not be blank" }
            require('\u0000' !in apkPath && '\n' !in apkPath && '\r' !in apkPath) {
                "APK path must not contain NUL or newline characters"
            }
            return "pm install -r -d ${shellQuote(apkPath)}"
        }

        internal fun shellQuote(value: String): String = "'${value.replace("'", "'\\''")}'"
    }
}
