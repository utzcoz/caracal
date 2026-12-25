package dev.caracal.app

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class CatalogManagerTest {
    @Test
    fun verifiesSignedRepositoryCatalogAndRejectsTampering() {
        val catalogDir = resolveCatalogDir()
        val rawJson = File(catalogDir, "catalog.json").readBytes()
        val sigB64 = File(catalogDir, "catalog.sig").readText(Charsets.UTF_8)
        val pubB64 = File(catalogDir, "pubkey.ed25519").readText(Charsets.UTF_8)

        assertTrue(CatalogManager.verifyRaw(rawJson, sigB64, pubB64))

        val tampered = rawJson.copyOf().also { it[it.size / 2] = (it[it.size / 2].toInt() xor 0x01).toByte() }
        assertFalse(CatalogManager.verifyRaw(tampered, sigB64, pubB64))
        assertFalse(CatalogManager.verifyRaw(rawJson, "not-valid-base64!!!", pubB64))
        assertFalse(CatalogManager.verifyRaw(rawJson, sigB64, "AAAA"))
    }

    @Test
    fun verifiedCatalogEqualityUsesByteContents() {
        val app = CatalogManager.CatalogApp("foot", "Foot", "Term", "foot", "1.0", "foot")
        val a = CatalogManager.VerifiedCatalog(1, listOf(app), byteArrayOf(1, 2, 3))
        val b = CatalogManager.VerifiedCatalog(1, listOf(app), byteArrayOf(1, 2, 3))
        val c = CatalogManager.VerifiedCatalog(1, listOf(app), byteArrayOf(1, 2, 4))
        assertEquals(a, b)
        assertEquals(a.hashCode(), b.hashCode())
        assertNotEquals(a, c)
    }

    private fun resolveCatalogDir(): File {
        val candidates = listOf(File("../catalog"), File("../../catalog"), File("catalog"))
        return candidates.firstOrNull { File(it, "catalog.json").isFile }
            ?: error("Could not locate repository catalog directory")
    }
}
