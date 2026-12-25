package dev.caracal.backend.root

import android.os.Build
import dev.caracal.backend.api.BackendCapabilities
import dev.caracal.backend.api.BackendTier
import dev.caracal.backend.api.ExecResult
import dev.caracal.backend.api.RuntimeBackend
import dev.caracal.backend.api.SpawnSpec
import java.io.File
import java.io.IOException

class RootNsBackend(
    private val suPaths: List<String> = DEFAULT_SU_PATHS,
    private val abiProvider: () -> String = { Build.SUPPORTED_ABIS.firstOrNull() ?: "unknown" },
) : RuntimeBackend {
    override val tier: BackendTier = BackendTier.ROOT_NS

    override fun probeCapabilities(): BackendCapabilities {
        val abi = abiProvider()
        val suBinary = findSuBinary()
        val available = suBinary != null
        val note = if (available) "su binary found at $suBinary" else "No executable su binary found"
        return BackendCapabilities(
            tier = tier,
            abi = abi,
            pageSizeBytes = 0L,
            landlockAbi = 0,
            available = available,
            note = note,
        )
    }

    override fun runCommand(spec: SpawnSpec): ExecResult {
        val suBinary =
            findSuBinary() ?: return ExecResult(exitCode = -1, output = "Root su binary not available")
        val nsCommand = buildNamespaceCommand(spec).joinToString(" ") { shellQuote(it) }
        return try {
            val proc = ProcessBuilder(suBinary, "-c", nsCommand).redirectErrorStream(true).start()
            val output = proc.inputStream.bufferedReader().readText()
            val exitCode = proc.waitFor()
            ExecResult(exitCode = exitCode, output = output)
        } catch (e: IOException) {
            ExecResult(exitCode = -1, output = "${e::class.java.simpleName}: ${e.message}")
        } catch (e: SecurityException) {
            ExecResult(exitCode = -1, output = "${e::class.java.simpleName}: ${e.message}")
        } catch (e: InterruptedException) {
            Thread.currentThread().interrupt()
            ExecResult(exitCode = -1, output = "${e::class.java.simpleName}: ${e.message}")
        }
    }

    fun buildNamespaceCommand(spec: SpawnSpec): List<String> {
        validateSpec(spec)
        val steps = mutableListOf("set -e")
        for ((host, guest) in spec.bindMounts) {
            val target = resolveGuestPath(spec.rootfsPath, guest)
            steps +=
                "mkdir -p ${shellQuote(target)} && mount --bind ${shellQuote(host)} ${shellQuote(target)}"
        }
        val innerScript = buildGuestScript(spec)
        steps += "exec chroot ${shellQuote(spec.rootfsPath)} sh -c ${shellQuote(innerScript)}"
        return listOf(
            "unshare",
            "--mount",
            "--pid",
            "--fork",
            "--mount-proc",
            "sh",
            "-c",
            steps.joinToString("; "),
        )
    }

    private fun findSuBinary(): String? = suPaths.firstOrNull { isExecutableFile(it) }

    private fun isExecutableFile(path: String): Boolean =
        try {
            val file = File(path)
            file.isFile && file.canExecute()
        } catch (_: SecurityException) {
            false
        }

    private fun validateSpec(spec: SpawnSpec) {
        require(spec.rootfsPath.isNotBlank()) { "rootfsPath must not be blank" }
        requireNoNul(spec.rootfsPath, "rootfsPath")
        requireNoNul(spec.workingDir, "workingDir")
        require(spec.command.isNotEmpty()) { "command must not be empty" }
        spec.command.forEach { requireNoNul(it, "command argument") }
        spec.bindMounts.forEach { (host, guest) ->
            require(host.isNotBlank() && guest.isNotBlank()) { "bindMount paths must not be blank" }
            requireNoNul(host, "bindMount host")
            requireNoNul(guest, "bindMount guest")
        }
        spec.env.forEach { (key, value) ->
            require(key.isNotEmpty() && '=' !in key) { "Invalid environment variable name: $key" }
            requireNoNul(key, "env key")
            requireNoNul(value, "env value")
        }
    }

    private fun buildGuestScript(spec: SpawnSpec): String {
        val workDir = spec.workingDir.ifBlank { "/" }
        val commandPart = spec.command.joinToString(" ") { shellQuote(it) }
        val execPart =
            if (spec.env.isEmpty()) {
                "exec $commandPart"
            } else {
                val envPart = spec.env.entries.joinToString(" ") { (key, value) -> shellQuote("$key=$value") }
                "exec env $envPart $commandPart"
            }
        return "cd ${shellQuote(workDir)} && $execPart"
    }

    private fun resolveGuestPath(rootfsPath: String, guestPath: String): String {
        val cleanRoot = rootfsPath.trimEnd('/')
        val cleanGuest = guestPath.trimStart('/')
        return "$cleanRoot/$cleanGuest"
    }

    private fun requireNoNul(value: String, label: String) {
        require('\u0000' !in value) { "$label must not contain NUL bytes" }
    }

    companion object {
        val DEFAULT_SU_PATHS: List<String> =
            listOf(
                "/system/xbin/su",
                "/system/bin/su",
                "/sbin/su",
                "/debug_ramdisk/su",
            )

        internal fun shellQuote(value: String): String = "'${value.replace("'", "'\\''")}'"
    }
}
