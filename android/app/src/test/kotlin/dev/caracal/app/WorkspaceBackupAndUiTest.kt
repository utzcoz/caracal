package dev.caracal.app

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import dev.caracal.backend.api.BackendCapabilities
import dev.caracal.backend.api.BackendTier
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.file.Files
import java.util.zip.GZIPOutputStream
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class WorkspaceBackupAndUiTest {
    @get:Rule val composeRule = createComposeRule()

    @Test
    fun backupExportInspectAndRestoreRoundTripsAndExcludesCaches() {
        val srcRootfs = Files.createTempDirectory("caracal-bk-src-").toFile()
        val dstRootfs = Files.createTempDirectory("caracal-bk-dst-").toFile()
        try {
            val deepRel = populateSampleHome(File(srcRootfs, "home/caracal").apply { mkdirs() })
            val out = ByteArrayOutputStream()
            val exported =
                WorkspaceBackupManager.exportBackup(srcRootfs, out, "arm64", 16, listOf("kwrite", "foot"))
            assertEquals(3, exported.fileCount)
            assertEquals(listOf("foot", "kwrite"), exported.manifest.catalogAppIds)

            val bytes = out.toByteArray()
            val inspected = WorkspaceBackupManager.inspectBackup(ByteArrayInputStream(bytes))
            assertEquals("arm64", inspected.arch)
            assertEquals(16, inspected.schemaVersion)
            assertEquals(listOf("foot", "kwrite"), inspected.catalogAppIds)

            val restored = WorkspaceBackupManager.restoreBackup(ByteArrayInputStream(bytes), dstRootfs)
            assertEquals(4, restored.restoredFiles)
            assertEquals("hello backup", File(dstRootfs, "home/caracal/notes.txt").readText())
            assertTrue(File(dstRootfs, "home/caracal/bin/run.sh").canExecute())
            assertEquals("# Summary", File(dstRootfs, "home/caracal/$deepRel").readText())
            val linkPath = File(dstRootfs, "home/caracal/notes-link.txt").toPath()
            assertTrue(Files.isSymbolicLink(linkPath))
            assertEquals("notes.txt", Files.readSymbolicLink(linkPath).toString())
            assertFalse(File(dstRootfs, "home/caracal/.cache/tmp.bin").exists())
            assertFalse(File(dstRootfs, "home/caracal/.local/share/Trash/old.txt").exists())
        } finally {
            srcRootfs.deleteRecursively()
            dstRootfs.deleteRecursively()
        }
    }

    private fun populateSampleHome(home: File): String {
        File(home, "notes.txt").writeText("hello backup")
        File(home, "bin/run.sh").apply {
            parentFile?.mkdirs()
            writeText("#!/bin/sh\necho ok\n")
            setExecutable(true, false)
        }
        val deepRel =
            "Documents/very_long_directory_name_for_ustar_prefix_backup_testing/" +
                "nested_folder_alpha/nested_folder_beta/project_summary.md"
        assertTrue("home/$deepRel".toByteArray(Charsets.UTF_8).size > 100)
        File(home, deepRel).apply {
            parentFile?.mkdirs()
            writeText("# Summary")
        }
        Files.createSymbolicLink(File(home, "notes-link.txt").toPath(), File("notes.txt").toPath())
        File(home, ".cache/tmp.bin").apply {
            parentFile?.mkdirs()
            writeText("skip me")
        }
        File(home, ".local/share/Trash/old.txt").apply {
            parentFile?.mkdirs()
            writeText("skip trash")
        }
        return deepRel
    }

    @Test
    fun backupRejectsTraversalAbsoluteSymlinkAndBadFormatVersion() {
        val dstRootfs = Files.createTempDirectory("caracal-bk-sec-").toFile()
        try {
            val traversal = craftRawBackup(listOf("home/../evil.txt" to PosixTarIo.TYPE_FILE))
            assertThrows(SecurityException::class.java) {
                WorkspaceBackupManager.restoreBackup(ByteArrayInputStream(traversal), dstRootfs)
            }

            val absLink =
                craftRawBackup(listOf("home/link" to PosixTarIo.TYPE_LINK), linkName = "/etc/shadow")
            assertThrows(SecurityException::class.java) {
                WorkspaceBackupManager.restoreBackup(ByteArrayInputStream(absLink), dstRootfs)
            }

            assertThrows(IllegalArgumentException::class.java) {
                WorkspaceBackupManager.decodeManifestJson("""{"formatVersion":99,"catalogAppIds":[]}""")
            }
        } finally {
            dstRootfs.deleteRecursively()
        }
    }

    @Test
    fun workspaceBackupCardAndRuntimeBackendCardInvokeCallbacks() {
        val clicks = mutableSetOf<String>()
        val caps =
            listOf(
                BackendCapabilities(BackendTier.TRACEBOX, "arm64-v8a", 4096L, 5, true, "ready"),
                BackendCapabilities(BackendTier.SHIZUKU, "arm64-v8a", 0L, 0, true, "Shizuku ready"),
            )
        val mesaStatus = MesaPackStatus(true, "25.0.0", true, true, 12 * 1024 * 1024L)
        val callbacks =
            SubsystemActionCallbacks(
                onImportMesaPack = { clicks.add("import") },
                onRemoveMesaPack = { clicks.add("remove") },
                onApplyShizukuPhantomRelief = { clicks.add("relief") },
            )
        composeRule.setContent {
            CaracalExpressiveTheme {
                Column(modifier = Modifier.verticalScroll(rememberScrollState())) {
                    WorkspaceBackupCard(
                        "Backed up 4 files (1.2 MB).",
                        false,
                        onExport = { clicks.add("export") },
                        onRestore = { clicks.add("restore") },
                    )
                    RuntimeBackendCard(
                        BackendTier.TRACEBOX,
                        caps,
                        gpuDriverConfig = GpuDriverConfig(),
                        onSelectBackend = {},
                        onSelectGpuDriver = { clicks.add("gpu:${it.prefValue}") },
                        mesaPackStatus = mesaStatus,
                        subsystemCallbacks = callbacks,
                    )
                }
            }
        }
        composeRule.onNodeWithText("Backed up 4 files (1.2 MB).").performScrollTo().assertIsDisplayed()
        composeRule
            .onNodeWithText("Version 25.0.0 · Venus + Turnip · 12.0 MB")
            .performScrollTo()
            .assertIsDisplayed()
        listOf(
                "Export Backup",
                "Restore Backup",
                "Import Local Pack",
                "Remove",
                "Apply Phantom Limit Relief (Shizuku)",
                "Auto (Best)",
                "Venus",
            )
            .forEach { composeRule.onNodeWithText(it).performScrollTo().performClick() }
        assertEquals(
            setOf("export", "restore", "import", "remove", "relief", "gpu:auto", "gpu:venus"),
            clicks,
        )
    }

    private fun craftRawBackup(entries: List<Pair<String, Char>>, linkName: String = ""): ByteArray {
        val out = ByteArrayOutputStream()
        GZIPOutputStream(out).use { gz ->
            for ((name, flag) in entries) {
                PosixTarIo.writeEntry(gz, TarHeader(name, 0L, PosixTarIo.MODE_FILE, flag, linkName))
            }
            PosixTarIo.writeEof(gz)
        }
        return out.toByteArray()
    }
}
