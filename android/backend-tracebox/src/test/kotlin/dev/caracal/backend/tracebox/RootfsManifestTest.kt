package dev.caracal.backend.tracebox

import dev.caracal.protocol.Ed25519Keyring
import dev.caracal.protocol.Ed25519SignatureVerifier
import java.io.File
import java.io.IOException
import java.security.KeyPairGenerator
import java.security.Signature
import java.util.Base64
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class RootfsManifestTest {
    @Test
    fun checkedInRootfsManifestVerifiesViaJcaAndPureKotlin() {
        val prebuilts = locatePrebuiltsDir()
        val rawJson = File(prebuilts, "rootfs-manifest.json").readBytes()
        val sigBase64 = File(prebuilts, "rootfs-manifest.sig").readText(Charsets.UTF_8).trim()
        val pubkeyBase64 = File(prebuilts, "rootfs-pubkey.ed25519").readText(Charsets.UTF_8).trim()

        val manifest = RootfsManifest.verifyAndParse(rawJson, sigBase64, pubkeyBase64)
        assertEquals(1, manifest.manifestVersion)
        val (img, amd64) = RootfsManifest.resolveBaseImageArtifact(manifest, "amd64")
        assertEquals("trixie", img.codename)
        assertEquals(13, img.debianMajor)
        assertEquals("6fc242d221a673263eabd14a9ad9584d3177c96e5cb504c891497338e2f912f5", amd64.sha256)
        assertEquals(29_855_236L, amd64.sizeBytes)

        val (_, arm64) = RootfsManifest.resolveBaseImageArtifact(manifest, "arm64")
        assertEquals("2b70e040f7d132c8d366ee0223462552686510fb372ea5a83822973c30f19e36", arm64.sha256)
        assertTrue(manifest.runtimePacks.containsKey("mesa-zink-venus"))

        val sigBytes = Base64.getMimeDecoder().decode(sigBase64)
        val keyBytes = Base64.getMimeDecoder().decode(pubkeyBase64)
        assertTrue(Ed25519SignatureVerifier.verifySpki(rawJson, sigBytes, keyBytes))
    }

    @Test
    fun verifyAndParseFailsClosedOnTamperingAndBadSignatures() {
        val prebuilts = locatePrebuiltsDir()
        val rawJson = File(prebuilts, "rootfs-manifest.json").readBytes()
        val sigBase64 = File(prebuilts, "rootfs-manifest.sig").readText(Charsets.UTF_8).trim()
        val pubkeyBase64 = File(prebuilts, "rootfs-pubkey.ed25519").readText(Charsets.UTF_8).trim()

        val tampered = rawJson.copyOf()
        tampered[tampered.size - 2] = ' '.code.toByte()
        assertThrows(SecurityException::class.java) {
            RootfsManifest.verifyAndParse(tampered, sigBase64, pubkeyBase64)
        }
        assertThrows(SecurityException::class.java) {
            RootfsManifest.verifyAndParse(rawJson, "not-valid-base64!!!", pubkeyBase64)
        }
        assertFalse(Ed25519SignatureVerifier.verifyBase64(tampered, sigBase64, pubkeyBase64))
    }

    @Test
    fun parsesSignedManifestWithChunkDigestsAndRuntimePacks() {
        val shaA = "a".repeat(64)
        val shaB = "b".repeat(64)
        val json = sampleSignedManifestJson(shaA, shaB)
        val kp = KeyPairGenerator.getInstance("Ed25519").generateKeyPair()
        val sig =
            Signature.getInstance("Ed25519")
                .apply {
                    initSign(kp.private)
                    update(json)
                }
                .sign()
        val pubB64 = Base64.getEncoder().encodeToString(kp.public.encoded)
        val sigB64 = Base64.getEncoder().encodeToString(sig)

        val parsed = RootfsManifest.verifyAndParse(json, sigB64, pubB64)
        val (_, art) = RootfsManifest.resolveBaseImageArtifact(parsed, "arm64")
        assertEquals(64L, art.chunkSizeBytes)
        assertEquals(listOf(shaA, shaB), art.chunkSha256)
        assertEquals("25.0.1", parsed.runtimePacks["mesa-zink-venus"]?.version)
        assertEquals(200L, parsed.runtimePacks["mesa-zink-venus"]?.artifacts?.get("arm64")?.sizeBytes)
    }

    @Test
    fun verifyAndParseEnforcesKeyringExpiryAndHttpsRedirects() {
        val kpOld = KeyPairGenerator.getInstance("Ed25519").generateKeyPair()
        val kpNew = KeyPairGenerator.getInstance("Ed25519").generateKeyPair()
        val sha = "a".repeat(64)
        val json =
            sampleSignedManifestJson(sha, sha)
                .toString(Charsets.UTF_8)
                .replace(
                    """"protoVersion": 1,""",
                    """"protoVersion": 1, "expiresAt": "2099-01-01T00:00:00Z",""",
                )
                .toByteArray(Charsets.UTF_8)
        val sigNew =
            Signature.getInstance("Ed25519")
                .apply {
                    initSign(kpNew.private)
                    update(json)
                }
                .sign()
        val sigOld =
            Signature.getInstance("Ed25519")
                .apply {
                    initSign(kpOld.private)
                    update(json)
                }
                .sign()
        val ring =
            Ed25519Keyring(
                keysById =
                    mapOf(
                        "old" to Base64.getEncoder().encodeToString(kpOld.public.encoded),
                        "new" to Base64.getEncoder().encodeToString(kpNew.public.encoded),
                    ),
                revokedKeyIds = setOf("old"),
            )
        val sigNewKid = "kid:new:${Base64.getEncoder().encodeToString(sigNew)}"
        val sigOldKid = "kid:old:${Base64.getEncoder().encodeToString(sigOld)}"

        val ok = RootfsManifest.verifyAndParse(json, sigNewKid, ring, 1, 1_800_000_000_000L)
        assertEquals("2099-01-01T00:00:00Z", ok.expiresAt)
        assertThrows(SecurityException::class.java) {
            RootfsManifest.verifyAndParse(json, sigOldKid, ring, 1, 1_800_000_000_000L)
        }
        assertThrows(SecurityException::class.java) {
            RootfsManifest.verifyAndParse(json, sigNewKid, ring, 1, 4_200_000_000_000L)
        }
        assertEquals(
            "https://cdn.example/next/manifest.json",
            ManifestHttpsFetcher.resolveRedirect(
                "https://cdn.example/v1/manifest.json",
                "../next/manifest.json",
            ),
        )
        assertThrows(IOException::class.java) {
            ManifestHttpsFetcher.resolveRedirect("https://cdn.example/v1", "http://downgrade.example/v1")
        }
    }

    private fun sampleSignedManifestJson(shaA: String, shaB: String): ByteArray =
        """
        {
          "manifestVersion": 1,
          "generatedAt": "2026-06-01T00:00:00Z",
          "minApkVersionCode": 5,
          "protoVersion": 1,
          "baseImages": {
            "debian-13-trixie": {
              "codename": "trixie",
              "debianMajor": 13,
              "snapshotId": "20260601T000000Z",
              "artifacts": {
                "arm64": {
                  "format": "tar.gz",
                  "urls": ["https://example.com/debian.tar.gz"],
                  "sha256": "$shaA",
                  "sizeBytes": 100,
                  "chunkSizeBytes": 64,
                  "chunkSha256": ["$shaA", "$shaB"]
                }
              }
            }
          },
          "runtimePacks": {
            "mesa-zink-venus": {
              "version": "25.0.1",
              "installPrefix": "/usr/local/lib/caracal/mesa",
              "minProtoVersion": 1,
              "maxProtoVersion": 1,
              "artifacts": {
                "arm64": {
                  "format": "tar.gz",
                  "urls": ["https://example.com/mesa.tar.gz"],
                  "sha256": "$shaB",
                  "sizeBytes": 200
                }
              }
            }
          }
        }
        """
            .trimIndent()
            .toByteArray(Charsets.UTF_8)

    private fun locatePrebuiltsDir(): File {
        val candidates = listOf(File("prebuilts"), File("../prebuilts"), File("../../prebuilts"))
        return candidates.firstOrNull { File(it, "rootfs-manifest.json").isFile }
            ?: error("Could not locate prebuilts/rootfs-manifest.json from ${File(".").absolutePath}")
    }
}
