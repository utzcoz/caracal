package dev.caracal.backend.shizuku

import android.content.Context
import android.content.ContextWrapper
import dev.caracal.backend.api.ExecResult
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class ShizukuBackendTest {
    @Test
    fun buildDisablePhantomProcsCommandsReturnsExactSequence() {
        val commands = ShizukuBackend.buildDisablePhantomProcsCommands()
        assertEquals(
            listOf(
                "device_config set_sync_disabled_for_tests persistent",
                "device_config put activity_manager max_phantom_processes 2147483647",
                "settings put global settings_enable_monitor_phantom_procs false",
            ),
            commands,
        )
    }

    @Test
    fun buildSilentBridgeInstallCommandQuotesSimpleAndSpecialPaths() {
        assertEquals(
            "pm install -r -d '/data/local/tmp/bridge.apk'",
            ShizukuBackend.buildSilentBridgeInstallCommand("/data/local/tmp/bridge.apk"),
        )
        assertEquals(
            "pm install -r -d '/data/user/0/my'\\''s app/bridge;id.apk'",
            ShizukuBackend.buildSilentBridgeInstallCommand("/data/user/0/my's app/bridge;id.apk"),
        )
    }

    @Test
    fun buildSilentBridgeInstallCommandRejectsEmptyAndBlankPaths() {
        assertThrows(IllegalArgumentException::class.java) {
            ShizukuBackend.buildSilentBridgeInstallCommand("")
        }
        assertThrows(IllegalArgumentException::class.java) {
            ShizukuBackend.buildSilentBridgeInstallCommand("   ")
        }
    }

    @Test
    fun buildSilentBridgeInstallCommandRejectsNulAndNewlinePaths() {
        assertThrows(IllegalArgumentException::class.java) {
            ShizukuBackend.buildSilentBridgeInstallCommand("/tmp/bad\u0000.apk")
        }
        assertThrows(IllegalArgumentException::class.java) {
            ShizukuBackend.buildSilentBridgeInstallCommand("/tmp/bad\n.apk")
        }
        assertThrows(IllegalArgumentException::class.java) {
            ShizukuBackend.buildSilentBridgeInstallCommand("/tmp/bad\r.apk")
        }
    }

    @Test
    fun shizukuPackageConstantMatchesUpstreamId() {
        assertEquals("moe.shizuku.privileged.api", ShizukuBackend.SHIZUKU_PACKAGE)
    }

    @Test
    fun applyPhantomProcessReliefHandlesUnauthorizedSuccessAndEarlyFailure() {
        val dummyContext = fakeContext()

        val unauthorized =
            ShizukuBackend(
                dummyContext,
                object : ShizukuShellExecutor {
                    override fun isReady(): Boolean = false

                    override fun exec(command: String): ExecResult = ExecResult(0, "")
                },
            )
        val unauthResult = unauthorized.applyPhantomProcessRelief()
        assertEquals(-1, unauthResult.exitCode)
        assertTrue(unauthResult.output.contains("not authorized"))

        val ran = mutableListOf<String>()
        val okBackend =
            ShizukuBackend(
                dummyContext,
                object : ShizukuShellExecutor {
                    override fun isReady(): Boolean = true

                    override fun exec(command: String): ExecResult {
                        ran.add(command)
                        return ExecResult(0, "ok")
                    }
                },
            )
        val okResult = okBackend.applyPhantomProcessRelief()
        assertEquals(0, okResult.exitCode)
        assertEquals(ShizukuBackend.buildDisablePhantomProcsCommands(), ran)

        val partialRan = mutableListOf<String>()
        val failingBackend =
            ShizukuBackend(
                dummyContext,
                object : ShizukuShellExecutor {
                    override fun isReady(): Boolean = true

                    override fun exec(command: String): ExecResult {
                        partialRan.add(command)
                        return if (partialRan.size == 2) ExecResult(1, "denied") else ExecResult(0, "")
                    }
                },
            )
        val failResult = failingBackend.applyPhantomProcessRelief()
        assertEquals(1, failResult.exitCode)
        assertEquals(2, partialRan.size)
        assertTrue(failResult.output.contains("denied"))
    }

    private fun fakeContext(): Context = ContextWrapper(null)
}
