package dev.caracal.app

import android.content.Context
import dev.caracal.backend.tracebox.HostDnsResolver
import dev.caracal.backend.tracebox.RootfsSlotManager
import dev.caracal.backend.tracebox.SubsystemMigrator
import dev.caracal.backend.tracebox.TraceboxBackend
import dev.caracal.protocol.CaracalProto
import java.io.File

internal class CaracalElevationBroker(
    private val context: Context,
    private val policyEnabled: () -> Boolean = { TerminalSudoPreferences.isEnabled(context) },
    private val orgPolicyDisabled: () -> Boolean = {
        EnterprisePolicyManager.readPolicy(context).disableTerminalSudo
    },
    private val confirmNonApt: () -> Boolean = { TerminalSudoPreferences.isConfirmNonApt(context) },
    private val promptApproval: (String, List<String>) -> Boolean = { cwd, argv ->
        ElevationPromptActivity.requestApproval(context, cwd, argv)
    },
    private val traceboxFileProvider: () -> File = { TraceboxBackend(context).traceboxFile },
    private val loaderFileProvider: () -> File = { TraceboxBackend(context).loaderFile },
) {
    fun authorize(
        flags: Int,
        cwd: String,
        argv: Array<String>,
        env: Array<String>,
    ): Array<String> {
        val cmdList = argv.toList()
        return when {
            orgPolicyDisabled() ->
                deny(CaracalProto.ELEVATE_STATUS_DISABLED, "sudo: disabled by organization policy")
            !policyEnabled() ->
                deny(CaracalProto.ELEVATE_STATUS_DISABLED, "sudo: disabled in Caracal Settings")
            cmdList.isEmpty() || cmdList.any { '\u0000' in it } || '\u0000' in cwd ->
                deny(CaracalProto.ELEVATE_STATUS_INVALID, "sudo: invalid command or working directory")
            confirmNonApt() && !isAptPackageCommand(cmdList) ->
                if ((flags and CaracalProto.ELEVATE_FLAG_NON_INTERACTIVE) != 0) {
                    deny(
                        CaracalProto.ELEVATE_STATUS_DENIED,
                        "sudo: confirmation required for non-APT command (-n specified)",
                    )
                } else if (!promptApproval(cwd, cmdList)) {
                    deny(CaracalProto.ELEVATE_STATUS_DENIED, "sudo: authorization denied")
                } else {
                    allowResponse(cwd, cmdList, env.toList())
                }
            else -> allowResponse(cwd, cmdList, env.toList())
        }
    }

    private fun allowResponse(
        cwd: String,
        argv: List<String>,
        rawEnv: List<String>,
    ): Array<String> {
        val rootfsDir = File(context.filesDir, "rootfs")
        val binds = buildAdminBinds(context, rootfsDir)
        val traceboxArgv =
            buildTraceboxAdminArgv(
                traceboxFile = traceboxFileProvider(),
                loaderFile = loaderFileProvider(),
                rootfsDir = rootfsDir,
                cwd = cwd,
                binds = binds,
                command = argv,
            )
        val adminEnv = buildSanitizedAdminEnv(rawEnv)
        return buildList {
            add("ALLOW")
            add(traceboxArgv.size.toString())
            addAll(traceboxArgv)
            addAll(adminEnv)
        }
            .toTypedArray()
    }

    companion object {
        private val APT_BASE_NAMES = setOf("apt", "apt-get", "dpkg", "apt-cache", "caracal-apt")
        private val ALLOWED_FORWARD_PREFIXES = listOf("LC_", "CARACAL_")
        private val ALLOWED_FORWARD_KEYS =
            setOf("TERM", "COLORTERM", "LANG", "WAYLAND_DISPLAY", "DISPLAY", "XDG_RUNTIME_DIR")

        internal fun isAptPackageCommand(argv: List<String>): Boolean {
            val first = argv.firstOrNull()?.trim().orEmpty()
            if (first.isEmpty()) return false
            val base = first.substringAfterLast('/')
            return base in APT_BASE_NAMES
        }

        internal fun buildTraceboxAdminArgv(
            traceboxFile: File,
            loaderFile: File,
            rootfsDir: File,
            cwd: String,
            binds: List<Pair<String, String>>,
            command: List<String>,
        ): List<String> = buildList {
            add(traceboxFile.absolutePath)
            add("-r")
            add(rootfsDir.absolutePath)
            add("-l")
            add(loaderFile.absolutePath)
            add("-0")
            add("--landlock-profile")
            add("admin")
            add("--anon-exec")
            val safeCwd = if (cwd.startsWith("/")) cwd else "/"
            add("-w")
            add(safeCwd)
            for ((host, guest) in binds) {
                add("-b")
                add("$host:$guest")
            }
            add("--")
            addAll(command)
        }

        internal fun buildSanitizedAdminEnv(rawEnv: List<String>): List<String> {
            val map = LinkedHashMap<String, String>()
            map["PATH"] = MainActivity.GUEST_PATH
            map["HOME"] = "/root"
            map["USER"] = "root"
            map["LOGNAME"] = "root"
            map["TMPDIR"] = "/tmp"
            map["TEMP"] = "/tmp"
            map["TMP"] = "/tmp"
            map["XZ_OPT"] = "-T1"
            map["ZSTD_NBTHREADS"] = "1"
            for (entry in rawEnv) {
                val eq = entry.indexOf('=')
                if (eq <= 0 || '\u0000' in entry) continue
                val key = entry.substring(0, eq)
                val value = entry.substring(eq + 1)
                val safe = key in ALLOWED_FORWARD_KEYS || ALLOWED_FORWARD_PREFIXES.any { key.startsWith(it) }
                if (safe && key !in map) {
                    map[key] = value
                }
            }
            return map.entries.map { "${it.key}=${it.value}" }
        }

        private fun buildAdminBinds(context: Context, rootfsDir: File): List<Pair<String, String>> =
            buildList {
                if (RootfsSlotManager.hasExternalHome(context.filesDir)) {
                    val extHome = RootfsSlotManager.resolveUserHomeDir(context.filesDir)
                    add(extHome.absolutePath to SubsystemMigrator.DEFAULT_HOME)
                }
                if (HostDnsResolver.shouldBindDynamicResolv(rootfsDir)) {
                    val hostResolv = File(context.filesDir, "run/resolv.conf")
                    val synced = HostDnsResolver.syncResolvConf(context, hostResolv)
                    add(synced.absolutePath to "/etc/resolv.conf:ro")
                }
                val hostFonts = File("/system/fonts")
                if (hostFonts.isDirectory) {
                    add(hostFonts.absolutePath to "/usr/local/share/fonts/android:ro")
                }
                val procDir = File(context.filesDir, "run/proc")
                if (procDir.isDirectory) {
                    add(procDir.absolutePath to "/run/caracal-host/proc:ro")
                }
            }

        private fun deny(status: Int, message: String): Array<String> =
            arrayOf("DENY", status.toString(), message)
    }
}
