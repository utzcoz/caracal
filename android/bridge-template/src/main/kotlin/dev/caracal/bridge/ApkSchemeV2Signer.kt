package dev.caracal.bridge

import java.io.ByteArrayInputStream
import java.nio.BufferUnderflowException
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.GeneralSecurityException
import java.security.KeyPair
import java.security.MessageDigest
import java.security.Signature
import java.security.cert.CertificateFactory
import java.security.cert.X509Certificate

/** Pure-Kotlin APK Signature Scheme v2 signer and verifier using ECDSA-SHA256 (P-256). */
object ApkSchemeV2Signer {
    private const val SIGNATURE_ALGORITHM = "SHA256withECDSA"

    /** Signs [unsignedApk] using APK Signature Scheme v2 (`0x7109871a`, `0x0201`). */
    fun signApkV2(unsignedApk: ByteArray, keyPair: KeyPair, certDer: ByteArray): ByteArray {
        val sections = ApkV2Codec.findZipSections(unsignedApk)
        val digest = ApkV2Codec.computeChunkedSha256(unsignedApk, sections.cdOffset, sections)
        val signedData = encodeSignedData(digest, certDer)
        val sigBytes = signBytes(signedData, keyPair)
        val v2Block = encodeV2Block(signedData, sigBytes, keyPair.public.encoded)
        val signingBlock = ApkV2Codec.wrapSigningBlock(v2Block)
        return assembleSignedApk(unsignedApk, sections, signingBlock)
    }

    /** Verifies the embedded APK Signature Scheme v2 block, chunked digests, and ECDSA-SHA256 signature. */
    fun verifyV2Signature(apkBytes: ByteArray): Boolean {
        return try {
            val sections = ApkV2Codec.findZipSections(apkBytes)
            val parsed = ApkV2BlockParser.parseV2Block(apkBytes, sections.cdOffset)
            val expectedDigest = ApkV2Codec.computeChunkedSha256(apkBytes, parsed.sigBlockOffset, sections)
            val digestOk = MessageDigest.isEqual(expectedDigest, parsed.digest)
            digestOk && verifyCertificateSignature(parsed)
        } catch (_: GeneralSecurityException) {
            false
        } catch (_: BufferUnderflowException) {
            false
        } catch (_: IllegalArgumentException) {
            false
        }
    }

    private fun encodeSignedData(digest: ByteArray, certDer: ByteArray): ByteArray {
        val digestEntry =
            ByteBuffer.allocate(ApkV2Codec.UINT32_BYTES * 2 + digest.size).order(ByteOrder.LITTLE_ENDIAN)
        digestEntry.putInt(ApkV2Codec.ALGO_ECDSA_SHA256).putInt(digest.size).put(digest)
        val digestsSeq = ApkV2Codec.lengthPrefixed(ApkV2Codec.lengthPrefixed(digestEntry.array()))
        val certsSeq = ApkV2Codec.lengthPrefixed(ApkV2Codec.lengthPrefixed(certDer))
        val emptyAttrs = ByteArray(ApkV2Codec.UINT32_BYTES)
        val buf =
            ByteBuffer.allocate(digestsSeq.size + certsSeq.size + emptyAttrs.size)
                .order(ByteOrder.LITTLE_ENDIAN)
        buf.put(digestsSeq).put(certsSeq).put(emptyAttrs)
        return buf.array()
    }

    private fun encodeV2Block(
        signedData: ByteArray,
        sigBytes: ByteArray,
        publicKeyDer: ByteArray,
    ): ByteArray {
        val signedDataField = ApkV2Codec.lengthPrefixed(signedData)
        val sigEntry =
            ByteBuffer.allocate(ApkV2Codec.UINT32_BYTES * 2 + sigBytes.size).order(ByteOrder.LITTLE_ENDIAN)
        sigEntry.putInt(ApkV2Codec.ALGO_ECDSA_SHA256).putInt(sigBytes.size).put(sigBytes)
        val signaturesField = ApkV2Codec.lengthPrefixed(ApkV2Codec.lengthPrefixed(sigEntry.array()))
        val publicKeyField = ApkV2Codec.lengthPrefixed(publicKeyDer)
        val signer =
            ByteBuffer.allocate(signedDataField.size + signaturesField.size + publicKeyField.size)
                .order(ByteOrder.LITTLE_ENDIAN)
                .put(signedDataField)
                .put(signaturesField)
                .put(publicKeyField)
                .array()
        return ApkV2Codec.lengthPrefixed(ApkV2Codec.lengthPrefixed(signer))
    }

    private fun assembleSignedApk(
        unsignedApk: ByteArray,
        sections: ZipSections,
        signingBlock: ByteArray,
    ): ByteArray {
        val newCdOffset = sections.cdOffset + signingBlock.size
        val eocd = unsignedApk.copyOfRange(sections.eocdOffset, unsignedApk.size)
        ApkV2Codec.writeLeInt(eocd, ApkV2Codec.EOCD_CD_OFFSET_POS, newCdOffset)
        val cdLen = sections.eocdOffset - sections.cdOffset
        val out = ByteArray(sections.cdOffset + signingBlock.size + cdLen + eocd.size)
        var pos = 0
        System.arraycopy(unsignedApk, 0, out, pos, sections.cdOffset)
        pos += sections.cdOffset
        System.arraycopy(signingBlock, 0, out, pos, signingBlock.size)
        pos += signingBlock.size
        System.arraycopy(unsignedApk, sections.cdOffset, out, pos, cdLen)
        pos += cdLen
        System.arraycopy(eocd, 0, out, pos, eocd.size)
        return out
    }

    private fun verifyCertificateSignature(parsed: ParsedV2Block): Boolean {
        val cert =
            CertificateFactory.getInstance("X.509").generateCertificate(ByteArrayInputStream(parsed.certDer))
                as X509Certificate
        val keyMatches = MessageDigest.isEqual(cert.publicKey.encoded, parsed.publicKey)
        val verifier = Signature.getInstance(SIGNATURE_ALGORITHM)
        verifier.initVerify(cert.publicKey)
        verifier.update(parsed.signedData)
        return keyMatches && verifier.verify(parsed.signature)
    }

    private fun signBytes(data: ByteArray, keyPair: KeyPair): ByteArray {
        val signer = Signature.getInstance(SIGNATURE_ALGORITHM)
        signer.initSign(keyPair.private)
        signer.update(data)
        return signer.sign()
    }
}
