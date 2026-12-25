package dev.caracal.backend.root

import dev.caracal.backend.api.BackendTier
import dev.caracal.backend.api.SpawnSpec
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class RootNsBackendTest {
    @Test
    fun probeCapabilitiesReportsUnavailableWhenNoSuExists() {
        val backend = RootNsBackend(suPaths = listOf("/nonexistent/su"), abiProvider = { "arm64-v8a" })
        val caps = backend.probeCapabilities()
        assertEquals(BackendTier.ROOT_NS, caps.tier)
        assertEquals("arm64-v8a", caps.abi)
        assertFalse(caps.available)
    }

    @Test
    fun probeCapabilitiesDetectsExecutableSuWithoutRunningIt() {
        val tempSu = File.createTempFile("fake-su-", ".bin")
        try {
            tempSu.setExecutable(true)
            val backend = RootNsBackend(suPaths = listOf(tempSu.absolutePath), abiProvider = { "arm64-v8a" })
            val caps = backend.probeCapabilities()
            assertTrue(caps.available)
            assertTrue(caps.note.contains(tempSu.absolutePath))
        } finally {
            tempSu.delete()
        }
    }

    @Test
    fun runCommandReturnsUnavailableWhenSuMissing() {
        val backend = RootNsBackend(suPaths = listOf("/nonexistent/su"), abiProvider = { "arm64-v8a" })
        val result = backend.runCommand(SpawnSpec(rootfsPath = "/rootfs", command = listOf("/bin/true")))
        assertEquals(-1, result.exitCode)
        assertEquals("Root su binary not available", result.output)
    }

    @Test
    fun buildNamespaceCommandIncludesUnshareMountsChrootEnvWorkDirAndCommand() {
        val backend = RootNsBackend()
        val spec =
            SpawnSpec(
                rootfsPath = "/data/rootfs",
                command = listOf("/bin/sh", "-c", "echo 'ok'"),
                workingDir = "/home/guest dir",
                bindMounts = listOf("/sdcard/src" to "/mnt/src", "/host/data" to "mnt/data"),
                env = linkedMapOf("FOO" to "bar baz", "QUOTE" to "a'b"),
            )
        val cmd = backend.buildNamespaceCommand(spec)
        assertEquals(
            listOf("unshare", "--mount", "--pid", "--fork", "--mount-proc", "sh", "-c"),
            cmd.dropLast(1),
        )
        val script = cmd.last()
        assertTrue(
            script.contains(
                "mkdir -p '/data/rootfs/mnt/src' && mount --bind '/sdcard/src' '/data/rootfs/mnt/src'",
            ),
        )
        assertTrue(
            script.contains(
                "mkdir -p '/data/rootfs/mnt/data' && mount --bind '/host/data' '/data/rootfs/mnt/data'",
            ),
        )
        assertTrue(script.contains("exec chroot '/data/rootfs' sh -c "))
        assertTrue(script.contains("cd '\\''/home/guest dir'\\''"))
        assertTrue(script.contains("exec env '\\''FOO=bar baz'\\''"))
        assertTrue(script.contains("QUOTE=a"))
        assertTrue(script.contains("echo"))
    }

    @Test
    fun buildNamespaceCommandRejectsUnsafeInputs() {
        val backend = RootNsBackend()
        assertThrows(IllegalArgumentException::class.java) {
            backend.buildNamespaceCommand(SpawnSpec(rootfsPath = "", command = listOf("/bin/true")))
        }
        assertThrows(IllegalArgumentException::class.java) {
            backend.buildNamespaceCommand(SpawnSpec(rootfsPath = "/rootfs", command = emptyList()))
        }
        assertThrows(IllegalArgumentException::class.java) {
            backend.buildNamespaceCommand(
                SpawnSpec(rootfsPath = "/rootfs\u0000", command = listOf("/bin/true")),
            )
        }
        assertThrows(IllegalArgumentException::class.java) {
            backend.buildNamespaceCommand(
                SpawnSpec(
                    rootfsPath = "/rootfs",
                    command = listOf("/bin/true"),
                    env = mapOf("BAD=KEY" to "1"),
                ),
            )
        }
    }

    @Test
    fun shellQuoteEscapesSingleQuotesSafely() {
        assertEquals("'simple'", RootNsBackend.shellQuote("simple"))
        assertEquals("'it'\\''s safe; $(id)'", RootNsBackend.shellQuote("it's safe; $(id)"))
    }
}
