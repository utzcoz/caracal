package dev.caracal.bridge

import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.MessageDigest

internal data class ZipSections(val entriesEnd: Int, val cdOffset: Int, val eocdOffset: Int)

internal data class ParsedV2Block(
    val sigBlockOffset: Int,
    val signedData: ByteArray,
    val digest: ByteArray,
    val signature: ByteArray,
    val certDer: ByteArray,
    val publicKey: ByteArray,
)

internal object ApkV2Codec {
    const val BLOCK_ID_V2 = 0x7109871a
    const val ALGO_ECDSA_SHA256 = 0x0201
    const val CHUNK_SIZE = 1024 * 1024
    const val CHUNK_PREFIX: Byte = 0xa5.toByte()
    const val TOP_LEVEL_PREFIX: Byte = 0x5a.toByte()
    const val EOCD_SIGNATURE = 0x06054b50
    const val EOCD_MIN_SIZE = 22
    const val EOCD_CD_OFFSET_POS = 16
    const val EOCD_COMMENT_LEN_POS = 20
    const val SIGNING_BLOCK_OVERHEAD = 24
    const val UINT32_BYTES = 4
    const val UINT64_BYTES = 8
    const val MAGIC_BYTES = 16
    const val DIGEST_LEN_PREFIX = 5
    const val MAX_ZIP_COMMENT = 65535
    const val BYTE_MASK = 0xff
    const val BITS_PER_BYTE = 8

    val SIG_BLOCK_MAGIC: ByteArray = "APK Sig Block 42".toByteArray(Charsets.US_ASCII)

    fun findZipSections(apk: ByteArray): ZipSections {
        val eocdOffset = findEocdOffset(apk)
        val cdOffset = readLeInt(apk, eocdOffset + EOCD_CD_OFFSET_POS)
        require(cdOffset in 0..eocdOffset) { "Invalid Central Directory offset: $cdOffset" }
        return ZipSections(entriesEnd = cdOffset, cdOffset = cdOffset, eocdOffset = eocdOffset)
    }

    fun computeChunkedSha256(apk: ByteArray, sigBlockOffset: Int, sections: ZipSections): ByteArray {
        val chunkDigests = ArrayList<ByteArray>()
        val patchedEocd = apk.copyOfRange(sections.eocdOffset, apk.size)
        writeLeInt(patchedEocd, EOCD_CD_OFFSET_POS, sigBlockOffset)

        appendSectionDigests(chunkDigests, apk, 0, sigBlockOffset)
        appendSectionDigests(chunkDigests, apk, sections.cdOffset, sections.eocdOffset)
        appendSectionDigests(chunkDigests, patchedEocd, 0, patchedEocd.size)

        val topDigest = MessageDigest.getInstance("SHA-256")
        val header = ByteBuffer.allocate(DIGEST_LEN_PREFIX).order(ByteOrder.LITTLE_ENDIAN)
        header.put(TOP_LEVEL_PREFIX).putInt(chunkDigests.size)
        topDigest.update(header.array())
        chunkDigests.forEach { topDigest.update(it) }
        return topDigest.digest()
    }

    fun wrapSigningBlock(v2BlockValue: ByteArray): ByteArray {
        val pairValueLen = UINT32_BYTES + v2BlockValue.size
        val pairsSize = UINT64_BYTES + pairValueLen
        val sizeOfBlock = pairsSize + UINT64_BYTES + MAGIC_BYTES
        val totalSize = UINT64_BYTES + sizeOfBlock
        val buf = ByteBuffer.allocate(totalSize).order(ByteOrder.LITTLE_ENDIAN)
        buf.putLong(sizeOfBlock.toLong())
        buf.putLong(pairValueLen.toLong())
        buf.putInt(BLOCK_ID_V2)
        buf.put(v2BlockValue)
        buf.putLong(sizeOfBlock.toLong())
        buf.put(SIG_BLOCK_MAGIC)
        return buf.array()
    }

    fun lengthPrefixed(payload: ByteArray): ByteArray {
        val buf = ByteBuffer.allocate(UINT32_BYTES + payload.size).order(ByteOrder.LITTLE_ENDIAN)
        buf.putInt(payload.size)
        buf.put(payload)
        return buf.array()
    }

    fun readLengthPrefixed(buf: ByteBuffer): ByteArray {
        val len = buf.int
        require(len >= 0 && len <= buf.remaining()) { "Invalid length prefix: $len" }
        val out = ByteArray(len)
        buf.get(out)
        return out
    }

    fun readLeInt(data: ByteArray, offset: Int): Int {
        require(offset >= 0 && offset + UINT32_BYTES <= data.size) { "Offset out of bounds: $offset" }
        return ByteBuffer.wrap(data, offset, UINT32_BYTES).order(ByteOrder.LITTLE_ENDIAN).int
    }

    fun readLeLong(data: ByteArray, offset: Int): Long {
        require(offset >= 0 && offset + UINT64_BYTES <= data.size) { "Offset out of bounds: $offset" }
        return ByteBuffer.wrap(data, offset, UINT64_BYTES).order(ByteOrder.LITTLE_ENDIAN).long
    }

    fun writeLeInt(data: ByteArray, offset: Int, value: Int) {
        ByteBuffer.wrap(data, offset, UINT32_BYTES).order(ByteOrder.LITTLE_ENDIAN).putInt(value)
    }

    private fun findEocdOffset(apk: ByteArray): Int {
        require(apk.size >= EOCD_MIN_SIZE) { "APK too small to contain EOCD" }
        val minOffset = maxOf(0, apk.size - EOCD_MIN_SIZE - MAX_ZIP_COMMENT)
        var found = -1
        for (i in (apk.size - EOCD_MIN_SIZE) downTo minOffset) {
            if (readLeInt(apk, i) == EOCD_SIGNATURE) {
                val commentLen =
                    (apk[i + EOCD_COMMENT_LEN_POS].toInt() and BYTE_MASK) or
                        ((apk[i + EOCD_COMMENT_LEN_POS + 1].toInt() and BYTE_MASK) shl BITS_PER_BYTE)
                if (i + EOCD_MIN_SIZE + commentLen == apk.size) {
                    found = i
                    break
                }
            }
        }
        require(found >= 0) { "ZIP End of Central Directory record not found" }
        return found
    }

    private fun appendSectionDigests(out: MutableList<ByteArray>, data: ByteArray, start: Int, end: Int) {
        require(start in 0..end && end <= data.size) { "Invalid section bounds: $start..$end" }
        val prefix = ByteBuffer.allocate(DIGEST_LEN_PREFIX).order(ByteOrder.LITTLE_ENDIAN)
        var pos = start
        while (pos < end) {
            val len = minOf(CHUNK_SIZE, end - pos)
            val md = MessageDigest.getInstance("SHA-256")
            prefix.clear()
            prefix.put(CHUNK_PREFIX).putInt(len)
            md.update(prefix.array())
            md.update(data, pos, len)
            out.add(md.digest())
            pos += len
        }
    }
}
