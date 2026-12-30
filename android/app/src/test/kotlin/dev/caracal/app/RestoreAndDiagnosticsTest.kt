package dev.caracal.app

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import dev.caracal.backend.api.BackendCapabilities
import dev.caracal.backend.api.BackendTier
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.file.Files
import java.util.zip.GZIPInputStream
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class RestoreAndDiagnosticsTest {
    @get:Rule val composeRule = createComposeRule()

    @Test
    fun findMissingAppsFiltersInstalledAndUnknownEntries() {
        val apps =
            listOf(
                sampleApp("foot", "Foot"),
                sampleApp("kwrite", "KWrite"),
                sampleApp("okular", "Okular"),
            )
        val missing =
            WorkspaceRestorePlanner.findMissingApps(
                restoredAppIds = listOf("foot", "kwrite", "ghost-app", "kwrite", "okular"),
                compatibleApps = apps,
                installedPackages = setOf("foot"),
                hostArch = HostArchitecture.ARM64,
            )
        assertEquals(listOf("kwrite", "okular"), missing.map { it.id })
    }

    @Test
    fun redactSensitiveTextMasksCredentialsAndTokens() {
        val input =
            "GET https://alice:s3cr3t@example.com/a | Authorization: Basic abc== | " +
                "password=hunter2 | token: tok_123 | Bearer eyJhbGciOi.xyz | ok=hello"
        val redacted = DiagnosticsBundleExporter.redactSensitiveText(input)
        assertFalse(redacted.contains("s3cr3t"))
        assertFalse(redacted.contains("abc=="))
        assertFalse(redacted.contains("hunter2"))
        assertFalse(redacted.contains("tok_123"))
        assertFalse(redacted.contains("eyJhbGciOi.xyz"))
        assertTrue(redacted.contains("https://***@example.com/a"))
        assertTrue(redacted.contains("[REDACTED]"))
        assertTrue(redacted.contains("ok=hello"))
    }

    @Test
    fun exportBundleWritesRedactedTarEntries() {
        val rootfs = Files.createTempDirectory("caracal-diag-").toFile()
        try {
            File(rootfs, "etc/caracal/runtime-manifest.json").apply {
                parentFile?.mkdirs()
                writeText("""{"apkVersionCode":10,"token":"topsecret"}""")
            }
            val snap =
                DiagnosticsSnapshot(
                    appVersion = "0.5.0-beta.3",
                    hostArch = "arm64",
                    debianVersion = "13",
                    schemaVersion = 16,
                    landlockAbi = 5,
                    mirrorPreset = "official",
                    mesaStatus = MesaPackStatus(false, "", false, false, 0L),
                    backendCapabilities =
                        listOf(BackendCapabilities(BackendTier.TRACEBOX, "arm64-v8a", 4096L, 5, true, "ok")),
                    installedAppIds = listOf("kwrite", "foot"),
                    logLines = listOf("boot ok", "token=leakme"),
                )
            val out = ByteArrayOutputStream()
            val count = DiagnosticsBundleExporter.exportBundle(snap, rootfs, out)
            assertEquals(4, count)

            val entries = readTarEntries(out.toByteArray())
            assertEquals(
                setOf(
                    "diagnostics/summary.json",
                    "diagnostics/console.log",
                    "diagnostics/installed-apps.txt",
                    "diagnostics/runtime-manifest.json",
                ),
                entries.keys,
            )
            assertTrue(entries.getValue("diagnostics/summary.json").contains("\"schemaVersion\":16"))
            assertFalse(entries.getValue("diagnostics/console.log").contains("leakme"))
            assertEquals("foot\nkwrite\n", entries.getValue("diagnostics/installed-apps.txt"))
            assertFalse(entries.getValue("diagnostics/runtime-manifest.json").contains("topsecret"))
        } finally {
            rootfs.deleteRecursively()
        }
    }

    @Test
    fun restoreAppsPromptDialogDisplaysNamesAndInvokesCallbacks() {
        var dismissed = false
        var confirmed = false
        composeRule.setContent {
            CaracalExpressiveTheme {
                RestoreAppsPromptDialog(
                    apps = listOf(sampleApp("kwrite", "KWrite"), sampleApp("okular", "Okular")),
                    onDismiss = { dismissed = true },
                    onConfirm = { confirmed = true },
                )
            }
        }
        composeRule.onNodeWithText("Reinstall backed-up apps?").assertIsDisplayed()
        composeRule.onNodeWithText("KWrite, Okular", substring = true).assertIsDisplayed()
        composeRule.onNodeWithText("Later").performClick()
        composeRule.onNodeWithText("Reinstall").performClick()
        assertTrue(dismissed)
        assertTrue(confirmed)
    }

    private fun readTarEntries(gzBytes: ByteArray): Map<String, String> {
        val out = linkedMapOf<String, String>()
        GZIPInputStream(ByteArrayInputStream(gzBytes)).use { gz ->
            var hdr = PosixTarIo.readNextHeader(gz)
            while (hdr != null) {
                val data = PosixTarIo.readExact(gz, hdr.size.toInt())
                PosixTarIo.skipPadding(gz, hdr.size)
                out[hdr.name] = data.toString(Charsets.UTF_8)
                hdr = PosixTarIo.readNextHeader(gz)
            }
        }
        return out
    }

    private fun sampleApp(id: String, name: String): CatalogManager.CatalogApp =
        CatalogManager.CatalogApp(id, name, "", id, "1.0", id)
}
