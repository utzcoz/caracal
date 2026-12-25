package dev.caracal.bridge

import java.nio.ByteBuffer
import java.nio.ByteOrder

internal object ApkV2BlockParser {
    fun parseV2Block(apk: ByteArray, cdOffset: Int): ParsedV2Block {
        require(cdOffset >= ApkV2Codec.SIGNING_BLOCK_OVERHEAD) { "Missing APK Signing Block" }
        val magicStart = cdOffset - ApkV2Codec.MAGIC_BYTES
        val magic = apk.copyOfRange(magicStart, cdOffset)
        require(magic.contentEquals(ApkV2Codec.SIG_BLOCK_MAGIC)) { "Invalid APK Signing Block magic" }

        val footerSize = ApkV2Codec.readLeLong(apk, magicStart - ApkV2Codec.UINT64_BYTES)
        val sigBlockOffsetLong = cdOffset.toLong() - ApkV2Codec.UINT64_BYTES - footerSize
        require(sigBlockOffsetLong in 0..cdOffset.toLong()) { "Invalid signing block size: $footerSize" }
        val sigBlockOffset = sigBlockOffsetLong.toInt()
        val headerSize = ApkV2Codec.readLeLong(apk, sigBlockOffset)
        require(headerSize == footerSize) { "Signing block size mismatch" }

        val v2Value =
            findPairValue(apk, sigBlockOffset + ApkV2Codec.UINT64_BYTES, magicStart - ApkV2Codec.UINT64_BYTES)
        return parseSigner(sigBlockOffset, v2Value)
    }

    private fun findPairValue(apk: ByteArray, start: Int, end: Int): ByteArray {
        val buf = ByteBuffer.wrap(apk, start, end - start).order(ByteOrder.LITTLE_ENDIAN)
        while (buf.remaining() >= ApkV2Codec.UINT64_BYTES) {
            val pairLen = buf.long
            require(pairLen >= ApkV2Codec.UINT32_BYTES && pairLen <= buf.remaining()) {
                "Malformed ID-value pair"
            }
            val id = buf.int
            val valueLen = (pairLen - ApkV2Codec.UINT32_BYTES).toInt()
            val value = ByteArray(valueLen)
            buf.get(value)
            if (id == ApkV2Codec.BLOCK_ID_V2) {
                return value
            }
        }
        throw IllegalArgumentException("APK Signature Scheme v2 block not found")
    }

    private fun parseSigner(sigBlockOffset: Int, v2Value: ByteArray): ParsedV2Block {
        val signersBuf = wrapLe(ApkV2Codec.readLengthPrefixed(wrapLe(v2Value)))
        val signerBuf = wrapLe(ApkV2Codec.readLengthPrefixed(signersBuf))
        val signedData = ApkV2Codec.readLengthPrefixed(signerBuf)
        val signatures = ApkV2Codec.readLengthPrefixed(signerBuf)
        val publicKey = ApkV2Codec.readLengthPrefixed(signerBuf)

        val signedBuf = wrapLe(signedData)
        val digest = findAlgoEntry(ApkV2Codec.readLengthPrefixed(signedBuf))
        val certsBuf = wrapLe(ApkV2Codec.readLengthPrefixed(signedBuf))
        val certDer = ApkV2Codec.readLengthPrefixed(certsBuf)
        val signature = findAlgoEntry(signatures)

        return ParsedV2Block(sigBlockOffset, signedData, digest, signature, certDer, publicKey)
    }

    private fun findAlgoEntry(sequenceBytes: ByteArray): ByteArray {
        val seqBuf = wrapLe(sequenceBytes)
        while (seqBuf.hasRemaining()) {
            val entryBuf = wrapLe(ApkV2Codec.readLengthPrefixed(seqBuf))
            val algoId = entryBuf.int
            val payload = ApkV2Codec.readLengthPrefixed(entryBuf)
            if (algoId == ApkV2Codec.ALGO_ECDSA_SHA256) {
                return payload
            }
        }
        throw IllegalArgumentException("ECDSA-SHA256 entry (0x0201) not found")
    }

    private fun wrapLe(bytes: ByteArray): ByteBuffer = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
}
