package dev.caracal.app

import android.content.Context
import android.system.ErrnoException
import android.system.Os
import dev.caracal.backend.api.BackendTier
import dev.caracal.backend.api.RuntimeBackend
import dev.caracal.backend.api.SpawnSpec
import dev.caracal.backend.tracebox.RootfsProvisioner
import dev.caracal.protocol.CaracalBridgesNative
import java.io.File
import java.io.IOException

internal class BackendsDemoRunner(
    private val context: Context,
    private val log: (String) -> Unit,
) {
    fun run(): Boolean {
        val bridgeManager = CaracalBridgeManager(context, log = log)
        var bridgesStarted = false
        var passed = false
        try {
            val selector = BackendSelector(context)
            val tiersOk = verifyProbes(selector)
            val selected = selector.selectBest()
            val execOk = verifySelectedExec(selected)
            val turnipOk = verifyTurnipToggle()
            val sessionDir = CaracalHostService.sessionDir(context)
            val capsDir = File(context.filesDir, "run/caps")
            CaracalHostService.start(context)
            val startRc = CaracalBridgesNative.nativeStartBridges(capsDir.absolutePath, bridgeManager)
            bridgesStarted = startRc == 0
            log("Backends: nativeStartBridges rc=$startRc capsDir=${capsDir.absolutePath}")
            val bridgesOk = bridgesStarted || startRc == EALREADY_RC
            val permsOk = bridgesOk && verifySocketPermissions(sessionDir, capsDir)
            passed = logOutcome(selected, tiersOk, execOk, turnipOk, permsOk)
        } catch (e: IOException) {
            log("CARACAL_BACKENDS_FAIL io=${e.message}")
        } catch (e: IllegalStateException) {
            log("CARACAL_BACKENDS_FAIL state=${e.message}")
        } catch (e: InterruptedException) {
            Thread.currentThread().interrupt()
            log("CARACAL_BACKENDS_FAIL interrupted=${e.message}")
        } catch (e: SecurityException) {
            log("CARACAL_BACKENDS_FAIL security=${e.message}")
        } catch (e: ErrnoException) {
            log("CARACAL_BACKENDS_FAIL errno=${e.message}")
        } catch (e: UnsatisfiedLinkError) {
            log("CARACAL_BACKENDS_FAIL jni=${e.message}")
        } finally {
            if (bridgesStarted) {
                CaracalBridgesNative.nativeStopBridges()
            }
        }
        return passed
    }

    private fun verifyProbes(selector: BackendSelector): Boolean {
        val tiers = selector.probeAll()
        tiers.forEach { cap ->
            log(
                "Backends: tier=${cap.tier} available=${cap.available} abi=${cap.abi} " +
                    "pageSize=${cap.pageSizeBytes} landlockAbi=${cap.landlockAbi} note=${cap.note}",
            )
        }
        val expectedCount = tiers.size == EXPECTED_TIER_COUNT
        val traceboxReady = tiers.any { it.tier == BackendTier.TRACEBOX && it.available }
        return expectedCount && traceboxReady
    }

    private fun verifySelectedExec(selected: RuntimeBackend): Boolean {
        val rootfs = File(context.filesDir, "rootfs")
        if (!ensureRootfs(rootfs)) {
            log("Backends: missing rootfs at ${rootfs.absolutePath}")
            return false
        }
        val result =
            selected.runCommand(
                SpawnSpec(
                    rootfsPath = rootfs.absolutePath,
                    command = listOf("/bin/echo", ECHO_MARKER),
                    env = mapOf("PATH" to MainActivity.GUEST_PATH, "HOME" to "/root"),
                ),
            )
        log("Backends: selected=${selected.tier} exit=${result.exitCode} out='${result.output.trim()}'")
        return result.exitCode == 0 && result.output.contains(ECHO_MARKER)
    }

    private fun verifyTurnipToggle(): Boolean {
        val defaultVal = BackendSelector.isTurnipEnabled(context)
        BackendSelector.setTurnipEnabled(context, true)
        val enabledVal = BackendSelector.isTurnipEnabled(context)
        BackendSelector.setTurnipEnabled(context, false)
        val resetVal = BackendSelector.isTurnipEnabled(context)
        val ok = !defaultVal && enabledVal && !resetVal
        log("Backends: turnip default=$defaultVal enabled=$enabledVal reset=$resetVal ok=$ok")
        return ok
    }

    private fun verifySocketPermissions(sessionDir: File, capsDir: File): Boolean {
        val ctrlSock = File(sessionDir, "ctrl.sock")
        val cameraSock = File(capsDir, "camera.sock")
        val ready = awaitCondition(SOCKET_TIMEOUT_MS) { ctrlSock.exists() && cameraSock.exists() }
        if (!ready) {
            log("Backends: socket wait timeout ctrl=${ctrlSock.exists()} camera=${cameraSock.exists()}")
            return false
        }
        val sessionOk = checkMode(sessionDir, DIR_MODE_0700, "run/session")
        val capsOk = checkMode(capsDir, DIR_MODE_0700, "run/caps")
        val ctrlOk = checkMode(ctrlSock, SOCK_MODE_0600, "ctrl.sock")
        val cameraOk = checkMode(cameraSock, SOCK_MODE_0600, "camera.sock")
        return sessionOk && capsOk && ctrlOk && cameraOk
    }

    private fun checkMode(path: File, expectedMode: Int, label: String): Boolean =
        try {
            val actual = Os.stat(path.absolutePath).st_mode and PERM_MASK
            val ok = actual == expectedMode
            val actualOct = actual.toString(OCTAL_RADIX).padStart(MODE_DIGITS, '0')
            val expectedOct = expectedMode.toString(OCTAL_RADIX).padStart(MODE_DIGITS, '0')
            log("Backends: mode $label actual=$actualOct expected=$expectedOct ok=$ok")
            ok
        } catch (e: ErrnoException) {
            log("Backends: stat failed for $label (${path.absolutePath}): ${e.message}")
            false
        }

    private fun logOutcome(
        selected: RuntimeBackend,
        tiersOk: Boolean,
        execOk: Boolean,
        turnipOk: Boolean,
        permsOk: Boolean,
    ): Boolean {
        val allPassed = listOf(tiersOk, execOk, turnipOk, permsOk).all { it }
        if (allPassed) {
            log(
                "CARACAL_BACKENDS_PASS selected=${selected.tier} tiers=4/4 turnipDefault=false " +
                    "dirMode=0700 sockMode=0600",
            )
        } else {
            log(
                "CARACAL_BACKENDS_FAIL selected=${selected.tier} tiersOk=$tiersOk execOk=$execOk " +
                    "turnipOk=$turnipOk permsOk=$permsOk",
            )
        }
        return allPassed
    }

    private fun ensureRootfs(rootfs: File): Boolean {
        val stagedTar = File(context.filesDir, "rootfs.tar.gz")
        return when {
            File(rootfs, "etc/debian_version").isFile -> true
            stagedTar.isFile -> {
                log("Backends: extracting rootfs from ${stagedTar.absolutePath}...")
                val stats = RootfsProvisioner.extractTarGz(stagedTar, rootfs)
                RootfsProvisioner.applyGuestOverlay(context, rootfs)
                log("Backends: rootfs extracted files=${stats.files} symlinks=${stats.symlinks}")
                true
            }
            else -> false
        }
    }

    private fun awaitCondition(timeoutMs: Long, predicate: () -> Boolean): Boolean {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadline) {
            if (predicate()) return true
            Thread.sleep(POLL_INTERVAL_MS)
        }
        return predicate()
    }

    companion object {
        private const val EXPECTED_TIER_COUNT = 4
        private const val EALREADY_RC = -114
        private const val SOCKET_TIMEOUT_MS = 5_000L
        private const val POLL_INTERVAL_MS = 50L
        private const val PERM_MASK = 0x1FF
        private const val DIR_MODE_0700 = 0x1C0
        private const val SOCK_MODE_0600 = 0x180
        private const val OCTAL_RADIX = 8
        private const val MODE_DIGITS = 4
        private const val ECHO_MARKER = "backend-tier-ok"
    }
}
