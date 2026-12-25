package dev.caracal.app

import java.io.File
import java.io.FileNotFoundException
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class CaracalDocumentsProviderSecurityTest {
    @Test
    fun sanitizeChildNameAcceptsNormalNames() {
        assertEquals("notes.txt", CaracalDocumentsProvider.sanitizeChildName("notes.txt"))
        assertEquals("my folder", CaracalDocumentsProvider.sanitizeChildName("my folder"))
    }

    @Test
    fun sanitizeChildNameRejectsTraversalAndSeparators() {
        for (bad in listOf("", "  ", ".", "..", "a/b", "a\\b", "bad\u0000name")) {
            val threw =
                try {
                    CaracalDocumentsProvider.sanitizeChildName(bad)
                    false
                } catch (_: FileNotFoundException) {
                    true
                }
            assertTrue("Expected rejection for '$bad'", threw)
        }
    }

    @Test
    fun verifyCanonicalBoundBlocksTraversalAndEscapingSymlinks() {
        val base = Files.createTempDirectory("caracal-docs-").toFile()
        try {
            val root = File(base, "root").apply { mkdirs() }
            val outside = File(base, "secret.txt").apply { writeText("no") }
            val inside =
                File(root, "sub/ok.txt").apply {
                    parentFile?.mkdirs()
                    writeText("ok")
                }

            assertEquals(
                root.canonicalFile,
                CaracalDocumentsProvider.verifyCanonicalBound(root, root, "root"),
            )
            assertEquals(
                inside.canonicalFile,
                CaracalDocumentsProvider.verifyCanonicalBound(root, inside, "sub/ok.txt"),
            )

            assertThrowsNotFound {
                CaracalDocumentsProvider.verifyCanonicalBound(root, File(root, "../secret.txt"), "escape")
            }

            val escapeLink = File(root, "escape_link").toPath()
            Files.createSymbolicLink(escapeLink, outside.toPath())
            assertThrowsNotFound {
                CaracalDocumentsProvider.verifyCanonicalBound(root, escapeLink.toFile(), "escape_link")
            }
        } finally {
            base.deleteRecursively()
        }
    }

    @Test
    fun rootScopingUsesCaracalUserHomeAndRejectsRootAccount() {
        assertEquals("Caracal Files", CaracalDocumentsProvider.ROOT_HOME_TITLE)
        assertEquals(
            "rootfs/home/caracal",
            CaracalDocumentsProvider.rootSubdirFor(CaracalDocumentsProvider.ROOT_HOME),
        )
        assertThrowsNotFound {
            CaracalDocumentsProvider.rootSubdirFor(CaracalDocumentsProvider.ROOT_ROOT)
        }
    }

    private fun assertThrowsNotFound(block: () -> Unit) {
        val threw =
            try {
                block()
                false
            } catch (_: FileNotFoundException) {
                true
            }
        assertTrue("Expected FileNotFoundException", threw)
    }
}
