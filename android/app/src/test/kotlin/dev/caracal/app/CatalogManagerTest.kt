package dev.caracal.app

import java.io.File
import java.util.Base64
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
        assertEquals(243, catalog.apps.size)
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

        val lark = catalog.apps.first { it.id == "lark" }
        assertTrue(lark.resolveFor(HostArchitecture.ARM64).debUrl.orEmpty().contains("platform=12"))
        assertTrue(lark.resolveFor(HostArchitecture.X86_64).debUrl.orEmpty().contains("platform=10"))

        val wechat = catalog.apps.first { it.id == "wechat" }
        assertTrue(wechat.resolveFor(HostArchitecture.ARM64).debUrl.orEmpty().contains("WeChatLinux_arm64"))
        assertTrue(wechat.resolveFor(HostArchitecture.X86_64).debUrl.orEmpty().contains("WeChatLinux_x86_64"))

        val qq = catalog.apps.first { it.id == "qq" }
        assertTrue(qq.resolveFor(HostArchitecture.ARM64).debUrl.orEmpty().contains("armDownloadUrl.deb"))
        assertTrue(qq.resolveFor(HostArchitecture.X86_64).debUrl.orEmpty().contains("x64DownloadUrl.deb"))
    }

    @Test
    fun resolvesAiDesktopAptIndicesAndAiCliNpmPackages() {
        val rawJson = File(resolveCatalogDir(), "catalog.json").readBytes()
        val catalog = CatalogManager.parseCatalog(rawJson)

        val claudeDesktop = catalog.apps.first { it.id == "claude-desktop" }
        assertTrue(
            claudeDesktop
                .resolveFor(HostArchitecture.ARM64)
                .debUrl
                .orEmpty()
                .endsWith("binary-arm64/Packages#apt:claude-desktop"),
        )
        assertTrue(
            claudeDesktop
                .resolveFor(HostArchitecture.X86_64)
                .debUrl
                .orEmpty()
                .endsWith("binary-amd64/Packages#apt:claude-desktop"),
        )

        val cursor = catalog.apps.first { it.id == "cursor" }
        assertTrue(
            cursor
                .resolveFor(HostArchitecture.ARM64)
                .debUrl
                .orEmpty()
                .endsWith("binary-arm64/Packages#apt:cursor"),
        )
        assertTrue(
            cursor
                .resolveFor(HostArchitecture.X86_64)
                .debUrl
                .orEmpty()
                .endsWith("binary-amd64/Packages#apt:cursor"),
        )

        val expectedNpmClis =
            mapOf(
                "claude-code" to "@anthropic-ai/claude-code",
                "gemini-cli" to "@google/gemini-cli",
                "codex-cli" to "@openai/codex",
                "grok-cli" to "@xai-official/grok",
                "opencode" to "opencode-ai",
            )
        for ((appId, npmPkg) in expectedNpmClis) {
            val app = catalog.apps.first { it.id == appId }
            assertEquals(npmPkg, app.resolveFor(HostArchitecture.ARM64).npmPackage)
            assertEquals(npmPkg, app.resolveFor(HostArchitecture.X86_64).npmPackage)
        }
    }

    @Test
    fun resolvesJetBrainsIdeArchiveUrlsPerArchitecture() {
        val rawJson = File(resolveCatalogDir(), "catalog.json").readBytes()
        val catalog = CatalogManager.parseCatalog(rawJson)
        val expected =
            mapOf(
                "intellij-idea" to "IIU",
                "pycharm" to "PCP",
                "webstorm" to "WS",
                "goland" to "GO",
                "clion" to "CL",
                "rustrover" to "RR",
                "rider" to "RD",
                "phpstorm" to "PS",
                "datagrip" to "DG",
                "rubymine" to "RM",
                "jetbrains-toolbox" to "TBA",
            )
        for ((appId, code) in expected) {
            val app = catalog.apps.first { it.id == appId }
            assertTrue(
                app.resolveFor(HostArchitecture.ARM64).archiveUrl.orEmpty().endsWith("#jb:$code.linuxARM64"),
            )
            assertTrue(
                app.resolveFor(HostArchitecture.X86_64).archiveUrl.orEmpty().endsWith("#jb:$code.linux"),
            )
        }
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

    @Test
    fun pureKotlinEd25519FallbackMatchesCatalogAndRfc8032Vector1() {
        val catalogDir = resolveCatalogDir()
        val rawJson = File(catalogDir, "catalog.json").readBytes()
        val sigBytes = Base64.getMimeDecoder().decode(File(catalogDir, "catalog.sig").readText().trim())
        val pubBytes = Base64.getMimeDecoder().decode(File(catalogDir, "pubkey.ed25519").readText().trim())
        assertTrue(Ed25519Verifier.verifySpki(rawJson, sigBytes, pubBytes))

        val tampered = rawJson.copyOf().also { it[0] = (it[0].toInt() xor 0x01).toByte() }
        assertFalse(Ed25519Verifier.verifySpki(tampered, sigBytes, pubBytes))
        val badSig = sigBytes.copyOf().also { it[0] = (it[0].toInt() xor 0x01).toByte() }
        assertFalse(Ed25519Verifier.verifySpki(rawJson, badSig, pubBytes))
        val badHeader = pubBytes.copyOf().also { it[0] = 0x31 }
        assertFalse(Ed25519Verifier.verifySpki(rawJson, sigBytes, badHeader))

        // RFC 8032 section 7.1, Test Vector 1 (empty message)
        val rfcPub = hex("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a")
        val rfcSig =
            hex(
                "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155" +
                    "5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b",
            )
        assertTrue(Ed25519Verifier.verify(ByteArray(0), rfcSig, rfcPub))
        assertFalse(Ed25519Verifier.verify(byteArrayOf(1), rfcSig, rfcPub))
    }

    private fun hex(s: String): ByteArray =
        ByteArray(s.length / 2) { i ->
            s.substring(i * 2, i * 2 + 2).toInt(16).toByte()
        }

    private fun resolveCatalogDir(): File {
        val candidates = listOf(File("../catalog"), File("../../catalog"), File("catalog"))
        return candidates.firstOrNull { File(it, "catalog.json").isFile }
            ?: error("Could not locate repository catalog directory")
    }
}
