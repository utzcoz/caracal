package dev.caracal.app

import java.io.File
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream

internal data class TarHeader(
    val name: String,
    val size: Long,
    val mode: Int,
    val typeFlag: Char,
    val linkName: String = "",
)

/**
 * Pure-Kotlin POSIX `ustar` tar reader and writer with GNU LongName (`L`) support for [MesaPackManager] and
 * [WorkspaceBackupManager].
 */
internal object PosixTarIo {
    const val TAR_BLOCK = 512
    const val MODE_FILE = 0b110_100_100
    const val MODE_EXEC = 0b111_101_101
    const val MODE_LINK = 0b111_111_111
    const val EXEC_OWNER_BIT = 0b001_000_000
    const val TYPE_FILE = '0'
    const val TYPE_LINK = '2'
    const val TYPE_DIR = '5'
    private const val TYPE_GNU_LONG_NAME = 'L'

    private const val NAME_OFF = 0
    private const val NAME_LEN = 100
    private const val MODE_OFF = 100
    private const val MODE_LEN = 8
    private const val UID_OFF = 108
    private const val GID_OFF = 116
    private const val ID_LEN = 8
    private const val SIZE_OFF = 124
    private const val SIZE_LEN = 12
    private const val MTIME_OFF = 136
    private const val MTIME_LEN = 12
    private const val CHKSUM_OFF = 148
    private const val CHKSUM_LEN = 8
    private const val CHKSUM_DIGITS = 6
    private const val CHKSUM_NUL_IDX = 154
    private const val CHKSUM_SPACE_IDX = 155
    private const val TYPEFLAG_IDX = 156
    private const val LINK_OFF = 157
    private const val LINK_LEN = 100
    private const val MAGIC_OFF = 257
    private const val MAGIC_LEN = 6
    private const val VERSION_OFF = 263
    private const val VERSION_LEN = 2
    private const val PREFIX_OFF = 345
    private const val PREFIX_LEN = 155

    private const val OCTAL_RADIX = 8
    private const val BYTE_MASK = 0xFF
    private const val COPY_BUF_BYTES = 8192
    private const val TRASH_BUF_BYTES = 4096
    private const val MAX_LONG_NAME_BYTES = 64 * 1024
    private const val MODE_DIGITS = 7
    private const val SIZE_DIGITS = 11
    private const val DEFAULT_ID_OCTAL = "0001750"
    private const val ZERO_MTIME = "00000000000"
    private const val USTAR_MAGIC = "ustar"
    private const val USTAR_VERSION = "00"

    fun readNextHeader(input: InputStream): TarHeader? {
        val header = ByteArray(TAR_BLOCK)
        var longName: String? = null
        var result: TarHeader? = null
        while (result == null && TarHeaderParser.readFullyOrEof(input, header)) {
            if (header.all { it == 0.toByte() }) break
            val typeFlag = header[TYPEFLAG_IDX].toInt().toChar()
            val size = TarHeaderParser.parseOctal(header, SIZE_OFF, SIZE_LEN, OCTAL_RADIX)
            if (typeFlag == TYPE_GNU_LONG_NAME && size in 1..MAX_LONG_NAME_BYTES) {
                val raw = readExact(input, size.toInt())
                skipPadding(input, size)
                longName = raw.toString(Charsets.UTF_8).trimEnd('\u0000')
            } else {
                val baseName = TarHeaderParser.parseString(header, NAME_OFF, NAME_LEN)
                val prefix = TarHeaderParser.parseString(header, PREFIX_OFF, PREFIX_LEN)
                val resolvedName = longName ?: if (prefix.isNotEmpty()) "$prefix/$baseName" else baseName
                result =
                    TarHeader(
                        name = resolvedName,
                        size = size,
                        mode = TarHeaderParser.parseOctal(header, MODE_OFF, MODE_LEN, OCTAL_RADIX).toInt(),
                        typeFlag = typeFlag,
                        linkName = TarHeaderParser.parseString(header, LINK_OFF, LINK_LEN),
                    )
            }
        }
        return result
    }

