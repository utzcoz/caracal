package dev.caracal.backend.tracebox

import java.io.BufferedReader
import java.io.File
import java.io.OutputStream
import java.net.InetAddress
import java.net.ServerSocket
import java.nio.file.Files
import java.security.MessageDigest
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class ResumableChunkedDownloaderTest {
    @Test
    fun resumesPartialDownloadWithHttp206AndVerifiesRangeHeader() {
        val dir = Files.createTempDirectory("caracal-dl-206-").toFile()
        try {
            val payload = ByteArray(160) { i -> (i * 3 + 7).toByte() }
            val chunkSize = 64L
            val chunks = chunkHashes(payload, chunkSize.toInt())
            val dest = File(dir, "rootfs.bin")
            File(dir, "rootfs.bin.part").writeBytes(payload.copyOfRange(0, 64))
            val seenRanges = CopyOnWriteArrayList<String?>()

            serveRangeHttp(payload, allowRange = true, seenRanges = seenRanges) { baseUrl ->
                val spec =
                    ChunkedDownloadSpec(
                        urls = listOf("$baseUrl/artifact"),
                        expectedSha256 = sha256Hex(payload),
                        expectedSizeBytes = payload.size.toLong(),
                        chunkSizeBytes = chunkSize,
                        chunkSha256 = chunks,
                    )
                val used = ResumableChunkedDownloader.downloadVerified(spec, dest)
                assertEquals("$baseUrl/artifact", used)
            }
            assertEquals(listOf("bytes=64-"), seenRanges)
            assertArrayEquals(payload, dest.readBytes())
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun rewindsCorruptLeadingChunkBeforeResuming() {
        val dir = Files.createTempDirectory("caracal-dl-rewind-").toFile()
        try {
            val payload = ByteArray(160) { i -> (i + 11).toByte() }
            val chunkSize = 64
            val chunks = chunkHashes(payload, chunkSize)
            val corruptPart = payload.copyOfRange(0, 128)
            corruptPart[70] = (corruptPart[70].toInt() xor 0xFF).toByte()
            val dest = File(dir, "rootfs.bin")
            File(dir, "rootfs.bin.part").writeBytes(corruptPart)
            val seenRanges = CopyOnWriteArrayList<String?>()

            serveRangeHttp(payload, allowRange = true, seenRanges = seenRanges) { baseUrl ->
                val spec =
                    ChunkedDownloadSpec(
                        urls = listOf("$baseUrl/artifact"),
                        expectedSha256 = sha256Hex(payload),
                        expectedSizeBytes = payload.size.toLong(),
                        chunkSizeBytes = chunkSize.toLong(),
                        chunkSha256 = chunks,
                    )
                ResumableChunkedDownloader.downloadVerified(spec, dest)
            }
            assertEquals(listOf("bytes=64-"), seenRanges)
            assertArrayEquals(payload, dest.readBytes())
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun fallsBackToHttp200OverwriteWhenServerIgnoresRange() {
        val dir = Files.createTempDirectory("caracal-dl-200-").toFile()
        try {
            val payload = "full-http-200-payload-0123456789".toByteArray(Charsets.UTF_8)
            val dest = File(dir, "artifact.bin")
            File(dir, "artifact.bin.part").writeBytes(payload.copyOfRange(0, 8))
            val seenRanges = CopyOnWriteArrayList<String?>()

            serveRangeHttp(payload, allowRange = false, seenRanges = seenRanges) { baseUrl ->
                val spec =
                    ChunkedDownloadSpec(
                        urls = listOf("$baseUrl/artifact"),
                        expectedSha256 = sha256Hex(payload),
                        expectedSizeBytes = payload.size.toLong(),
                    )
                ResumableChunkedDownloader.downloadVerified(spec, dest)
            }
            assertEquals(listOf("bytes=8-"), seenRanges)
            assertArrayEquals(payload, dest.readBytes())
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun handlesHttp416BothWhenCompleteAndWhenOversized() {
        val dir = Files.createTempDirectory("caracal-dl-416-").toFile()
        try {
            val payload = "exact-complete-payload".toByteArray(Charsets.UTF_8)
            val dest = File(dir, "done.bin")
            File(dir, "done.bin.part").writeBytes(payload)
            val spec =
                ChunkedDownloadSpec(
                    urls = listOf("http://127.0.0.1:1/unused"),
                    expectedSha256 = sha256Hex(payload),
                    expectedSizeBytes = payload.size.toLong(),
                )
            assertEquals("cached", ResumableChunkedDownloader.downloadVerified(spec, dest))
            assertArrayEquals(payload, dest.readBytes())

            // Oversized stale .part should be deleted and re-fetched cleanly.
            val dest2 = File(dir, "oversized.bin")
            File(dir, "oversized.bin.part").writeBytes(ByteArray(payload.size + 50))
            serveRangeHttp(payload, allowRange = true, seenRanges = CopyOnWriteArrayList()) { baseUrl ->
                val spec2 = spec.copy(urls = listOf("$baseUrl/artifact"))
                ResumableChunkedDownloader.downloadVerified(spec2, dest2)
            }
            assertArrayEquals(payload, dest2.readBytes())
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun failsOverToSecondMirrorOnChunkOrFullDigestMismatch() {
        val dir = Files.createTempDirectory("caracal-dl-failover-").toFile()
        try {
            val good = ByteArray(100) { i -> (i * 5).toByte() }
            val bad = good.copyOf().also { it[10] = (it[10].toInt() xor 0x5A).toByte() }
            val dest = File(dir, "artifact.bin")
            val chunks = chunkHashes(good, 64)

            serveRoutes(mapOf("/bad" to bad, "/good" to good)) { baseUrl ->
                val spec =
                    ChunkedDownloadSpec(
                        urls = listOf("$baseUrl/bad", "$baseUrl/good"),
                        expectedSha256 = sha256Hex(good),
                        expectedSizeBytes = good.size.toLong(),
                        chunkSizeBytes = 64L,
                        chunkSha256 = chunks,
                    )
                val winner = ResumableChunkedDownloader.downloadVerified(spec, dest)
                assertEquals("$baseUrl/good", winner)
                assertArrayEquals(good, dest.readBytes())
                assertTrue(dest.isFile)
            }
        } finally {
            dir.deleteRecursively()
        }
    }

    private fun serveRangeHttp(
        payload: ByteArray,
        allowRange: Boolean,
        seenRanges: MutableList<String?>,
        block: (String) -> Unit,
    ) {
        ServerSocket(0, 4, InetAddress.getByName("127.0.0.1")).use { server ->
            val running = AtomicBoolean(true)
            val worker =
                thread(isDaemon = true) {
                    while (running.get()) {
                        val socket = runCatching { server.accept() }.getOrNull() ?: break
                        socket.use { client ->
                            val reader = client.getInputStream().bufferedReader()
                            reader.readLine()
                            val rangeHdr = readRangeHeader(reader)
                            seenRanges.add(rangeHdr)
                            writeRangeResponse(client.getOutputStream(), payload, allowRange, rangeHdr)
                        }
                    }
                }
            try {
                block("http://127.0.0.1:${server.localPort}")
            } finally {
                running.set(false)
                server.close()
                worker.join(2_000)
            }
        }
    }

    private fun readRangeHeader(reader: BufferedReader): String? {
        var rangeHdr: String? = null
        while (true) {
            val line = reader.readLine()
            if (line.isNullOrEmpty()) break
            if (line.startsWith("Range:", ignoreCase = true)) {
                rangeHdr = line.substringAfter(':').trim()
            }
        }
        return rangeHdr
    }

    private fun writeRangeResponse(
        out: OutputStream,
        payload: ByteArray,
        allowRange: Boolean,
        rangeHdr: String?,
    ) {
        val start =
            if (allowRange && rangeHdr?.startsWith("bytes=") == true) {
                rangeHdr.removePrefix("bytes=").substringBefore('-').toIntOrNull() ?: 0
            } else {
                -1
            }
        if (start in 0 until payload.size) {
            val slice = payload.copyOfRange(start, payload.size)
            val hdr =
                "HTTP/1.1 206 Partial Content\r\n" +
                    "Content-Range: bytes $start-${payload.size - 1}/${payload.size}\r\n" +
                    "Content-Length: ${slice.size}\r\nConnection: close\r\n\r\n"
            out.write(hdr.toByteArray(Charsets.US_ASCII))
            out.write(slice)
        } else if (start >= payload.size) {
            val hdr =
                "HTTP/1.1 416 Range Not Satisfiable\r\n" +
                    "Content-Range: bytes */${payload.size}\r\n" +
                    "Content-Length: 0\r\nConnection: close\r\n\r\n"
            out.write(hdr.toByteArray(Charsets.US_ASCII))
        } else {
            val hdr = "HTTP/1.1 200 OK\r\nContent-Length: ${payload.size}\r\nConnection: close\r\n\r\n"
            out.write(hdr.toByteArray(Charsets.US_ASCII))
            out.write(payload)
        }
        out.flush()
    }

    private fun serveRoutes(routes: Map<String, ByteArray>, block: (String) -> Unit) {
        ServerSocket(0, 4, InetAddress.getByName("127.0.0.1")).use { server ->
            val running = AtomicBoolean(true)
            val worker =
                thread(isDaemon = true) {
                    while (running.get()) {
                        val socket = runCatching { server.accept() }.getOrNull() ?: break
                        socket.use { client ->
                            val line = client.getInputStream().bufferedReader().readLine().orEmpty()
                            val path = line.split(' ').getOrNull(1).orEmpty()
                            val body = routes[path]
                            val status = if (body != null) "200 OK" else "404 Not Found"
                            val payload = body ?: ByteArray(0)
                            val hdr =
                                "HTTP/1.1 $status\r\nContent-Length: ${payload.size}\r\n" +
                                    "Connection: close\r\n\r\n"
                            val out = client.getOutputStream()
                            out.write(hdr.toByteArray(Charsets.US_ASCII))
                            out.write(payload)
                            out.flush()
                        }
                    }
                }
            try {
                block("http://127.0.0.1:${server.localPort}")
            } finally {
                running.set(false)
                server.close()
                worker.join(2_000)
            }
        }
    }

    private fun chunkHashes(payload: ByteArray, chunkSize: Int): List<String> {
        val out = ArrayList<String>()
        var offset = 0
        while (offset < payload.size) {
            val end = minOf(offset + chunkSize, payload.size)
            out.add(sha256Hex(payload.copyOfRange(offset, end)))
            offset = end
        }
        return out
    }

    private fun sha256Hex(bytes: ByteArray): String =
        MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }
}
