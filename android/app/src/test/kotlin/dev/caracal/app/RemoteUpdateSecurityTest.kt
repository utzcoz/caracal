package dev.caracal.app

import android.content.Context
import androidx.test.core.app.ApplicationProvider
import dev.caracal.protocol.Ed25519Keyring
import java.io.File
import java.io.IOException
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.Signature
import java.util.Base64
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class RemoteUpdateSecurityTest {
    private fun genKeyPair(): KeyPair = KeyPairGenerator.getInstance("Ed25519").generateKeyPair()

    private fun spkiBase64(kp: KeyPair): String = Base64.getEncoder().encodeToString(kp.public.encoded)

    private fun signKid(kp: KeyPair, keyId: String, data: ByteArray): String {
        val sig = Signature.getInstance("Ed25519")
        sig.initSign(kp.private)
        sig.update(data)
        return "kid:$keyId:${Base64.getEncoder().encodeToString(sig.sign())}"
    }

    @Test
    fun cachedRemoteCatalogVerifiesAndDeletesOnAntiRollbackOrBadSig() {
        val ctx = ApplicationProvider.getApplicationContext<Context>()
        val kp = genKeyPair()
        val ring = Ed25519Keyring.fromSingleKey(spkiBase64(kp), "rot1")
        val cacheDir = File(ctx.filesDir, "catalog").apply { mkdirs() }
        val jsonFile = File(cacheDir, "catalog.json")
        val sigFile = File(cacheDir, "catalog.sig")

        val v3Json =
            """{"version":3,"expiresAt":"2099-01-01T00:00:00Z","apps":[{"id":"foot","name":"Foot",""" +
                """"summary":"Terminal","packages":["foot"],"exec":"foot","quirkProfile":"default",""" +
                """"categories":["Terminal"],"architectures":["arm64","x86_64"]}]}"""
        val v3Bytes = v3Json.toByteArray(Charsets.UTF_8)
        jsonFile.writeBytes(v3Bytes)
        sigFile.writeText(signKid(kp, "rot1", v3Bytes))

        val loaded = RemoteCatalogUpdater.loadCachedVerifiedCatalog(ctx, 2, ring, 1_800_000_000_000L)
        assertNotNull(loaded)
        assertEquals(3, loaded?.version)

        // Anti-rollback: bundled version exceeds cached version -> rejected & purged.
        val rolledBack = RemoteCatalogUpdater.loadCachedVerifiedCatalog(ctx, 4, ring, 1_800_000_000_000L)
        assertNull(rolledBack)
        assertFalse(jsonFile.exists())
        assertFalse(sigFile.exists())

        // Bad signature -> rejected & purged.
        jsonFile.writeBytes(v3Bytes)
        sigFile.writeText("kid:rot1:AAAA")
        val invalid = RemoteCatalogUpdater.loadCachedVerifiedCatalog(ctx, 2, ring, 1_800_000_000_000L)
        assertNull(invalid)
        assertFalse(jsonFile.exists())
        assertFalse(sigFile.exists())
    }

    @Test
    fun appUpdateCheckerValidatesSignaturesAbiAndExpiry() {
        val kp = genKeyPair()
        val ring = Ed25519Keyring.fromSingleKey(spkiBase64(kp), "rel1")
        val sha = "a".repeat(64)
        val manifestJson =
            """{"versionCode":10,"versionName":"0.6.0","expiresAt":"2099-01-01T00:00:00Z",""" +
                """"releaseNotes":"Fixes","artifacts":{""" +
                """"arm64-v8a":{"url":"https://dl.caracal.example/arm64.apk",""" +
                """"sha256":"$sha","sizeBytes":1024},""" +
                """"universal":{"url":"https://dl.caracal.example/univ.apk",""" +
                """"sha256":"$sha","sizeBytes":2048}}}"""
        val bytes = manifestJson.toByteArray(Charsets.UTF_8)
        val sig = signKid(kp, "rel1", bytes)

        val update = AppUpdateChecker.verifyAndFilterUpdate(bytes, sig, ring, 9, 1_800_000_000_000L)
        assertNotNull(update)
        assertEquals("0.6.0", update?.versionName)
        assertEquals(
            "https://dl.caracal.example/arm64.apk",
            AppUpdateChecker.selectArtifactForArch(update!!, HostArchitecture.ARM64)?.url,
        )
        assertEquals(
            "https://dl.caracal.example/univ.apk",
            AppUpdateChecker.selectArtifactForArch(update, HostArchitecture.X86_64)?.url,
        )

        // Already up to date -> null.
        assertNull(AppUpdateChecker.verifyAndFilterUpdate(bytes, sig, ring, 10, 1_800_000_000_000L))

        // Expired manifest -> SecurityException.
        var expiredFailed = false
        try {
            AppUpdateChecker.verifyAndFilterUpdate(bytes, sig, ring, 9, 4_200_000_000_000L)
        } catch (_: SecurityException) {
            expiredFailed = true
        }
        assertTrue(expiredFailed)

        // Non-HTTPS artifact rejected.
        val httpJson = manifestJson.replace("https://", "http://")
        var httpFailed = false
        try {
            AppUpdateChecker.parseUpdateManifest(httpJson)
        } catch (_: IllegalArgumentException) {
            httpFailed = true
        }
        assertTrue(httpFailed)
    }

    @Test
    fun manifestDeclaresNonExportedFileProvider() {
        val candidates =
            listOf(File("src/main/AndroidManifest.xml"), File("android/app/src/main/AndroidManifest.xml"))
        val manifest = candidates.first { it.isFile }.readText()
        assertTrue(manifest.contains("androidx.core.content.FileProvider"))
        assertTrue(manifest.contains("\${applicationId}.fileprovider"))
    }

    @Test
    fun mesaPackDownloaderEnforcesKeyringExpiryAndHttpsRedirects() {
        val kp = genKeyPair()
        val ring = Ed25519Keyring.fromSingleKey(spkiBase64(kp), "gpu1")
        val sha = "b".repeat(64)
        val json =
            """{"version":"25.0.0","arch":"arm64","archive":"mesa.tar.gz",""" +
                """"sha256":"$sha","sizeBytes":1024,"expiresAt":"2099-01-01T00:00:00Z"}"""
        val bytes = json.toByteArray(Charsets.UTF_8)
        val sig = signKid(kp, "gpu1", bytes)

        val parsed = MesaPackDownloader.verifyMesaManifest(bytes, sig, ring, 1_800_000_000_000L)
        assertEquals("25.0.0", parsed.version)

        var expired = false
        try {
            MesaPackDownloader.verifyMesaManifest(bytes, sig, ring, 4_200_000_000_000L)
        } catch (_: SecurityException) {
            expired = true
        }
        assertTrue(expired)

        assertEquals(
            "https://dl.example/mesa/v2.json",
            MesaPackDownloader.resolveHttpsRedirect("https://dl.example/mesa/v1.json", "v2.json"),
        )
        var downgradeRejected = false
        try {
            MesaPackDownloader.resolveHttpsRedirect(
                "https://dl.example/v1.json",
                "http://bad.example/v1.json",
            )
        } catch (_: IOException) {
            downgradeRejected = true
        }
        assertTrue(downgradeRejected)
    }

    @Test
    fun checkedInKeyringsMatchPinnedPublicKeys() {
        val catDir =
            listOf(File("catalog"), File("../catalog"), File("../../catalog")).first { it.isDirectory }
        val catKeyring = Ed25519Keyring.fromJson(File(catDir, "keyring.json").readText())
        val catPub = File(catDir, "pubkey.ed25519").readText().trim()
        assertTrue(catKeyring.keysById.values.contains(catPub))

        val preDir =
            listOf(File("prebuilts"), File("../prebuilts"), File("../../prebuilts")).first { it.isDirectory }
        val rootfsKeyring = Ed25519Keyring.fromJson(File(preDir, "rootfs-keyring.json").readText())
        val rootfsPub = File(preDir, "rootfs-pubkey.ed25519").readText().trim()
        assertTrue(rootfsKeyring.keysById.values.contains(rootfsPub))
    }

    @Test
    fun defaultEndpointsRespectHttpsAndPolicyPrecedence() {
        val ctx = ApplicationProvider.getApplicationContext<Context>()
        assertEquals("", AppUpdateChecker.resolveUpdateUrl(ctx, "http://insecure.example/update.json"))
        assertEquals(
            "https://updates.example/manifest.json",
            AppUpdateChecker.resolveUpdateUrl(ctx, "https://updates.example/manifest.json"),
        )
        assertEquals("", RemoteCatalogUpdater.resolveCatalogUrl(ctx, "http://insecure.example/cat.json"))
        assertEquals(
            "https://catalog.example/catalog.json",
            RemoteCatalogUpdater.resolveCatalogUrl(ctx, "https://catalog.example/catalog.json"),
        )
    }
}