    fun readExact(input: InputStream, len: Int): ByteArray {
        val out = ByteArray(len)
        var off = 0
        while (off < len) {
            val n = input.read(out, off, len - off)
            if (n < 0) throw IOException("Truncated tar entry data")
            off += n
        }
        return out
    }

    fun copyExactToFile(input: InputStream, size: Long, dest: File) {
        val buf = ByteArray(COPY_BUF_BYTES)
        var remaining = size
        dest.outputStream().use { out ->
            while (remaining > 0) {
                val want = minOf(buf.size.toLong(), remaining).toInt()
                val n = input.read(buf, 0, want)
                if (n < 0) throw IOException("Truncated tar file entry")
                out.write(buf, 0, n)
                remaining -= n
            }
        }
    }

    fun skipPadding(input: InputStream, size: Long) {
        val pad = (TAR_BLOCK - (size % TAR_BLOCK)) % TAR_BLOCK
        if (pad > 0) skipExact(input, pad)
    }

    fun skipPadded(input: InputStream, size: Long) {
        val pad = (TAR_BLOCK - (size % TAR_BLOCK)) % TAR_BLOCK
        skipExact(input, size + pad)
    }

    fun skipExact(input: InputStream, count: Long) {
        var left = count
        val trash = ByteArray(TRASH_BUF_BYTES)
        while (left > 0) {
            val n = input.read(trash, 0, minOf(trash.size.toLong(), left).toInt())
            if (n < 0) break
            left -= n
        }
    }

    fun writeEntry(out: OutputStream, header: TarHeader) = PosixTarWriter.writeEntry(out, header)

    fun writePadding(out: OutputStream, size: Long) = PosixTarWriter.writePadding(out, size)

    fun writeEof(out: OutputStream) = PosixTarWriter.writeEof(out)
}

private object TarHeaderParser {
    fun readFullyOrEof(input: InputStream, buf: ByteArray): Boolean {
        var off = 0
        while (off < buf.size) {
            val n = input.read(buf, off, buf.size - off)
            if (n < 0) return if (off == 0) false else throw IOException("Truncated tar header")
            off += n
        }
        return true
    }

    fun parseString(buf: ByteArray, offset: Int, len: Int): String {
        val end = (offset + len).coerceAtMost(buf.size)
        var nul = offset
        while (nul < end && buf[nul] != 0.toByte()) nul++
        return String(buf, offset, nul - offset, Charsets.UTF_8)
    }

    fun parseOctal(buf: ByteArray, offset: Int, len: Int, radix: Int): Long {
        val raw = parseString(buf, offset, len).trim()
        return if (raw.isEmpty()) 0L else raw.toLongOrNull(radix) ?: 0L
    }
}

private object PosixTarWriter {
    private const val TAR_BLOCK = PosixTarIo.TAR_BLOCK
    private const val NAME_OFF = 0
    private const val NAME_LEN = 100
    private const val MODE_OFF = 100
    private const val MODE_LEN = 8
    private const val UID_OFF = 108
    private const val GID_OFF = 116
    private const val ID_LEN = 8
    private const val SIZE_OFF = 124
    private const val SIZE_LEN = 12
    private const val MTIME_OFF = 136
    private const val MTIME_LEN = 12
    private const val CHKSUM_OFF = 148
    private const val CHKSUM_LEN = 8
    private const val CHKSUM_DIGITS = 6
    private const val CHKSUM_NUL_IDX = 154
    private const val CHKSUM_SPACE_IDX = 155
    private const val TYPEFLAG_IDX = 156
    private const val LINK_OFF = 157
    private const val LINK_LEN = 100
    private const val MAGIC_OFF = 257
    private const val MAGIC_LEN = 6
    private const val VERSION_OFF = 263
    private const val VERSION_LEN = 2
    private const val PREFIX_OFF = 345
    private const val PREFIX_LEN = 155
    private const val OCTAL_RADIX = 8
    private const val BYTE_MASK = 0xFF
    private const val MODE_DIGITS = 7
    private const val SIZE_DIGITS = 11
    private const val DEFAULT_ID_OCTAL = "0001750"
    private const val ZERO_MTIME = "00000000000"
    private const val USTAR_MAGIC = "ustar"
    private const val USTAR_VERSION = "00"

