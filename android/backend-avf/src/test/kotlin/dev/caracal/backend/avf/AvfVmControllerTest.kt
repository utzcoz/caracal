package dev.caracal.backend.avf

import dev.caracal.backend.api.ExecResult
import dev.caracal.backend.api.SpawnSpec
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.DataInputStream
import java.io.File
import java.net.ServerSocket
import java.nio.ByteBuffer
import java.util.concurrent.TimeUnit
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test

class AvfVmControllerTest {
    private class FakeDriver(
        var apiAvailable: Boolean = true,
        var permissionGranted: Boolean = true,
        var startError: Throwable? = null,
        var transport: VsockTransport? = null,
    ) : AvfVmDriver {
        var startCalls = 0
        var stopCalls = 0

        override fun isApiAvailable(): Boolean = apiAvailable

        override fun hasManageVmPermission(): Boolean = permissionGranted

        override fun startVm(spec: AvfVmSpec): Result<Unit> {
            startCalls++
            val err = startError
            return if (err != null) Result.failure(err) else Result.success(Unit)
        }

        override fun stopVm() {
            stopCalls++
        }

        override fun openVsockTransport(port: Int): VsockTransport? = transport
    }

    @Test
    fun reportsUnavailableWhenApiOrPermissionMissing() {
        val noApi = AvfVmController(FakeDriver(apiAvailable = false))
        assertEquals(AvfVmState.UNAVAILABLE, noApi.status().state)
        assertEquals(AvfVmState.UNAVAILABLE, noApi.start().state)
        assertNull(noApi.ensureTransport())

        val noPerm = AvfVmController(FakeDriver(permissionGranted = false))
        assertEquals(AvfVmState.UNAVAILABLE, noPerm.status().state)
        assertEquals(AvfVmState.UNAVAILABLE, noPerm.start().state)
        assertNull(noPerm.ensureTransport())
    }

    @Test
    fun lifecycleTransitionsAndLazyStartInAvfBackend() {
        val mockTransport =
            object : VsockTransport {
                override fun execute(payload: ByteArray): ByteArray {
                    val req = VsockFrameCodec.decodeExecRequest(payload)
                    return VsockFrameCodec.encodeExecResult(
                        ExecResult(exitCode = 0, output = "vm:${req.command.joinToString(" ")}"),
                    )
                }
            }
        val driver = FakeDriver(transport = mockTransport)
        val controller = AvfVmController(driver)
        val backend = AvfBackend(vmController = controller)

        assertEquals(AvfVmState.STOPPED, backend.vmStatus().state)
        assertFalse(backend.probeVmReachability())

        val result = backend.runCommand(SpawnSpec(rootfsPath = "/rootfs", command = listOf("/bin/id")))
        assertEquals(1, driver.startCalls)
        assertEquals(AvfVmState.RUNNING, backend.vmStatus().state)
        assertTrue(backend.probeVmReachability())
        assertEquals(ExecResult(exitCode = 0, output = "vm:/bin/id"), result)

        backend.stopVm()
        assertEquals(1, driver.stopCalls)
        assertEquals(AvfVmState.STOPPED, backend.vmStatus().state)
        assertFalse(backend.probeVmReachability())
    }

    @Test
    fun startFailureTransitionsToErrorState() {
        val driver = FakeDriver(startError = IllegalStateException("kvm unavailable"))
        val controller = AvfVmController(driver)
        val status = controller.start()
        assertEquals(AvfVmState.ERROR, status.state)
        assertTrue(status.detail.contains("kvm unavailable"))
        assertNull(controller.ensureTransport())
    }

    @Test
    fun streamVsockTransportRoundTripsAndRejectsOversizedFrames() {
        val reqBytes = VsockFrameCodec.encodeExecRequest(SpawnSpec("/", listOf("true")))
        val respBytes = VsockFrameCodec.encodeExecResult(ExecResult(0, "stream-ok"))
        val inputBytes = ByteBuffer.allocate(4 + respBytes.size).putInt(respBytes.size).put(respBytes).array()
        val outBuf = ByteArrayOutputStream()
        val okTransport = StreamVsockTransport {
            VsockStreamPair(ByteArrayInputStream(inputBytes), outBuf)
        }
        val got = okTransport.execute(reqBytes)
        assertNotNull(got)
        assertEquals(ExecResult(0, "stream-ok"), VsockFrameCodec.decodeExecResult(got!!))

        val writtenIn = DataInputStream(ByteArrayInputStream(outBuf.toByteArray()))
        assertEquals(reqBytes.size, writtenIn.readInt())

        val badLen = ByteBuffer.allocate(4).putInt(TcpVsockTransport.MAX_WIRE_FRAME_BYTES + 1).array()
        val badTransport = StreamVsockTransport {
            VsockStreamPair(ByteArrayInputStream(badLen), ByteArrayOutputStream())
        }
        assertNull(badTransport.execute(reqBytes))

        val eofTransport = StreamVsockTransport {
            VsockStreamPair(ByteArrayInputStream(ByteArray(0)), ByteArrayOutputStream())
        }
        assertNull(eofTransport.execute(reqBytes))
    }

    @Test
    fun crossLanguageKotlinToRustAvfAgentRoundtrip() {
        val candidates =
            listOf(
                File("../build/host/caracal-avf-agent"),
                File("../../build/host/caracal-avf-agent"),
                File("build/host/caracal-avf-agent"),
            )
        val agentBin = candidates.firstOrNull { it.isFile && it.canExecute() }
        assumeTrue("caracal-avf-agent host binary not built", agentBin != null)

        val port = ServerSocket(0).use { it.localPort }
        val proc =
            ProcessBuilder(agentBin!!.absolutePath, "--listen", "127.0.0.1:$port", "--once")
                .redirectErrorStream(true)
                .start()
        try {
            val transport = TcpVsockTransport("127.0.0.1", port, timeoutMs = 2_000)
            val spec =
                SpawnSpec(
                    rootfsPath = "/",
                    workingDir = "/tmp",
                    command = listOf("/bin/sh", "-c", "printf 'kotlin-rust-avf-ok'"),
                    env = mapOf("CARACAL_E2E" to "1"),
                )
            val backend = AvfBackend(transport = transport)
            val deadline = System.currentTimeMillis() + 3_000L
            var result = ExecResult(exitCode = -1, output = "not started")
            while (System.currentTimeMillis() < deadline && proc.isAlive) {
                result = backend.runCommand(spec)
                if (result.exitCode == 0) break
                Thread.sleep(25)
            }
            assertTrue(proc.waitFor(5, TimeUnit.SECONDS))
            assertEquals(ExecResult(exitCode = 0, output = "kotlin-rust-avf-ok"), result)
        } finally {
            proc.destroyForcibly()
        }
    }
}
