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
    fun filtersCatalogAndResolvesOverridesPerHostArchitecture() {
        val rawJson = File(resolveCatalogDir(), "catalog.json").readBytes()
        val catalog = CatalogManager.parseCatalog(rawJson)
        assertEquals(2, catalog.version)
        assertEquals(102, catalog.apps.size)
        assertTrue(catalog.apps.none { it.quirkProfile.startsWith("gtk") })

        val arm64Apps = catalog.compatibleApps(HostArchitecture.ARM64)
        val x64Apps = catalog.compatibleApps(HostArchitecture.X86_64)

        assertTrue(arm64Apps.any { it.id == "box64" })
        assertFalse(arm64Apps.any { it.id == "wine" })
        assertEquals(1, catalog.incompatibleCount(HostArchitecture.ARM64))

        assertTrue(x64Apps.any { it.id == "wine" })
        assertFalse(x64Apps.any { it.id == "box64" })
        assertEquals(1, catalog.incompatibleCount(HostArchitecture.X86_64))

        val vscode = catalog.apps.first { it.id == "vscode" }
        assertTrue(vscode.resolveFor(HostArchitecture.ARM64).debUrl.orEmpty().contains("linux-deb-arm64"))
        assertTrue(vscode.resolveFor(HostArchitecture.X86_64).debUrl.orEmpty().contains("linux-deb-x64"))
    }

    @Test(expected = IllegalArgumentException::class)
    fun resolveForThrowsOnIncompatibleArchitecture() {
        val rawJson = File(resolveCatalogDir(), "catalog.json").readBytes()
        val catalog = CatalogManager.parseCatalog(rawJson)
        val wine = catalog.apps.first { it.id == "wine" }
        wine.resolveFor(HostArchitecture.ARM64)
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