    fun writeEntry(out: OutputStream, header: TarHeader) {
        val (namePart, prefixPart) = splitUstarPath(header.name)
        val buf = ByteArray(TAR_BLOCK)
        System.arraycopy(namePart, 0, buf, NAME_OFF, namePart.size)
        if (prefixPart.isNotEmpty()) {
            System.arraycopy(prefixPart, 0, buf, PREFIX_OFF, prefixPart.size)
        }
        writeAscii(buf, MODE_OFF, MODE_LEN, header.mode.toString(OCTAL_RADIX).padStart(MODE_DIGITS, '0'))
        writeAscii(buf, UID_OFF, ID_LEN, DEFAULT_ID_OCTAL)
        writeAscii(buf, GID_OFF, ID_LEN, DEFAULT_ID_OCTAL)
        writeAscii(buf, SIZE_OFF, SIZE_LEN, header.size.toString(OCTAL_RADIX).padStart(SIZE_DIGITS, '0'))
        writeAscii(buf, MTIME_OFF, MTIME_LEN, ZERO_MTIME)
        for (idx in CHKSUM_OFF until CHKSUM_OFF + CHKSUM_LEN) {
            buf[idx] = ' '.code.toByte()
        }
        buf[TYPEFLAG_IDX] = header.typeFlag.code.toByte()
        val linkBytes = header.linkName.toByteArray(Charsets.UTF_8)
        if (linkBytes.size > LINK_LEN) {
            throw IOException("Tar symlink target exceeds $LINK_LEN-byte ustar limit: ${header.linkName}")
        }
        System.arraycopy(linkBytes, 0, buf, LINK_OFF, linkBytes.size)
        writeAscii(buf, MAGIC_OFF, MAGIC_LEN, USTAR_MAGIC)
        writeAscii(buf, VERSION_OFF, VERSION_LEN, USTAR_VERSION)
        val checksum = buf.sumOf { it.toInt() and BYTE_MASK }
        val sumStr = checksum.toString(OCTAL_RADIX).padStart(CHKSUM_DIGITS, '0')
        System.arraycopy(sumStr.toByteArray(Charsets.US_ASCII), 0, buf, CHKSUM_OFF, CHKSUM_DIGITS)
        buf[CHKSUM_NUL_IDX] = 0
        buf[CHKSUM_SPACE_IDX] = ' '.code.toByte()
        out.write(buf)
    }

    fun writePadding(out: OutputStream, size: Long) {
        val pad = ((TAR_BLOCK - (size % TAR_BLOCK)) % TAR_BLOCK).toInt()
        if (pad > 0) out.write(ByteArray(pad))
    }

    fun writeEof(out: OutputStream) {
        out.write(ByteArray(TAR_BLOCK * 2))
    }

    private fun splitUstarPath(path: String): Pair<ByteArray, ByteArray> {
        val raw = path.toByteArray(Charsets.UTF_8)
        if (raw.size <= NAME_LEN) return raw to ByteArray(0)
        var splitAt = path.lastIndexOf('/')
        while (splitAt > 0) {
            val prefixBytes = path.substring(0, splitAt).toByteArray(Charsets.UTF_8)
            val nameBytes = path.substring(splitAt + 1).toByteArray(Charsets.UTF_8)
            if (prefixBytes.size <= PREFIX_LEN && nameBytes.size in 1..NAME_LEN) {
                return nameBytes to prefixBytes
            }
            splitAt = path.lastIndexOf('/', splitAt - 1)
        }
        throw IOException("Tar path exceeds ustar prefix+name limit: $path")
    }

    private fun writeAscii(buf: ByteArray, off: Int, len: Int, value: String) {
        val bytes = value.toByteArray(Charsets.US_ASCII)
        System.arraycopy(bytes, 0, buf, off, minOf(bytes.size, len - 1))
    }
}
