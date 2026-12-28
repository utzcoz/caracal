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
import java.io.IOException

interface ShizukuShellExecutor {
    fun isReady(): Boolean

    fun exec(command: String): ExecResult
}

internal class DefaultShizukuShellExecutor : ShizukuShellExecutor {
    override fun isReady(): Boolean =
        try {
            val clazz = Class.forName(SHIZUKU_API_CLASS)
            val pingBinder = clazz.getMethod("pingBinder").invoke(null) as? Boolean ?: false
            val perm = clazz.getMethod("checkSelfPermission").invoke(null) as? Int
            pingBinder && perm == PackageManager.PERMISSION_GRANTED
        } catch (_: ReflectiveOperationException) {
            false
        } catch (_: SecurityException) {
            false
        }

    override fun exec(command: String): ExecResult =
        try {
            val clazz = Class.forName(SHIZUKU_API_CLASS)
            val newProcess =
                clazz.getDeclaredMethod(
                    "newProcess",
                    Array<String>::class.java,
                    Array<String>::class.java,
                    String::class.java,
                )
            newProcess.isAccessible = true
            val proc =
                newProcess.invoke(null, arrayOf("sh", "-c", command), null, null) as? Process
                    ?: return ExecResult(exitCode = -1, output = "Shizuku returned null process")
            val output = runCatching {
                proc.inputStream.bufferedReader().use { it.readText() }
            }
                .getOrDefault("")
            val code = proc.waitFor()
            ExecResult(exitCode = code, output = output.trim())
        } catch (e: ReflectiveOperationException) {
            ExecResult(exitCode = -1, output = "Shizuku shell invocation unavailable: ${e.message}")
        } catch (e: SecurityException) {
            ExecResult(exitCode = -1, output = "Shizuku shell permission denied: ${e.message}")
        } catch (e: IOException) {
            ExecResult(exitCode = -1, output = "Shizuku shell IO error: ${e.message}")
        } catch (e: InterruptedException) {
            Thread.currentThread().interrupt()
            ExecResult(exitCode = -1, output = "Shizuku shell interrupted")
        }

    private companion object {
        const val SHIZUKU_API_CLASS = "rikka.shizuku.Shizuku"
    }
}

class ShizukuBackend(
    private val context: Context,
    private val shellExecutor: ShizukuShellExecutor = DefaultShizukuShellExecutor(),
) : RuntimeBackend {
    override val tier: BackendTier = BackendTier.SHIZUKU

    override fun probeCapabilities(): BackendCapabilities {
        val abi = Build.SUPPORTED_ABIS.firstOrNull() ?: "unknown"
        return try {
            val flags = PackageManager.PackageInfoFlags.of(0L)
            context.packageManager.getPackageInfo(SHIZUKU_PACKAGE, flags)
            val ready = shellExecutor.isReady()
            val note =
                if (ready) {
                    "Shizuku ready ($SHIZUKU_PACKAGE)"
                } else {
                    "Shizuku installed; awaiting service/permission ($SHIZUKU_PACKAGE)"
                }
            capabilities(abi = abi, available = true, note = note)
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

    fun applyPhantomProcessRelief(): ExecResult {
        if (!shellExecutor.isReady()) {
            return ExecResult(exitCode = -1, output = "Shizuku shell service not authorized")
        }
        val commands = buildDisablePhantomProcsCommands()
        var failure: ExecResult? = null
        for (cmd in commands) {
            val result = shellExecutor.exec(cmd)
            if (result.exitCode != 0) {
                val detail = result.output.ifBlank { "exit ${result.exitCode}" }
                failure = ExecResult(exitCode = result.exitCode, output = "Failed '$cmd': $detail")
                break
            }
        }
        return failure ?: ExecResult(exitCode = 0, output = "Phantom process limit relief applied")
    }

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
