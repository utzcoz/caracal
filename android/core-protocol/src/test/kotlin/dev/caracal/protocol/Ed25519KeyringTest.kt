package dev.caracal.protocol

import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.Signature
import java.util.Base64
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class Ed25519KeyringTest {
    private fun genKeyPair(): KeyPair = KeyPairGenerator.getInstance("Ed25519").generateKeyPair()

    private fun spkiBase64(kp: KeyPair): String = Base64.getEncoder().encodeToString(kp.public.encoded)

    private fun signBase64(kp: KeyPair, data: ByteArray): String {
        val sig = Signature.getInstance("Ed25519")
        sig.initSign(kp.private)
        sig.update(data)
        return Base64.getEncoder().encodeToString(sig.sign())
    }

    @Test
    fun verifiesLegacyRawAndKidSignaturesAcrossRollover() {
        val keyA = genKeyPair()
        val keyB = genKeyPair()
        val payload = "caracal-catalog-v2".toByteArray(Charsets.UTF_8)
        val sigA = signBase64(keyA, payload)
        val sigB = signBase64(keyB, payload)

        val ring =
            Ed25519Keyring(
                keysById = mapOf("k1" to spkiBase64(keyA), "k2" to spkiBase64(keyB)),
            )

        assertTrue(ring.verify(payload, sigA))
        assertTrue(ring.verify(payload, sigB))
        assertTrue(ring.verify(payload, "kid:k1:$sigA"))
        assertTrue(ring.verify(payload, "kid:k2:$sigB"))
        assertFalse(ring.verify(payload, "kid:k1:$sigB"))
        assertFalse(ring.verify(payload, "kid:unknown:$sigA"))
        assertFalse(ring.verify(payload, "kid:k1"))
        assertFalse(ring.verify(payload, ""))
    }

    @Test
    fun rejectsRevokedKeysInBothLegacyAndKidModes() {
        val oldKey = genKeyPair()
        val newKey = genKeyPair()
        val payload = "caracal-update".toByteArray(Charsets.UTF_8)
        val sigOld = signBase64(oldKey, payload)
        val sigNew = signBase64(newKey, payload)

        val ring =
            Ed25519Keyring(
                keysById = mapOf("k1" to spkiBase64(oldKey), "k2" to spkiBase64(newKey)),
                revokedKeyIds = setOf("k1"),
            )

        assertFalse(ring.verify(payload, sigOld))
        assertFalse(ring.verify(payload, "kid:k1:$sigOld"))
        assertTrue(ring.verify(payload, sigNew))
        assertTrue(ring.verify(payload, "kid:k2:$sigNew"))
    }

    @Test
    fun antiRollbackEnforcesMonotonicVersionAndExpiry() {
        val nowMs = 1_800_000_000_000L
        assertTrue(ManifestFreshnessPolicy.validateAntiRollback(2L, 2L, null, nowMs))
        assertTrue(ManifestFreshnessPolicy.validateAntiRollback(3L, 2L, "2099-01-01T00:00:00Z", nowMs))
        assertFalse(ManifestFreshnessPolicy.validateAntiRollback(1L, 2L, "2099-01-01T00:00:00Z", nowMs))
        assertFalse(ManifestFreshnessPolicy.validateAntiRollback(3L, 2L, "2020-01-01T00:00:00Z", nowMs))
        assertFalse(ManifestFreshnessPolicy.validateAntiRollback(3L, 2L, "not-a-timestamp", nowMs))
    }

    @Test
    fun parsesMultiKeyJsonAndRejectsInvalidOrEmptyKeyring() {
        val json =
            """
            {
              "keys": {
                "default": "MCowBQYDK2VwAyEAT7cz/+q7MlwLsPC3iyfOjY75VAk8yK3bO7+5KDHEiu0=",
                "next": "MCowBQYDK2VwAyEAKkc13PKR9s+mu1zZCmm1i3rV/bw9IC73m/6crjSmCvo="
              },
              "revokedKeyIds": ["default"]
            }
            """
                .trimIndent()
        val ring = Ed25519Keyring.fromJson(json)
        assertEquals(2, ring.keysById.size)
        assertEquals(setOf("default"), ring.revokedKeyIds)
        assertThrows(IllegalArgumentException::class.java) {
            Ed25519Keyring.fromJson("""{"keys":{}}""")
        }
        assertThrows(IllegalStateException::class.java) {
            Ed25519Keyring.fromJson("""{"revokedKeyIds":[]}""")
        }
    }
}
