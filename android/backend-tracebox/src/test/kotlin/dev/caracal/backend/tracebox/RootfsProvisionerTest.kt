package dev.caracal.backend.tracebox

import com.sun.net.httpserver.HttpServer
import java.io.ByteArrayInputStream
import java.io.File
import java.net.InetSocketAddress
import java.nio.file.Files
import java.security.MessageDigest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class RootfsProvisionerTest {
    @Test
    fun pinnedDebianArtifactsAreValid() {
        val hexRegex = Regex("^[0-9a-f]{64}$")
        for (arch in listOf("amd64", "arm64")) {
            val artifact = requireNotNull(RootfsProvisioner.PINNED_DEBIAN13[arch]) { "Missing $arch" }
            assertEquals(arch, artifact.arch)
            assertTrue(artifact.url.startsWith("https://"))
            assertTrue(hexRegex.matches(artifact.sha256))
            assertTrue(artifact.sizeBytes > 0L)
        }
    }

    @Test
    fun sha256HexMatchesKnownVectors() {
        val tempDir = Files.createTempDirectory("caracal-sha-").toFile()
        try {
            val emptyFile = File(tempDir, "empty.bin").apply { writeBytes(ByteArray(0)) }
            assertEquals(
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
                RootfsProvisioner.sha256Hex(emptyFile),
            )
            val helloFile =
                File(tempDir, "hello.txt").apply { writeBytes("hello\n".toByteArray(Charsets.UTF_8)) }
            assertEquals(
                "5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03",
                RootfsProvisioner.sha256Hex(helloFile),
            )
        } finally {
            tempDir.deleteRecursively()
        }
    }

    @Test
    fun tarHeaderParserHandlesUstarOctalBase256AndPaxOverride() {
        val header = ByteArray(512)
        writeAscii(header, 0, "bin/sh")
        writeAscii(header, 100, "0000755\u0000")
        writeAscii(header, 124, "00000000012\u0000")
        header[156] = '2'.code.toByte()
        writeAscii(header, 157, "/usr/bin/dash")
        writeAscii(header, 345, "usr")

        val parsed = TarHeaderParser.parseHeader(header, paxSize = null)
        assertEquals("usr/bin/sh", parsed.baseName)
        assertEquals(0b111_101_101, parsed.mode)
        assertEquals(10L, parsed.size)
        assertEquals('2', parsed.typeFlag)
        assertEquals("/usr/bin/dash", parsed.rawLink)

        // GNU base-256 size (high bit 0x80) and PAX override.
        header[124] = 0x80.toByte()
        for (i in 125 until 136) header[i] = 0
        header[134] = 0x01
        header[135] = 0x02
        assertEquals(258L, TarHeaderParser.parseHeader(header, paxSize = null).size)
        assertEquals(999L, TarHeaderParser.parseHeader(header, paxSize = 999L).size)
    }

    @Test
    fun tarStreamUtilsSanitizesPathsAndComputesRelativeLinks() {
        assertEquals("etc/passwd", TarStreamUtils.sanitizeRelPath("/../../etc/passwd"))
        assertEquals("usr/bin/tool", TarStreamUtils.sanitizeRelPath("./usr\\local\\../bin/tool"))
        assertEquals("", TarStreamUtils.sanitizeRelPath("./../.."))

        assertEquals("target", TarStreamUtils.computeRelativePath("bin/link", "bin/target"))
        assertEquals("../lib/foo.so", TarStreamUtils.computeRelativePath("usr/bin/app", "usr/lib/foo.so"))
        assertEquals("sub/file.txt", TarStreamUtils.computeRelativePath("link", "sub/file.txt"))

        val pax = "20 path=usr/local/a\n16 size=42\nmalformedline\n15 linkpath=b\n"
        val records = TarStreamUtils.parsePaxRecords(pax)
        assertEquals(listOf("path" to "usr/local/a", "size" to "42", "linkpath" to "b"), records)
    }

    @Test
    fun tarStreamUtilsExtractFileAlignsTo512ByteBlocks() {
        val payload = "caracal-tar-data".toByteArray(Charsets.UTF_8)
        val padded = ByteArray(512 + 4)
        payload.copyInto(padded, 0)
        byteArrayOf(1, 2, 3, 4).copyInto(padded, 512)

        val tempDir = Files.createTempDirectory("caracal-tar-").toFile()
        try {
            val outFile = File(tempDir, "nested/file.txt")
            val stream = ByteArrayInputStream(padded)
            TarStreamUtils.extractFile(stream, outFile, payload.size.toLong(), ByteArray(64))
            assertEquals("caracal-tar-data", outFile.readText(Charsets.UTF_8))

            val trailer = ByteArray(4)
            assertEquals(4, TarStreamUtils.readFully(stream, trailer, 4))
            assertEquals(1, trailer[0].toInt())
            assertEquals(4, trailer[3].toInt())
        } finally {
            tempDir.deleteRecursively()
        }
    }

    @Test
    fun downloadVerifiedFromUrlsFallsBackOnHttpErrorAndShaMismatch() {
        val goodPayload = "caracal-rootfs-ok".toByteArray(Charsets.UTF_8)
        val badPayload = "caracal-corrupted".toByteArray(Charsets.UTF_8)
        val expectedSha =
            MessageDigest.getInstance("SHA-256").digest(goodPayload).joinToString("") { "%02x".format(it) }
        val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        server.createContext("/err") { ex ->
            ex.sendResponseHeaders(503, -1)
            ex.close()
        }
        server.createContext("/bad") { ex ->
            ex.sendResponseHeaders(200, badPayload.size.toLong())
            ex.responseBody.use { it.write(badPayload) }
        }
        server.createContext("/good") { ex ->
            ex.sendResponseHeaders(200, goodPayload.size.toLong())
            ex.responseBody.use { it.write(goodPayload) }
        }
        server.start()
        val tempDir = Files.createTempDirectory("caracal-dl-").toFile()
        try {
            val base = "http://127.0.0.1:${server.address.port}"
            val dest = File(tempDir, "rootfs.tar.gz")
            val winner =
                RootfsProvisioner.downloadVerifiedFromUrls(
                    urls = listOf("$base/err", "$base/bad", "$base/good"),
                    expectedSha256 = expectedSha,
                    expectedSizeBytes = goodPayload.size.toLong(),
                    destFile = dest,
                )
            assertEquals("$base/good", winner)
            assertEquals("caracal-rootfs-ok", dest.readText(Charsets.UTF_8))
        } finally {
            server.stop(0)
            tempDir.deleteRecursively()
        }
    }

    private fun writeAscii(buf: ByteArray, offset: Int, text: String) {
        val bytes = text.toByteArray(Charsets.US_ASCII)
        bytes.copyInto(buf, offset)
    }
}
