package dev.caracal.bridge

import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.MessageDigest
import java.security.Signature
import java.security.spec.ECGenParameterSpec
import java.util.zip.ZipInputStream
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ApkSchemeV2SignerTest {
    @Test
    fun buildsAndVerifiesSignedBridgeApk() {
        val keyPair = generateEcKeyPair()
        val certDer = buildSelfSignedX509Der(keyPair)
        val signed =
            BridgeApkBuilder.buildAndSign(
                appId = "foot",
                label = "Foot Terminal",
                exec = "foot",
                keyPair = keyPair,
                certDer = certDer,
            )

        assertTrue("Expected valid APK v2 signature", ApkSchemeV2Signer.verifyV2Signature(signed.apkBytes))
        val expectedCertHex =
            MessageDigest.getInstance("SHA-256").digest(certDer).joinToString("") { "%02x".format(it) }
        assertEquals(expectedCertHex, signed.certSha256Hex)

        val sections = ApkV2Codec.findZipSections(signed.apkBytes)
        val magicBytes = signed.apkBytes.copyOfRange(sections.cdOffset - 16, sections.cdOffset)
        assertEquals("APK Sig Block 42", String(magicBytes, Charsets.US_ASCII))

        assertTrue("Missing v2 block ID 0x7109871a", containsLeInt(signed.apkBytes, 0x7109871a))
        assertTrue("Missing ECDSA-SHA256 algo ID 0x0201", containsLeInt(signed.apkBytes, 0x0201))

        val entries = readZipEntries(signed.apkBytes)
        assertTrue(entries.containsKey("META-INF/MANIFEST.MF"))
        val metadata = String(entries.getValue("assets/caracal-bridge.json"), Charsets.UTF_8)
        assertTrue(metadata.contains("\"appId\":\"foot\""))
        assertTrue(metadata.contains("\"label\":\"Foot Terminal\""))
        assertTrue(metadata.contains("\"exec\":\"foot\""))
    }

    @Test
    fun rejectsTamperedApkPayload() {
        val keyPair = generateEcKeyPair()
        val certDer = buildSelfSignedX509Der(keyPair)
        val signed =
            BridgeApkBuilder.buildAndSign(
                appId = "chromium",
                label = "Chromium",
                exec = "chromium --ozone-platform=wayland",
                keyPair = keyPair,
                certDer = certDer,
            )
        assertTrue(ApkSchemeV2Signer.verifyV2Signature(signed.apkBytes))

        val tampered = signed.apkBytes.copyOf()
        tampered[tampered.size / 4] = (tampered[tampered.size / 4].toInt() xor 0x01).toByte()
        assertFalse("Tampered APK must fail v2 verification", ApkSchemeV2Signer.verifyV2Signature(tampered))
    }

    @Test
    fun constantTimeCallerDigestVerification() {
        val keyPair = generateEcKeyPair()
        val certDer = buildSelfSignedX509Der(keyPair)
        val expectedDigest = MessageDigest.getInstance("SHA-256").digest(certDer)
        assertTrue(BridgeCallerVerifier.verifyDigestConstantTime(certDer, expectedDigest))
        val wrong = expectedDigest.copyOf().also { it[0] = (it[0].toInt() xor 0xff).toByte() }
        assertFalse(BridgeCallerVerifier.verifyDigestConstantTime(certDer, wrong))
    }

    private fun generateEcKeyPair(): KeyPair {
        val generator = KeyPairGenerator.getInstance("EC")
        generator.initialize(ECGenParameterSpec("secp256r1"))
        return generator.generateKeyPair()
    }

    private fun containsLeInt(haystack: ByteArray, needle: Int): Boolean {
        val pattern = ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(needle).array()
        outer@ for (i in 0..(haystack.size - pattern.size)) {
            for (j in pattern.indices) {
                if (haystack[i + j] != pattern[j]) continue@outer
            }
            return true
        }
        return false
    }

    private fun readZipEntries(zipBytes: ByteArray): Map<String, ByteArray> {
        val result = LinkedHashMap<String, ByteArray>()
        ZipInputStream(ByteArrayInputStream(zipBytes)).use { zis ->
            var entry = zis.nextEntry
            while (entry != null) {
                val content = ByteArrayOutputStream()
                zis.copyTo(content)
                result[entry.name] = content.toByteArray()
                entry = zis.nextEntry
            }
        }
        return result
    }

    private fun buildSelfSignedX509Der(keyPair: KeyPair): ByteArray {
        val algId =
            derSeq(derOid(byteArrayOf(0x2a, 0x86.toByte(), 0x48, 0xce.toByte(), 0x3d, 0x04, 0x03, 0x02)))
        val cnOid = derOid(byteArrayOf(0x55, 0x04, 0x03))
        val cnName = derSeq(derSet(derSeq(cnOid + derUtf8String("Caracal Bridge Test"))))
        val validity = derSeq(derUtcTime("260101000000Z") + derUtcTime("360101000000Z"))
        val version = derTlv(0xa0, derInt(2))
        val serial = derInt(1)
        val tbs = derSeq(version + serial + algId + cnName + validity + cnName + keyPair.public.encoded)
        val signature = Signature.getInstance("SHA256withECDSA")
        signature.initSign(keyPair.private)
        signature.update(tbs)
        val sigBytes = signature.sign()
        val sigBitString = derTlv(0x03, byteArrayOf(0x00) + sigBytes)
        return derSeq(tbs + algId + sigBitString)
    }

    private fun derSeq(content: ByteArray): ByteArray = derTlv(0x30, content)

    private fun derSet(content: ByteArray): ByteArray = derTlv(0x31, content)

    private fun derOid(oidBytes: ByteArray): ByteArray = derTlv(0x06, oidBytes)

    private fun derInt(value: Int): ByteArray = derTlv(0x02, byteArrayOf(value.toByte()))

    private fun derUtf8String(value: String): ByteArray = derTlv(0x0c, value.toByteArray(Charsets.UTF_8))

    private fun derUtcTime(value: String): ByteArray = derTlv(0x17, value.toByteArray(Charsets.US_ASCII))

    private fun derTlv(tag: Int, content: ByteArray): ByteArray {
        val lenBytes =
            when {
                content.size < 0x80 -> byteArrayOf(content.size.toByte())
                content.size <= 0xff -> byteArrayOf(0x81.toByte(), content.size.toByte())
                else ->
                    byteArrayOf(
                        0x82.toByte(),
                        ((content.size shr 8) and 0xff).toByte(),
                        (content.size and 0xff).toByte(),
                    )
            }
        return byteArrayOf(tag.toByte()) + lenBytes + content
    }
}
