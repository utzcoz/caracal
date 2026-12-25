package dev.caracal.backend.tracebox

import android.content.Context
import android.os.Build
import dev.caracal.backend.api.BackendCapabilities
import dev.caracal.backend.api.BackendTier
import dev.caracal.backend.api.ExecResult
import dev.caracal.backend.api.RuntimeBackend
import dev.caracal.backend.api.SpawnSpec
import java.io.File
import java.io.IOException

class TraceboxBackend(private val context: Context) : RuntimeBackend {
    override val tier: BackendTier = BackendTier.TRACEBOX

    private val nativeDir: File
        get() = File(context.applicationInfo.nativeLibraryDir)

    val traceboxFile: File
        get() = File(nativeDir, "libcaracal_tracebox.so")

    val loaderFile: File
        get() = File(nativeDir, "libcaracal_loader.so")

    override fun probeCapabilities(): BackendCapabilities {
        val abi = Build.SUPPORTED_ABIS.firstOrNull() ?: "unknown"
        val present = traceboxFile.canExecute() && loaderFile.canExecute()
        if (!present) {
            return BackendCapabilities(
                tier = tier,
                abi = abi,
                pageSizeBytes = 0L,
                landlockAbi = 0,
                available = false,
                note = "Missing executable tracebox/loader in ${nativeDir.absolutePath}",
            )
        }
        return try {
            val proc = ProcessBuilder(traceboxFile.absolutePath, "--probe").redirectErrorStream(true).start()
            val out = proc.inputStream.bufferedReader().readText()
            val code = proc.waitFor()
            var landlock = 0
            var pageSize = DEFAULT_PAGE_SIZE
            for (line in out.lines()) {
                when {
                    line.startsWith("landlock_abi=") ->
                        landlock = line.removePrefix("landlock_abi=").trim().toIntOrNull() ?: 0
                    line.startsWith("page_size=") ->
                        pageSize = line.removePrefix("page_size=").trim().toLongOrNull() ?: DEFAULT_PAGE_SIZE
                }
            }
            BackendCapabilities(
                tier = tier,
                abi = abi,
                pageSizeBytes = pageSize,
                landlockAbi = landlock,
                available = code == 0,
                note = if (code == 0) "ok" else "probe exit=$code: $out",
            )
        } catch (e: IOException) {
            failedCapabilities(abi, "${e::class.java.simpleName}: ${e.message}")
        } catch (e: SecurityException) {
            failedCapabilities(abi, "${e::class.java.simpleName}: ${e.message}")
        } catch (e: InterruptedException) {
            Thread.currentThread().interrupt()
            failedCapabilities(abi, "${e::class.java.simpleName}: ${e.message}")
        }
    }

    private fun failedCapabilities(abi: String, note: String): BackendCapabilities =
        BackendCapabilities(
            tier = tier,
            abi = abi,
            pageSizeBytes = 0L,
            landlockAbi = 0,
            available = false,
            note = note,
        )

    override fun runCommand(spec: SpawnSpec): ExecResult {
        val args =
            mutableListOf(
                traceboxFile.absolutePath,
                "-r",
                spec.rootfsPath,
                "-l",
                loaderFile.absolutePath,
                "-w",
                spec.workingDir,
                "-v",
            )
        if (spec.fakeRoot) args += "-0"
        if (spec.anonExec) args += "--anon-exec"
        for ((host, guest) in spec.bindMounts) {
            args += listOf("-b", "$host:$guest")
        }
        args += "--"
        args += spec.command

        val pb =
            ProcessBuilder(args)
                .redirectInput(ProcessBuilder.Redirect.from(File("/dev/null")))
                .redirectErrorStream(true)
        pb.environment().putAll(spec.env)
        val proc = pb.start()
        val out = proc.inputStream.bufferedReader().readText()
        val code = proc.waitFor()
        return ExecResult(exitCode = code, output = out)
    }

    companion object {
        private const val DEFAULT_PAGE_SIZE = 4096L
    }
}
