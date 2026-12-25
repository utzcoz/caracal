package dev.caracal.bridge

import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.MessageDigest
import java.security.Signature
import java.security.spec.ECGenParameterSpec
import java.util.zip.ZipInputStream
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class BridgeApkBuilderAndVerifierTest {
    @Test(expected = IllegalArgumentException::class)
    fun rejectBlankAppId() {
        BridgeApkBuilder.buildUnsignedApk(" ", "Label", "exec")
    }

    @Test(expected = IllegalArgumentException::class)
    fun rejectBlankLabel() {
        BridgeApkBuilder.buildUnsignedApk("app", "", "exec")
    }

    @Test(expected = IllegalArgumentException::class)
    fun rejectBlankExec() {
        BridgeApkBuilder.buildUnsignedApk("app", "Label", "\t")
    }

    @Test
    fun escapesJsonSpecialCharsAndSignedApkEquality() {
        val unsigned = BridgeApkBuilder.buildUnsignedApk("a\"b", "c\\d\ne", "f\rg\th")
        val json = readBridgeJson(unsigned)
        assertEquals("""{"appId":"a\"b","label":"c\\d\ne","exec":"f\rg\th"}""", json)

        val a = SignedBridgeApk(byteArrayOf(1, 2, 3), "abcd")
        val b = SignedBridgeApk(byteArrayOf(1, 2, 3), "abcd")
        val c = SignedBridgeApk(byteArrayOf(1, 2, 4), "abcd")
        assertEquals(a, b)
        assertEquals(a.hashCode(), b.hashCode())
        assertNotEquals(a, c)
    }

    @Test
    fun decodeSha256HexAcceptsValidFormatsAndRejectsInvalid() {
        val raw = ByteArray(32) { it.toByte() }
        val lowerHex = raw.joinToString("") { "%02x".format(it) }
        val colonUpper = raw.joinToString(":") { "%02X".format(it) }

        assertArrayEquals(raw, BridgeCallerVerifier.decodeSha256Hex(lowerHex))
        assertArrayEquals(raw, BridgeCallerVerifier.decodeSha256Hex("  $colonUpper  "))
        assertNull(BridgeCallerVerifier.decodeSha256Hex("abcd"))
        assertNull(BridgeCallerVerifier.decodeSha256Hex("z".repeat(64)))

        val digest = MessageDigest.getInstance("SHA-256").digest(byteArrayOf(9, 8, 7))
        assertTrue(BridgeCallerVerifier.verifyDigestConstantTime(byteArrayOf(9, 8, 7), digest))
        assertFalse(BridgeCallerVerifier.verifyDigestConstantTime(byteArrayOf(9, 8, 7), byteArrayOf(1, 2)))
    }

    @Test
    fun verifyV2SignatureRejectsUnsignedGarbageAndTamperedSigBlock() {
        val unsigned = BridgeApkBuilder.buildUnsignedApk("demo", "Demo", "/bin/true")
        assertFalse(ApkSchemeV2Signer.verifyV2Signature(unsigned))
        assertFalse(ApkSchemeV2Signer.verifyV2Signature(byteArrayOf(1, 2, 3, 4)))

        val kp =
            KeyPairGenerator.getInstance("EC")
                .apply { initialize(ECGenParameterSpec("secp256r1")) }
                .generateKeyPair()
        val cert = buildMinimalCert(kp)
        val signed = BridgeApkBuilder.buildAndSign("demo", "Demo", "/bin/true", kp, cert).apkBytes
        assertTrue(ApkSchemeV2Signer.verifyV2Signature(signed))

        val sections = ApkV2Codec.findZipSections(signed)
        assertNotNull(sections)
        val badSigBlock = signed.copyOf()
        badSigBlock[sections.cdOffset - 1] = 'X'.code.toByte()
        assertFalse(ApkSchemeV2Signer.verifyV2Signature(badSigBlock))

        val badEocd = signed.copyOf()
        badEocd[badEocd.size - 1] = (badEocd[badEocd.size - 1].toInt() xor 0xFF).toByte()
        assertFalse(ApkSchemeV2Signer.verifyV2Signature(badEocd))
    }

    private fun readBridgeJson(zipBytes: ByteArray): String {
        ZipInputStream(ByteArrayInputStream(zipBytes)).use { zis ->
            var entry = zis.nextEntry
            while (entry != null) {
                if (entry.name == "assets/caracal-bridge.json") {
                    val out = ByteArrayOutputStream()
                    zis.copyTo(out)
                    return out.toString(Charsets.UTF_8.name())
                }
                entry = zis.nextEntry
            }
        }
        error("Missing assets/caracal-bridge.json")
    }

    private fun buildMinimalCert(kp: KeyPair): ByteArray {
        val algId =
            derTlv(0x30, derTlv(0x06, byteArrayOf(0x2a, 0x86.toByte(), 0x48, 0xce.toByte(), 0x3d, 4, 3, 2)))
        val cn =
            derTlv(
                0x30,
                derTlv(
                    0x31,
                    derTlv(0x30, derTlv(0x06, byteArrayOf(0x55, 4, 3)) + derTlv(0x0c, "T".toByteArray())),
                ),
            )
        val valSeq =
            derTlv(
                0x30,
                derTlv(0x17, "260101000000Z".toByteArray()) + derTlv(0x17, "360101000000Z".toByteArray()),
            )
        val tbs =
            derTlv(
                0x30,
                derTlv(0xa0, derTlv(0x02, byteArrayOf(2))) +
                    derTlv(0x02, byteArrayOf(1)) +
                    algId +
                    cn +
                    valSeq +
                    cn +
                    kp.public.encoded,
            )
        val sig =
            Signature.getInstance("SHA256withECDSA").run {
                initSign(kp.private)
                update(tbs)
                sign()
            }
        return derTlv(0x30, tbs + algId + derTlv(0x03, byteArrayOf(0) + sig))
    }

    private fun derTlv(tag: Int, content: ByteArray): ByteArray {
        val len =
            when {
                content.size < 0x80 -> byteArrayOf(content.size.toByte())
                content.size <= 0xff -> byteArrayOf(0x81.toByte(), content.size.toByte())
                else ->
                    byteArrayOf(
                        0x82.toByte(),
                        (content.size shr 8).toByte(),
                        (content.size and 0xff).toByte(),
                    )
            }
        return byteArrayOf(tag.toByte()) + len + content
    }
}
