package dev.caracal.backend.tracebox

import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.IOException
import java.io.RandomAccessFile
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest

data class ChunkedDownloadSpec(
    val urls: List<String>,
    val expectedSha256: String,
    val expectedSizeBytes: Long,
    val chunkSizeBytes: Long = ResumableChunkedDownloader.DEFAULT_CHUNK_SIZE_BYTES,
    val chunkSha256: List<String> = emptyList(),
    val maxBytes: Long = ResumableChunkedDownloader.DEFAULT_MAX_BYTES,
)

/**
 * Resumable HTTP downloader with optional per-chunk SHA-256 verification, corrupt-chunk rewind, bounded
 * streaming, and atomic rename upon complete digest verification.
 */
object ResumableChunkedDownloader {
    const val DEFAULT_CHUNK_SIZE_BYTES = 4L * 1024L * 1024L
    const val DEFAULT_MAX_BYTES = 512L * 1024L * 1024L
    private const val IO_BUF_BYTES = 64 * 1024
    private const val CONNECT_TIMEOUT_MS = 20_000
    private const val READ_TIMEOUT_MS = 60_000
    private const val HTTP_OK = 200
    private const val HTTP_PARTIAL = 206
    private const val HTTP_RANGE_NOT_SATISFIABLE = 416
    private const val PROGRESS_THROTTLE_NS = 100_000_000L

    fun downloadVerified(
        spec: ChunkedDownloadSpec,
        destFile: File,
        onProgress: (Long, Long) -> Unit = { _, _ -> },
    ): String {
        require(spec.urls.isNotEmpty()) { "At least one download URL is required" }
        val expectedSha = spec.expectedSha256.lowercase()
        destFile.parentFile?.mkdirs()
        val partFile = File(destFile.parentFile, "${destFile.name}.part")
        prepareExistingPart(partFile, spec)
        if (spec.expectedSizeBytes > 0L && partFile.isFile && partFile.length() == spec.expectedSizeBytes) {
            if (ChunkDigestVerifier.verifyFullAndChunks(partFile, spec, expectedSha) == null) {
                commitPart(partFile, destFile)
                return "cached"
            }
            partFile.delete()
        }
        val failures = ArrayList<String>()
        for (url in spec.urls) {
            val error = attemptMirror(url, partFile, destFile, spec, expectedSha, onProgress)
            if (error == null) return url
            failures.add("$url ($error)")
        }
        error("Failed to download verified artifact from all mirrors: ${failures.joinToString("; ")}")
    }

    private fun attemptMirror(
        url: String,
        partFile: File,
        destFile: File,
        spec: ChunkedDownloadSpec,
        expectedSha: String,
        onProgress: (Long, Long) -> Unit,
    ): String? =
        try {
            fetchWithResume(url, partFile, spec, onProgress)
            val mismatch = ChunkDigestVerifier.verifyFullAndChunks(partFile, spec, expectedSha)
            if (mismatch != null) {
                partFile.delete()
                mismatch
            } else {
                commitPart(partFile, destFile)
                null
            }
        } catch (e: IOException) {
            if (partFile.isFile && partFile.length() > spec.maxBytes) {
                partFile.delete()
            }
            e.message ?: "I/O error"
        }

    private fun prepareExistingPart(partFile: File, spec: ChunkedDownloadSpec) {
        if (!partFile.isFile) return
        val len = partFile.length()
        val tooLarge = len > spec.maxBytes || (spec.expectedSizeBytes > 0L && len > spec.expectedSizeBytes)
        if (tooLarge) {
            partFile.delete()
        } else if (spec.chunkSha256.isNotEmpty() && spec.chunkSizeBytes > 0L) {
            ChunkDigestVerifier.rewindToLastValidChunk(partFile, spec.chunkSizeBytes, spec.chunkSha256)
        }
    }

    private fun fetchWithResume(
        urlStr: String,
        partFile: File,
        spec: ChunkedDownloadSpec,
        onProgress: (Long, Long) -> Unit,
        allowRetryFull: Boolean = true,
    ) {
        val offset = if (partFile.isFile) partFile.length() else 0L
        val conn = openConnection(urlStr, offset)
        try {
            val code = conn.responseCode
            when (code) {
                HTTP_PARTIAL ->
                    handlePartialResponse(conn, urlStr, partFile, spec, offset, allowRetryFull, onProgress)
                HTTP_OK -> streamResponse(conn, partFile, 0L, spec, onProgress)
                HTTP_RANGE_NOT_SATISFIABLE ->
                    handleRangeNotSatisfiable(urlStr, partFile, spec, allowRetryFull, onProgress)
                else -> throw IOException("HTTP $code")
            }
        } finally {
            conn.disconnect()
        }
    }

    private fun handlePartialResponse(
        conn: HttpURLConnection,
        urlStr: String,
        partFile: File,
        spec: ChunkedDownloadSpec,
        offset: Long,
        allowRetryFull: Boolean,
        onProgress: (Long, Long) -> Unit,
    ) {
        val contentRange = conn.getHeaderField("Content-Range").orEmpty()
        val validRange = contentRange.startsWith("bytes $offset-")
        if (!validRange) {
            partFile.delete()
            if (allowRetryFull) {
                fetchWithResume(urlStr, partFile, spec, onProgress, allowRetryFull = false)
            } else {
                throw IOException("Unexpected Content-Range: $contentRange")
            }
        } else {
            streamResponse(conn, partFile, offset, spec, onProgress)
        }
    }

