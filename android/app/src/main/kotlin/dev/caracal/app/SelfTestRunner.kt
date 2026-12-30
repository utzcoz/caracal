package dev.caracal.app

import android.content.Context
import dev.caracal.backend.api.ExecResult
import dev.caracal.backend.api.SpawnSpec
import dev.caracal.backend.tracebox.RootfsProvisioner
import dev.caracal.backend.tracebox.TraceboxBackend
import java.io.File

internal class SelfTestRunner(
    private val context: Context,
    private val backend: TraceboxBackend,
    private val log: (String) -> Unit,
    private val runPty: (String) -> Pair<Int, String>,
) {
    fun run(): Boolean {
        val rootfs = File(context.filesDir, "rootfs")
        val ipcTmp = File(context.filesDir, "guest-tmp").apply { mkdirs() }
        var allOk = prepareRootfs(rootfs)

        if (!File(rootfs, "etc/debian_version").isFile) {
            log("CARACAL_SELFTEST_FAIL missing rootfs at ${rootfs.absolutePath}")
            return false
        }

        for ((name, cmd) in SELF_TEST_CHECKS) {
            val debugOnlyHelper = DEBUG_ONLY_HELPERS[name]
            if (debugOnlyHelper != null && !BuildConfig.DEBUG && !File(rootfs, debugOnlyHelper).exists()) {
                log("check[$name] skipped (debug-only helper not bundled in release build)")
                continue
            }
            val res =
                backend.runCommand(
                    SpawnSpec(
                        rootfsPath = rootfs.absolutePath,
                        command = cmd,
                        bindMounts = listOf(ipcTmp.absolutePath to "/tmp"),
                        fakeRoot = true,
                        anonExec = true,
                        env = mapOf("PATH" to MainActivity.GUEST_PATH, "HOME" to "/root"),
                    ),
                )
            log("check[$name] exit=${res.exitCode} out=${res.output.trim().replace("\n", " | ")}")
            if (CHECK_VERIFIERS[name]?.invoke(res) != true) allOk = false
        }

        val (ptyCode, ptyOut) = runPty("echo pty-ok && id -u")
        if (ptyCode != 0 || !ptyOut.contains("pty-ok") || !ptyOut.contains("0")) allOk = false

        if (allOk) {
            log(
                "CARACAL_SELFTEST_PASS all guest runtime checks (extract, overlay, PTY, Debian 13, compat) " +
                    "succeeded in untrusted_app",
            )
        } else {
            log("CARACAL_SELFTEST_FAIL one or more checks failed")
        }
        return allOk
    }

    private fun prepareRootfs(rootfs: File): Boolean {
        val stagedTar = File(context.filesDir, "rootfs.tar.gz")
        if (!stagedTar.isFile) {
            RootfsProvisioner.applyGuestOverlay(context, rootfs)
            return true
        }
        val stats = RootfsProvisioner.extractTarGz(stagedTar, rootfs)
        RootfsProvisioner.applyGuestOverlay(context, rootfs)
        val perlOk = File(rootfs, "usr/bin/perl").exists()
        val aptConfOk = File(rootfs, "etc/apt/apt.conf.d/99caracal-rootless").isFile
        log(
            "check[extract] files=${stats.files} symlinks=${stats.symlinks} " +
                "hardlinksConverted=${stats.hardlinksConverted} perlExists=$perlOk aptConf=$aptConfOk",
        )
        return perlOk && aptConfOk && stats.files >= MIN_EXTRACTED_FILES
    }

    companion object {
        private const val MIN_EXTRACTED_FILES = 100
        private const val POLICY_RC_EXIT_CODE = 101

        private val DEBUG_ONLY_HELPERS: Map<String, String> =
            mapOf(
                "shim_ipc" to "usr/local/bin/test_shim",
                "compat" to "usr/local/bin/test_compat",
            )

        private val SELF_TEST_CHECKS: List<Pair<String, List<String>>> =
            listOf(
                "echo" to listOf("/bin/echo", "hello-caracal-android"),
                "sysinfo" to listOf("/bin/sh", "-c", "uname -m && id -u && cat /etc/debian_version"),
                "dpkg" to listOf("/usr/bin/dpkg", "--version"),
                "apt" to listOf("/usr/bin/apt-get", "--version"),
                "pipe" to listOf("/bin/sh", "-c", "/bin/echo caracal | /usr/bin/tr a A"),
                "policy_rc" to listOf("/usr/sbin/policy-rc.d"),
                "sudo_preload" to listOf("/usr/local/bin/sudo", "/bin/sh", "-c", "echo PRELOAD=\$LD_PRELOAD"),
                "shim_ipc" to
                    listOf(
                        "/usr/bin/env",
                        "LD_PRELOAD=/usr/local/lib/libcaracal_shim.so",
                        "CARACAL_IPC_DIR=/tmp",
                        "/usr/local/bin/test_shim",
                    ),
                "compat" to
                    listOf(
                        "/usr/bin/env",
                        "LD_PRELOAD=/usr/local/lib/libcaracal_shim.so",
                        "CARACAL_IPC_DIR=/tmp",
                        "/usr/local/bin/test_compat",
                    ),
            )

        private val CHECK_VERIFIERS: Map<String, (ExecResult) -> Boolean> =
            mapOf(
                "echo" to { it.exitCode == 0 && it.output.contains("hello-caracal-android") },
                "sysinfo" to
                    { res ->
                        res.exitCode == 0 &&
                            res.output.lines().any { it.trim() == "0" } &&
                            res.output.lines().any { it.trim().startsWith("13") }
                    },
                "dpkg" to { it.exitCode == 0 && it.output.contains("dpkg") },
                "apt" to { it.exitCode == 0 && it.output.contains("apt ") },
                "pipe" to { it.exitCode == 0 && it.output.contains("cArAcAl") },
                "policy_rc" to { it.exitCode == POLICY_RC_EXIT_CODE },
                "sudo_preload" to
                    {
                        it.exitCode == 0 && it.output.contains("PRELOAD=/usr/local/lib/libcaracal_shim.so")
                    },
                "shim_ipc" to { it.exitCode == 0 && it.output.contains("shim SysV IPC test PASS") },
                "compat" to { it.exitCode == 0 && it.output.contains("compat pthread+dlopen+shm PASS") },
            )
    }
}
