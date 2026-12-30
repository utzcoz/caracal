package dev.caracal.app

import android.content.Context
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import dev.caracal.backend.api.SpawnSpec
import dev.caracal.backend.tracebox.RootfsProvisioner
import dev.caracal.backend.tracebox.RootfsSlotManager
import dev.caracal.backend.tracebox.TraceboxBackend
import dev.caracal.protocol.CaracalBridgesNative
import dev.caracal.protocol.CaracalHostNative
import dev.caracal.protocol.GuestPtyNative
import dev.caracal.protocol.PtySession
import java.io.File
import java.io.IOException
import java.util.concurrent.TimeUnit
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class CaracalGuestE2eInstrumentationTest {
    private lateinit var context: Context
    private lateinit var backend: TraceboxBackend
    private lateinit var rootfs: File
    private lateinit var ipcTmp: File

    @Before
    fun setUp() {
        context = InstrumentationRegistry.getInstrumentation().targetContext
        backend = TraceboxBackend(context)
        rootfs = File(context.filesDir, "rootfs")
        ipcTmp = File(context.filesDir, "guest-tmp").apply { mkdirs() }
        val stagedTar = File(context.filesDir, "rootfs.tar.gz")
        if (!File(rootfs, "etc/debian_version").isFile && stagedTar.isFile) {
            RootfsProvisioner.extractTarGz(stagedTar, rootfs)
            RootfsProvisioner.applyGuestOverlay(context, rootfs)
        }
        assumeTrue(
            "Debian 13 rootfs not staged in ${rootfs.absolutePath}",
            File(rootfs, "etc/debian_version").isFile,
        )
    }

    @Test
    fun guestDebian13ExecFakeRootPipeAndAptWrappers() {
        val echo = runGuest(listOf("/bin/echo", "e2e-echo-ok"))
        assertEquals(0, echo.exitCode)
        assertTrue(echo.output.contains("e2e-echo-ok"))

        val sys = runGuest(listOf("/bin/sh", "-c", "uname -m && id -u && cat /etc/debian_version"))
        assertEquals(0, sys.exitCode)
        assertTrue(sys.output.lines().any { it.trim() == "0" })
        assertTrue(sys.output.lines().any { it.trim().startsWith("13") })

        val pipe = runGuest(listOf("/bin/sh", "-c", "/bin/echo caracal | /usr/bin/tr a A"))
        assertEquals(0, pipe.exitCode)
        assertTrue(pipe.output.contains("cArAcAl"))

        assertEquals(0, runGuest(listOf("/usr/bin/dpkg", "--version")).exitCode)
        assertEquals(0, runGuest(listOf("/usr/bin/apt-get", "--version")).exitCode)
        assertEquals(101, runGuest(listOf("/usr/sbin/policy-rc.d")).exitCode)

        val sudoRes = runGuest(listOf("/usr/local/bin/sudo", "/usr/bin/id", "-u"))
        assertEquals("sudo output: ${sudoRes.output}", 0, sudoRes.exitCode)
        assertTrue("Expected uid 0 in: ${sudoRes.output}", sudoRes.output.lines().any { it.trim() == "0" })
    }

    @Test
    fun guestPtyRunsDebian13Shell() {
        val argv =
            baseTraceboxArgs() +
                listOf(
                    "-b",
                    "${ipcTmp.absolutePath}:/tmp",
                    "--",
                    "/bin/sh",
                    "-c",
                    "echo pty-debian-ok && id -u",
                )
        val env = mapOf("PATH" to MainActivity.GUEST_PATH, "HOME" to "/root", "TERM" to "xterm-256color")
        val session = GuestPtyNative.spawn(argv, env, cols = 80, rows = 24)
        assertNotNull(session)
        requireNotNull(session).use {
            val output = readPtyOutput(it)
            assertEquals(0, it.waitForExit())
            assertTrue("Unexpected PTY output: '$output'", output.contains("pty-debian-ok"))
            assertTrue("Expected fake root uid 0 in '$output'", output.contains("0"))
        }
    }

    @Test
    fun guestSysvIpcShimAndCompatPass() {
        val shim =
            runGuest(
                listOf(
                    "/usr/bin/env",
                    "CARACAL_IPC_DIR=/tmp",
                    "/usr/local/bin/test_shim",
                ),
            )
        assertEquals("shim output: ${shim.output}", 0, shim.exitCode)
        assertTrue(shim.output.contains("shim SysV IPC test PASS"))

        val compat =
            runGuest(
                listOf(
                    "/usr/bin/env",
                    "CARACAL_IPC_DIR=/tmp",
                    "/usr/local/bin/test_compat",
                ),
            )
        assertEquals("compat output: ${compat.output}", 0, compat.exitCode)
        assertTrue(compat.output.contains("compat pthread+dlopen+shm PASS"))
    }

    @Test
    fun guestWaylandCompositorPresentsFramesToBroker() {
        val sessionDir = CaracalHostService.sessionDir(context).apply { mkdirs() }
        val xdgDir = CaracalHostService.xdgDir(context).apply { mkdirs() }
        val compBin = resolveGuestBinary("caracal-compositor")
        val clientBin = resolveGuestBinary("test_wl_client")
        var compProc: Process? = null
        var clientProc: Process? = null
        try {
            assertTrue(startBroker(sessionDir))
            compProc = startSessionGuest(sessionDir, xdgDir, compBin, emptyMap())
            assertTrue(awaitCondition(BROKER_TIMEOUT_MS) { CaracalHostNative.nativeIsCtrlConnected() })
            clientProc =
                startSessionGuest(sessionDir, xdgDir, clientBin, mapOf("CARACAL_DEMO_MAX_FRAMES" to "60"))

            var token = 0L
            var frames = 0L
            var pixel = 0
            awaitCondition(FRAME_TIMEOUT_MS) {
                if (token == 0L) token = CaracalHostService.firstWindowToken() ?: 0L
                if (token != 0L) {
                    frames = CaracalHostNative.nativeGetFrameCount(token)
                    pixel = CaracalHostNative.nativeGetLastPixelRgba(token)
                }
                token != 0L && frames >= 5L
            }
            assertTrue("Expected window token", token != 0L)
            assertTrue("Expected >= 5 frames, got $frames", frames >= 5L)
            assertEquals(EXPECTED_PIXEL_RGBA, pixel)
        } finally {
            clientProc?.destroyForcibly()
            compProc?.destroyForcibly()
            awaitCondition(BROKER_TIMEOUT_MS) { !CaracalHostNative.nativeIsCtrlConnected() }
        }
    }

    @Test
    fun guestGpuProbeCommunicatesWithIsolatedGpuProcess() {
        val capsDir = File(context.filesDir, "run/caps").apply { mkdirs() }
        val sessionDir = CaracalHostService.sessionDir(context).apply { mkdirs() }
        val xdgDir = CaracalHostService.xdgDir(context).apply { mkdirs() }
        val gpuBridge = CaracalGpuBridge(context) {}
        try {
            assertTrue(gpuBridge.bind())
            assertTrue(gpuBridge.awaitConnected(BROKER_TIMEOUT_MS))
            val probeBin = resolveGuestBinary("caracal-gpu-probe")
            val args =
                baseTraceboxArgs() +
                    listOf(
                        "-b",
                        "${capsDir.absolutePath}:$GUEST_CAPS_DIR",
                        "-b",
                        "${sessionDir.absolutePath}:/run/caracal-host/session",
                        "-b",
                        "${xdgDir.absolutePath}:/run/xdg",
                        "--",
                        probeBin,
                    )
            val pb = ProcessBuilder(args).redirectErrorStream(true)
            pb.environment()
                .putAll(
                    mapOf(
                        "PATH" to MainActivity.GUEST_PATH,
                        "HOME" to "/root",
                        "LD_LIBRARY_PATH" to "/usr/local/lib",
                        "CARACAL_HOST_DIR" to "/run/caracal-host/session",
                        "XDG_RUNTIME_DIR" to "/run/xdg",
                    ),
                )
            val proc = pb.start()
            val out = proc.inputStream.bufferedReader().readText()
            assertTrue(proc.waitFor(GUEST_TIMEOUT_SECONDS, TimeUnit.SECONDS))
            assertEquals("gpu probe output: $out", 0, proc.exitValue())
            assertTrue("Missing pass marker in: $out", out.contains("CARACAL_GPU_PROBE_PASS"))
            assertTrue("Expected GPU RPC requests > 0", gpuBridge.getRequestCount() > 0L)
        } finally {
            gpuBridge.unbind()
        }
    }

    @Test
    fun guestLateBindReadOnlyAndV4l2CameraTeardown() {
        val capsDir = File(context.filesDir, "run/caps").apply { mkdirs() }
        val bridgeManager = CaracalBridgeManager(context) {}
        val startRc = CaracalBridgesNative.nativeStartBridges(capsDir.absolutePath, bridgeManager)
        val started = startRc == 0
        assertTrue("nativeStartBridges rc=$startRc", started || startRc == EALREADY_RC)
        try {
            verifyReadOnlyLateBind(capsDir)
            verifyV4l2CameraTeardown(capsDir)
        } finally {
            if (started) {
                CaracalBridgesNative.nativeStopBridges()
            }
        }
    }

    private fun verifyReadOnlyLateBind(capsDir: File) {
        val hostDir = File(context.filesDir, "tmp/e2e-late-bind").apply { mkdirs() }
        File(hostDir, "hello.txt").writeText("ro-bind-ok", Charsets.UTF_8)
        val lateSock = File(capsDir, "late_binds.sock")
        val script =
            "i=0; while [ \$i -lt 50 ]; do if [ -f $GUEST_LATE_BIND_PATH/hello.txt ]; then " +
                "cat $GUEST_LATE_BIND_PATH/hello.txt; " +
                "if echo nope > $GUEST_LATE_BIND_PATH/write.txt 2>/dev/null; then exit 2; fi; " +
                "echo WRITE_DENIED; exit 0; fi; sleep 0.1; i=\$((i+1)); done; exit 1"
        val args =
            baseTraceboxArgs() +
                listOf("-b", "${capsDir.absolutePath}:$GUEST_CAPS_DIR", "--", "/bin/sh", "-c", script)
        val pb = ProcessBuilder(args).redirectErrorStream(true)
        pb.environment()
            .putAll(
                mapOf(
                    "PATH" to MainActivity.GUEST_PATH,
                    "HOME" to "/root",
                    "CARACAL_LATE_BINDS_SOCK" to lateSock.absolutePath,
                ),
            )
        val proc = pb.start()
        val addRc = awaitLateBindAdd(lateSock.absolutePath, hostDir.absolutePath)
        val out = proc.inputStream.bufferedReader().readText()
        assertTrue(proc.waitFor(GUEST_TIMEOUT_SECONDS, TimeUnit.SECONDS))
        SafMountManager.sendLateBind(
            lateSock.absolutePath,
            false,
            hostDir.absolutePath,
            GUEST_LATE_BIND_PATH,
            true,
        )
        assertEquals(0, addRc)
        assertEquals("late-bind output: $out", 0, proc.exitValue())
        assertTrue(out.contains("ro-bind-ok"))
        assertTrue(out.contains("WRITE_DENIED"))
    }

    private fun verifyV4l2CameraTeardown(capsDir: File) {
        val bin = resolveGuestBinary("test_v4l2_bridge")
        val args =
            baseTraceboxArgs() +
                listOf(
                    "-b",
                    "${capsDir.absolutePath}:$GUEST_CAPS_DIR",
                    "--",
                    "/usr/bin/env",
                    "CARACAL_CAPS_DIR=$GUEST_CAPS_DIR",
                    bin,
                    "--socket",
                    "$GUEST_CAPS_DIR/camera.sock",
                )
        val pb = ProcessBuilder(args).redirectErrorStream(true)
        pb.environment().putAll(mapOf("PATH" to MainActivity.GUEST_PATH, "HOME" to "/root"))
        val proc = pb.start()
        val out = proc.inputStream.bufferedReader().readText()
        assertTrue(proc.waitFor(GUEST_TIMEOUT_SECONDS, TimeUnit.SECONDS))
        assertEquals("v4l2 output: $out", 0, proc.exitValue())
        assertTrue(out.contains("CARACAL_V4L2_PASS") || out.contains("V4L2_BRIDGE_TEST_PASS"))
        assertTrue(awaitCondition(2_000L) { CaracalBridgesNative.nativeGetActiveCameraClients() == 0 })
    }

    @Test
    fun guestUserSudoElevatesViaBroker() {
        val capsDir = File(context.filesDir, "run/caps").apply { mkdirs() }
        val bridgeManager = CaracalBridgeManager(context) {}
        val startRc = CaracalBridgesNative.nativeStartBridges(capsDir.absolutePath, bridgeManager)
        val started = startRc == 0
        assertTrue("nativeStartBridges rc=$startRc", started || startRc == EALREADY_RC)
        val priorPolicy = TerminalSudoPreferences.readPolicy(context)
        try {
            TerminalSudoPreferences.setEnabled(context, true)
            TerminalSudoPreferences.setConfirmNonApt(context, false)
            val elevateSock = File(capsDir, "elevate.sock")
            assertTrue("Missing elevate.sock at ${elevateSock.absolutePath}", elevateSock.exists())

            val allowRes =
                runUserWithElevate(
                    elevateSock,
                    listOf(
                        "/bin/sh",
                        "-c",
                        "echo user=\$(id -u) && echo root=\$(/usr/local/bin/sudo /usr/bin/id -u)",
                    ),
                )
            assertEquals("sudo allow output: ${allowRes.second}", 0, allowRes.first)
            assertTrue("Expected user=1000 in: ${allowRes.second}", allowRes.second.contains("user=1000"))
            assertTrue("Expected root=0 in: ${allowRes.second}", allowRes.second.contains("root=0"))

            TerminalSudoPreferences.setConfirmNonApt(context, true)
            val denyRes =
                runUserWithElevate(elevateSock, listOf("/usr/local/bin/sudo", "-n", "/usr/bin/id", "-u"))
            assertTrue("Expected non-zero exit for denied sudo -n, got ${denyRes.first}", denyRes.first != 0)
            val lower = denyRes.second.lowercase()
            assertTrue(
                "Expected denied/confirmation message in: ${denyRes.second}",
                lower.contains("denied") || lower.contains("confirmation"),
            )
        } finally {
            TerminalSudoPreferences.setEnabled(context, priorPolicy.enabled)
            TerminalSudoPreferences.setConfirmNonApt(context, priorPolicy.confirmNonApt)
            if (started) {
                CaracalBridgesNative.nativeStopBridges()
            }
        }
    }

    private fun runUserWithElevate(elevateSock: File, command: List<String>): Pair<Int, String> {
        val args = buildList {
            add(backend.traceboxFile.absolutePath)
            add("-r")
            add(rootfs.absolutePath)
            add("-l")
            add(backend.loaderFile.absolutePath)
            add("--uid")
            add("1000")
            add("--gid")
            add("1000")
            add("--landlock-profile")
            add("user")
            add("--anon-exec")
            if (RootfsSlotManager.hasExternalHome(context.filesDir)) {
                val extHome = RootfsSlotManager.resolveUserHomeDir(context.filesDir)
                add("-b")
                add("${extHome.absolutePath}:/home/caracal")
            }
            add("-b")
            add("${elevateSock.absolutePath}:$GUEST_CAPS_DIR/elevate.sock")
            add("--")
            addAll(command)
        }
        val pb = ProcessBuilder(args).redirectErrorStream(true)
        pb.environment()
            .putAll(
                mapOf(
                    "PATH" to MainActivity.GUEST_PATH,
                    "HOME" to "/home/caracal",
                    "CARACAL_CAPS_DIR" to GUEST_CAPS_DIR,
                ),
            )
        val proc = pb.start()
        val out = proc.inputStream.bufferedReader().readText()
        assertTrue(proc.waitFor(GUEST_TIMEOUT_SECONDS, TimeUnit.SECONDS))
        return proc.exitValue() to out
    }

    private fun runGuest(command: List<String>) =
        backend.runCommand(
            SpawnSpec(
                rootfsPath = rootfs.absolutePath,
                command = command,
                bindMounts = listOf(ipcTmp.absolutePath to "/tmp"),
                fakeRoot = true,
                anonExec = true,
                env = mapOf("PATH" to MainActivity.GUEST_PATH, "HOME" to "/root"),
            ),
        )

    private fun baseTraceboxArgs(): List<String> =
        listOf(
            backend.traceboxFile.absolutePath,
            "-r",
            rootfs.absolutePath,
            "-l",
            backend.loaderFile.absolutePath,
            "-0",
            "--anon-exec",
        )

    private fun startBroker(sessionDir: File): Boolean {
        val ctrlSock = File(sessionDir, "ctrl.sock")
        CaracalHostService.start(context)
        return awaitCondition(BROKER_TIMEOUT_MS) { ctrlSock.exists() && CaracalHostService.isRunning() }
    }

    private fun startSessionGuest(
        sessionDir: File,
        xdgDir: File,
        guestBin: String,
        extraEnv: Map<String, String>,
    ): Process {
        val args =
            baseTraceboxArgs() +
                listOf(
                    "-b",
                    "${sessionDir.absolutePath}:/run/caracal-host/session",
                    "-b",
                    "${xdgDir.absolutePath}:/run/xdg",
                    "--",
                    guestBin,
                )
        val pb =
            ProcessBuilder(args)
                .redirectInput(ProcessBuilder.Redirect.from(File("/dev/null")))
                .redirectErrorStream(true)
        pb.environment()
            .putAll(
                mapOf(
                    "PATH" to MainActivity.GUEST_PATH,
                    "HOME" to "/root",
                    "LD_LIBRARY_PATH" to "/usr/local/lib",
                    "CARACAL_HOST_DIR" to "/run/caracal-host/session",
                    "XDG_RUNTIME_DIR" to "/run/xdg",
                    "WAYLAND_DISPLAY" to "wayland-0",
                ) + extraEnv,
            )
        return pb.start().also { proc ->
            Thread {
                runCatching { proc.inputStream.bufferedReader().useLines { lines -> lines.forEach { _ -> } } }
            }
                .apply {
                    isDaemon = true
                    start()
                }
        }
    }

    private fun resolveGuestBinary(name: String): String =
        listOf("/usr/local/bin/$name", "/usr/bin/$name").firstOrNull {
            File(rootfs, it.removePrefix("/")).exists()
        } ?: error("Missing guest binary $name in ${rootfs.absolutePath}")

    private fun awaitLateBindAdd(sockPath: String, hostPath: String): Int {
        val deadline = System.currentTimeMillis() + 3_000L
        var lastRc = -1
        while (System.currentTimeMillis() < deadline && lastRc != 0) {
            lastRc = SafMountManager.sendLateBind(sockPath, true, hostPath, GUEST_LATE_BIND_PATH, true)
            if (lastRc != 0) Thread.sleep(100L)
        }
        return lastRc
    }

    private fun readPtyOutput(session: PtySession): String {
        val sb = StringBuilder()
        val buf = ByteArray(4096)
        try {
            while (true) {
                val n = session.inputStream.read(buf)
                if (n <= 0) break
                sb.append(String(buf, 0, n, Charsets.UTF_8))
            }
        } catch (_: IOException) {
            // EIO on PTY master EOF is expected once the slave closes.
        }
        return sb.toString()
    }

    private fun awaitCondition(timeoutMs: Long, predicate: () -> Boolean): Boolean {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadline) {
            if (predicate()) return true
            Thread.sleep(50L)
        }
        return predicate()
    }

    companion object {
        private const val BROKER_TIMEOUT_MS = 5_000L
        private const val FRAME_TIMEOUT_MS = 15_000L
        private const val GUEST_TIMEOUT_SECONDS = 15L
        private const val EALREADY_RC = -114
        private const val GUEST_CAPS_DIR = "/run/caracal-host/caps"
        private const val GUEST_LATE_BIND_PATH = "/mnt/live"
        private const val EXPECTED_PIXEL_RGBA = 0xFF112233.toInt()
    }
}
