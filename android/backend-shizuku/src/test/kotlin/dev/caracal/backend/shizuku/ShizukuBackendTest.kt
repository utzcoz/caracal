package dev.caracal.backend.shizuku

import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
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
}
