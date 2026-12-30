package dev.caracal.backend.tracebox

import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class RootfsSlotManagerTest {
    @Test
    fun migratesLegacyRootfsDirectoryIdempotentlyAndExternalizesHome() {
        val filesDir = Files.createTempDirectory("caracal-slots-legacy-").toFile()
        try {
            val legacy = File(filesDir, "rootfs")
            writeSlotFile(legacy, "etc/debian_version", "13.0\n")
            writeSlotFile(legacy, "home/caracal/notes.txt", "keep-me")

            val state = RootfsSlotManager.ensureSlotLayout(filesDir)
            assertEquals("debian-13", state.activeSlot)
            assertNull(state.previousSlot)
            assertTrue(state.externalHomeEnabled)
            assertTrue(Files.isSymbolicLink(File(filesDir, "rootfs").toPath()))
            assertEquals(
                "rootfs-slots/debian-13",
                Files.readSymbolicLink(File(filesDir, "rootfs").toPath()).toString(),
            )
            assertEquals("keep-me", File(filesDir, "home/caracal/notes.txt").readText())
            assertTrue(File(filesDir, "rootfs-slots/debian-13/home/caracal").isDirectory)
            assertTrue(File(filesDir, "rootfs-slots/debian-13/home/caracal").listFiles().isNullOrEmpty())
            assertEquals(File(filesDir, "home/caracal"), RootfsSlotManager.resolveUserHomeDir(filesDir))
            assertEquals(
                File(filesDir, "home/caracal"),
                RootfsSlotManager.resolveUserHomeDirForRootfs(File(filesDir, "rootfs")),
            )

            // Idempotent repeat call keeps layout intact.
            val repeat = RootfsSlotManager.ensureSlotLayout(filesDir)
            assertEquals("debian-13", repeat.activeSlot)
            assertEquals("keep-me", File(filesDir, "home/caracal/notes.txt").readText())
        } finally {
            filesDir.deleteRecursively()
        }
    }

    @Test
    fun swapsBetweenSlotsRollsBackAndDeletesInactiveSlot() {
        val filesDir = Files.createTempDirectory("caracal-slots-swap-").toFile()
        try {
            val slot13 = File(filesDir, "rootfs-slots/debian-13")
            val slot14 = File(filesDir, "rootfs-slots/debian-14")
            writeSlotFile(slot13, "etc/debian_version", "13.0\n")
            writeSlotFile(slot13, "home/caracal/user.txt", "shared-data")
            writeSlotFile(slot14, "etc/debian_version", "14.0\n")
            writeSlotFile(slot14, "home/caracal/.keep", "")

            RootfsSlotManager.swapActiveLinkAtomic(filesDir, "debian-13")
            RootfsSlotManager.ensureSlotLayout(filesDir)
            assertEquals("shared-data", File(filesDir, "home/caracal/user.txt").readText())

            // Simulate activating debian-14 with debian-13 retained as previousSlot.
            RootfsSlotManager.swapActiveLinkAtomic(filesDir, "debian-14")
            File(filesDir, RootfsSlotManager.STATE_FILE_NAME)
                .writeText(
                    """{"activeSlot":"debian-14","previousSlot":"debian-13","externalHomeEnabled":true}""",
                )
            val afterSwap = RootfsSlotManager.inspectState(filesDir)
            assertEquals("debian-14", afterSwap.activeSlot)
            assertEquals("debian-13", afterSwap.previousSlot)
            assertEquals("shared-data", File(filesDir, "home/caracal/user.txt").readText())

            // Roll back atomically to debian-13.
            val rolledBack = RootfsSlotManager.rollbackToPreviousSlot(filesDir)
            assertEquals("debian-13", rolledBack.activeSlot)
            assertEquals("debian-14", rolledBack.previousSlot)
            assertEquals("13.0", File(filesDir, "rootfs/etc/debian_version").readText().trim())

            // Deleting active slot or invalid traversal slot IDs must fail.
            assertThrows(IllegalArgumentException::class.java) {
                RootfsSlotManager.deleteInactiveSlot(filesDir, "debian-13")
            }
            assertThrows(IllegalArgumentException::class.java) {
                RootfsSlotManager.deleteInactiveSlot(filesDir, "../escape")
            }

            // Deleting inactive debian-14 succeeds and clears previousSlot.
            val afterDelete = RootfsSlotManager.deleteInactiveSlot(filesDir, "debian-14")
            assertEquals("debian-13", afterDelete.activeSlot)
            assertNull(afterDelete.previousSlot)
            assertFalse(slot14.exists())
            assertEquals("shared-data", File(filesDir, "home/caracal/user.txt").readText())
        } finally {
            filesDir.deleteRecursively()
        }
    }

    @Test
    fun resetAllRemovesSymlinkSlotsStateAndHome() {
        val filesDir = Files.createTempDirectory("caracal-slots-reset-").toFile()
        try {
            writeSlotFile(File(filesDir, "rootfs-slots/debian-13"), "etc/debian_version", "13.0\n")
            writeSlotFile(File(filesDir, "home/caracal"), "a.txt", "1")
            File(filesDir, "rootfs.tar.gz").writeText("tar")
            RootfsSlotManager.swapActiveLinkAtomic(filesDir, "debian-13")
            RootfsSlotManager.ensureSlotLayout(filesDir)

            RootfsSlotManager.resetAll(filesDir)
            assertFalse(Files.isSymbolicLink(File(filesDir, "rootfs").toPath()))
            assertFalse(File(filesDir, "rootfs-slots").exists())
            assertFalse(File(filesDir, "rootfs-state.json").exists())
            assertFalse(File(filesDir, "home").exists())
            assertFalse(File(filesDir, "rootfs.tar.gz").exists())
        } finally {
            filesDir.deleteRecursively()
        }
    }

    private fun writeSlotFile(slotDir: File, relPath: String, content: String) {
        val file = File(slotDir, relPath)
        file.parentFile?.mkdirs()
        file.writeText(content, Charsets.UTF_8)
    }
}