    private fun handleRangeNotSatisfiable(
        urlStr: String,
        partFile: File,
        spec: ChunkedDownloadSpec,
        allowRetryFull: Boolean,
        onProgress: (Long, Long) -> Unit,
    ) {
        val alreadyComplete =
            spec.expectedSizeBytes > 0L && partFile.isFile && partFile.length() == spec.expectedSizeBytes
        if (alreadyComplete) return
        partFile.delete()
        if (allowRetryFull) {
            fetchWithResume(urlStr, partFile, spec, onProgress, allowRetryFull = false)
        } else {
            throw IOException("HTTP 416")
        }
    }

    private fun streamResponse(
        conn: HttpURLConnection,
        partFile: File,
        startOffset: Long,
        spec: ChunkedDownloadSpec,
        onProgress: (Long, Long) -> Unit,
    ) {
        val append = startOffset > 0L
        val expectedTotal =
            when {
                spec.expectedSizeBytes > 0L -> spec.expectedSizeBytes
                conn.contentLengthLong > 0L -> startOffset + conn.contentLengthLong
                else -> 0L
            }
        conn.inputStream.use { input ->
            FileOutputStream(partFile, append).use { output ->
                val buf = ByteArray(IO_BUF_BYTES)
                var total = startOffset
                var lastProgressNs = 0L
                while (true) {
                    val n = input.read(buf)
                    if (n <= 0) break
                    total += n
                    if (total > spec.maxBytes) {
                        throw IOException("Artifact exceeds max size ${spec.maxBytes} bytes")
                    }
                    output.write(buf, 0, n)
                    val nowNs = System.nanoTime()
                    if (nowNs - lastProgressNs >= PROGRESS_THROTTLE_NS) {
                        lastProgressNs = nowNs
                        onProgress(total, expectedTotal)
                    }
                }
                if (total > startOffset) {
                    onProgress(total, expectedTotal)
                }
            }
        }
    }

    private fun commitPart(partFile: File, destFile: File) {
        if (destFile.exists()) destFile.delete()
        check(partFile.renameTo(destFile)) {
            "Failed to move ${partFile.absolutePath} to ${destFile.absolutePath}"
        }
    }

    private fun openConnection(urlStr: String, offset: Long): HttpURLConnection =
        (URL(urlStr).openConnection() as HttpURLConnection).apply {
            connectTimeout = CONNECT_TIMEOUT_MS
            readTimeout = READ_TIMEOUT_MS
            instanceFollowRedirects = true
            if (offset > 0L) {
                setRequestProperty("Range", "bytes=$offset-")
            }
        }
}

private object ChunkDigestVerifier {
    private const val IO_BUF_BYTES = 64 * 1024

    fun rewindToLastValidChunk(partFile: File, chunkSize: Long, chunkHashes: List<String>) {
        val len = partFile.length()
        val fullChunks = minOf(len / chunkSize, chunkHashes.size.toLong()).toInt()
        var validEnd = 0L
        FileInputStream(partFile).use { input ->
            for (idx in 0 until fullChunks) {
                val digest = hashExactBytes(input, chunkSize)
                if (digest != chunkHashes[idx].lowercase()) break
                validEnd += chunkSize
            }
        }
        val trailingPartialValid = len > fullChunks * chunkSize && validEnd == fullChunks * chunkSize
        if (validEnd < len && !trailingPartialValid) {
            RandomAccessFile(partFile, "rw").use { raf -> raf.setLength(validEnd) }
        }
    }

    fun verifyFullAndChunks(partFile: File, spec: ChunkedDownloadSpec, expectedSha: String): String? {
        if (spec.chunkSha256.isNotEmpty() && spec.chunkSizeBytes > 0L) {
            val chunkErr = verifyAllChunks(partFile, spec.chunkSizeBytes, spec.chunkSha256)
            if (chunkErr != null) return chunkErr
        }
        val actual = RootfsProvisioner.sha256Hex(partFile)
        return if (actual == expectedSha) {
            null
        } else {
            "SHA-256 mismatch: expected $expectedSha, got $actual"
        }
    }

    private fun verifyAllChunks(partFile: File, chunkSize: Long, chunkHashes: List<String>): String? {
        val totalLen = partFile.length()
        val expectedCount = ((totalLen + chunkSize - 1L) / chunkSize).toInt()
        if (expectedCount != chunkHashes.size) {
            return "chunk count mismatch: expected ${chunkHashes.size}, got $expectedCount"
        }
        var err: String? = null
        FileInputStream(partFile).use { input ->
            var remaining = totalLen
            for (idx in chunkHashes.indices) {
                val want = minOf(chunkSize, remaining)
                val actual = hashExactBytes(input, want)
                val expected = chunkHashes[idx].lowercase()
                if (actual != expected) {
                    err = "chunk $idx SHA-256 mismatch"
                    break
                }
                remaining -= want
            }
        }
        return err
    }

    private fun hashExactBytes(input: FileInputStream, byteCount: Long): String? {
        val md = MessageDigest.getInstance("SHA-256")
        val buf = ByteArray(IO_BUF_BYTES)
        var rem = byteCount
        while (rem > 0L) {
            val n = input.read(buf, 0, minOf(rem, buf.size.toLong()).toInt())
            if (n <= 0) return null
            md.update(buf, 0, n)
            rem -= n
        }
        return md.digest().joinToString("") { "%02x".format(it) }
    }
}
