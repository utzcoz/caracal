package dev.caracal.backend.avf

import dev.caracal.backend.api.BackendTier
import dev.caracal.backend.api.ExecResult
import dev.caracal.backend.api.SpawnSpec
import java.nio.ByteBuffer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class AvfBackendTest {
    @Test
    fun encodeAndDecodeExecRequestRoundtripsAllFields() {
        val spec =
            SpawnSpec(
                rootfsPath = "/data/user/0/dev.caracal/files/rootfs",
                command = listOf("/bin/sh", "-c", "echo hello world"),
                workingDir = "/home/guest",
                bindMounts = listOf("/sdcard/work" to "/mnt/work", "/tmp/x" to "/mnt/x"),
                fakeRoot = false,
                anonExec = true,
                env = linkedMapOf("TERM" to "xterm-256color", "LANG" to "C.UTF-8"),
            )
        val encoded = VsockFrameCodec.encodeExecRequest(spec)
        val header = ByteBuffer.wrap(encoded)
        assertEquals(VsockFrameCodec.FRAME_MAGIC, header.getInt())
        assertEquals(VsockFrameCodec.FRAME_VERSION, header.getInt())
        assertEquals(spec, VsockFrameCodec.decodeExecRequest(encoded))
    }

    @Test
    fun encodeAndDecodeExecResultRoundtripsCleanly() {
        val expected = ExecResult(exitCode = 42, output = "line1\nline2\n")
        val encoded = VsockFrameCodec.encodeExecResult(expected)
        assertEquals(expected, VsockFrameCodec.decodeExecResult(encoded))
    }

    @Test
    fun decodeExecResultRejectsCorruptFrames() {
        val valid = VsockFrameCodec.encodeExecResult(ExecResult(exitCode = 0, output = "ok"))

        assertThrows(IllegalArgumentException::class.java) { VsockFrameCodec.decodeExecResult(ByteArray(0)) }
        assertThrows(IllegalArgumentException::class.java) {
            VsockFrameCodec.decodeExecResult(valid.copyOf(6))
        }

        val badMagic = valid.copyOf()
        badMagic[0] = 0x00
        assertThrows(IllegalArgumentException::class.java) { VsockFrameCodec.decodeExecResult(badMagic) }

        val badVersion = valid.copyOf()
        badVersion[7] = 99
        assertThrows(IllegalArgumentException::class.java) { VsockFrameCodec.decodeExecResult(badVersion) }

        val hugeLength =
            ByteBuffer.allocate(16).putInt(VsockFrameCodec.FRAME_MAGIC).putInt(1).putInt(0).putInt(99999)
        assertThrows(IllegalArgumentException::class.java) {
            VsockFrameCodec.decodeExecResult(hugeLength.array())
        }

        val trailing = valid + byteArrayOf(0x01)
        assertThrows(IllegalArgumentException::class.java) { VsockFrameCodec.decodeExecResult(trailing) }
    }

    @Test
    fun runCommandWithoutTransportReturnsDisconnectedError() {
        val backend = AvfBackend()
        val spec = SpawnSpec(rootfsPath = "/rootfs", command = listOf("/bin/true"))
        val result = backend.runCommand(spec)
        assertEquals(BackendTier.AVF, backend.tier)
        assertEquals(-1, result.exitCode)
        assertEquals("AVF vsock transport not connected", result.output)
    }

    @Test
    fun runCommandWithMockTransportDecodesResponseAndSendsEncodedSpec() {
        val spec =
            SpawnSpec(
                rootfsPath = "/rootfs",
                command = listOf("/bin/echo", "hi"),
                workingDir = "/work",
                env = mapOf("FOO" to "bar"),
                bindMounts = listOf("/host" to "/guest"),
            )
        var capturedRequest: SpawnSpec? = null
        val transport =
            object : VsockTransport {
                override fun execute(payload: ByteArray): ByteArray {
                    capturedRequest = VsockFrameCodec.decodeExecRequest(payload)
                    return VsockFrameCodec.encodeExecResult(ExecResult(exitCode = 0, output = "hi\n"))
                }
            }
        val result = AvfBackend(transport = transport).runCommand(spec)
        assertEquals(spec, capturedRequest)
        assertEquals(ExecResult(exitCode = 0, output = "hi\n"), result)
    }

    @Test
    fun runCommandHandlesNullAndMalformedTransportResponses() {
        val spec = SpawnSpec(rootfsPath = "/rootfs", command = listOf("/bin/true"))
        val nullTransport =
            object : VsockTransport {
                override fun execute(payload: ByteArray): ByteArray? = null
            }
        val nullResult = AvfBackend(transport = nullTransport).runCommand(spec)
        assertEquals(-1, nullResult.exitCode)
        assertTrue(nullResult.output.contains("no response"))

        val corruptTransport =
            object : VsockTransport {
                override fun execute(payload: ByteArray): ByteArray = byteArrayOf(1, 2, 3, 4)
            }
        val corruptResult = AvfBackend(transport = corruptTransport).runCommand(spec)
        assertEquals(-1, corruptResult.exitCode)
        assertTrue(corruptResult.output.contains("Invalid AVF response frame"))
    }
}
