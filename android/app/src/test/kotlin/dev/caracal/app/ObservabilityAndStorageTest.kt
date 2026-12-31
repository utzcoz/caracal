package dev.caracal.app

import android.app.ApplicationExitInfo
import android.provider.Settings
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.nio.file.Files
import java.util.zip.GZIPInputStream
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class ObservabilityAndStorageTest {
    @Test
    fun processExitDiagnosticsFormatsRedactsAndClassifiesKills() {
        assertEquals(
            "CRASH_NATIVE",
            ProcessExitDiagnostics.reasonLabel(ApplicationExitInfo.REASON_CRASH_NATIVE),
        )
        assertEquals("LOW_MEMORY", ProcessExitDiagnostics.reasonLabel(ApplicationExitInfo.REASON_LOW_MEMORY))

        val normalCrash =
            ProcessExitRecord(
                processName = "dev.caracal.app:slot_0",
                reasonCode = ApplicationExitInfo.REASON_CRASH_NATIVE,
                reasonLabel = "CRASH_NATIVE",
                status = 11,
                timestampMs = 1_700_000_000_000L,
                description = "SIGSEGV token=secret123",
            )
        assertFalse(ProcessExitDiagnostics.hasPhantomOrMemoryKills(listOf(normalCrash)))

        val sigkill =
            normalCrash.copy(
                reasonCode = ApplicationExitInfo.REASON_SIGNALED,
                reasonLabel = "SIGNALED",
                status = 9,
            )
        assertTrue(ProcessExitDiagnostics.hasPhantomOrMemoryKills(listOf(sigkill)))

        val report = ProcessExitDiagnostics.formatReport(listOf(normalCrash))
        assertTrue(report.contains("CRASH_NATIVE"))
        assertTrue(report.contains("[REDACTED]"))
        assertFalse(report.contains("secret123"))
    }

    @Test
    fun diagnosticsBundleIncludesProcessExitsWhenPresent() {
        val dir = Files.createTempDirectory("caracal-diag-exit-").toFile()
        try {
            val snap =
                DiagnosticsSnapshot(
                    appVersion = "0.5.0",
                    hostArch = "arm64",
                    debianVersion = "13",
                    schemaVersion = 18,
                    landlockAbi = 4,
                    mirrorPreset = "official",
                    mesaStatus = MesaPackStatus(false, "", false, false, 0L),
                    backendCapabilities = emptyList(),
                    installedAppIds = listOf("foot"),
                    logLines = listOf("ok"),
                    recentExitReport = "2026-01-01T00:00:00Z process=:slot_0 reason=LOW_MEMORY status=0\n",
                )
            val baos = ByteArrayOutputStream()
            DiagnosticsBundleExporter.exportBundle(snap, dir, baos)
            val text =
                GZIPInputStream(ByteArrayInputStream(baos.toByteArray())).readBytes().toString(Charsets.UTF_8)
            assertTrue(text.contains("diagnostics/process-exits.txt"))
            assertTrue(text.contains("LOW_MEMORY"))
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun storagePreflightAndBatteryIntentWorkCorrectly() {
        assertTrue(
            StoragePreflight.evaluateFreeSpace(512L * 1024L * 1024L, StoragePreflight.MIN_APT_FREE_BYTES).ok,
        )
        assertFalse(
            StoragePreflight.evaluateFreeSpace(64L * 1024L * 1024L, StoragePreflight.MIN_APT_FREE_BYTES).ok,
        )
        assertTrue(StoragePreflight.evaluateFreeSpace(-1L, StoragePreflight.MIN_APT_FREE_BYTES).ok)
        assertEquals(64L, StoragePreflight.bytesToMiB(64L * 1024L * 1024L))
        assertEquals(
            Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS,
            SubsystemRepairHelper.createBatteryOptimizationSettingsIntent().action,
        )
    }
}
