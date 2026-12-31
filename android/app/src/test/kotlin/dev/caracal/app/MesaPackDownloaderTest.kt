package dev.caracal.app

import dev.caracal.backend.tracebox.DebianMirrorPreset
import dev.caracal.backend.tracebox.DebianMirrorSelection
import java.io.ByteArrayOutputStream
import java.net.InetAddress
import java.net.ServerSocket
import java.nio.file.Files
import java.security.KeyPairGenerator
import java.security.MessageDigest
import java.security.PrivateKey
import java.security.Signature
import java.util.Base64
import java.util.concurrent.atomic.AtomicBoolean
import java.util.zip.GZIPOutputStream
import kotlin.concurrent.thread
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class MesaPackDownloaderTest {
    @Test
    fun parseManifestValidatesFieldsAndRejectsBadInputs() {
        val validSha = "a".repeat(64)
        val parsed =
            MesaPackDownloader.parseMesaManifest(
                """{"version":"25.0.0","arch":"arm64","archive":"caracal-mesa-25.0.0-arm64.tar.gz",""" +
                    """"sha256":"$validSha","sizeBytes":1024}""",
            )
        assertEquals("25.0.0", parsed.version)
        assertEquals("arm64", parsed.arch)
        assertEquals("caracal-mesa-25.0.0-arm64.tar.gz", parsed.archive)
        assertEquals(validSha, parsed.sha256)
        assertEquals(1024L, parsed.sizeBytes)

        assertThrows(IllegalArgumentException::class.java) {
            MesaPackDownloader.parseMesaManifest(
                """{"version":"25.0.0","archive":"../bad.tar.gz","sha256":"$validSha","sizeBytes":10}""",
            )
        }
        assertThrows(IllegalArgumentException::class.java) {
            MesaPackDownloader.parseMesaManifest(
                """{"version":"25.0.0","archive":"ok.tar.gz","sha256":"xyz","sizeBytes":10}""",
            )
        }
        assertThrows(IllegalArgumentException::class.java) {
            MesaPackDownloader.parseMesaManifest(
                """{"version":"25.0.0","archive":"ok.tar.gz","sha256":"$validSha","sizeBytes":0}""",
            )
        }
    }

    @Test
    fun resolveCandidateUrlsAppliesMirrorProxiesAndFallback() {
        val raw = "https://github.com/utzcoz/caracal/releases/latest/download/mesa-manifest-arm64.json"
        assertEquals(listOf(raw), MesaPackDownloader.resolveCandidateUrls(raw, DebianMirrorSelection.DEFAULT))

        val tuna =
            MesaPackDownloader.resolveCandidateUrls(
                raw,
                DebianMirrorSelection(preset = DebianMirrorPreset.TUNA),
            )
        assertTrue(tuna.first().startsWith("https://gh-proxy.com/"))
        assertEquals(raw, tuna.last())

        val custom =
            MesaPackDownloader.resolveCandidateUrls(
                raw,
                DebianMirrorSelection(
                    preset = DebianMirrorPreset.CUSTOM,
                    customRootfsMirror = "https://mirror.example.com/proxy/",
                ),
            )
        assertEquals(listOf("https://mirror.example.com/proxy/$raw", raw), custom)
    }

    @Test
    fun downloadAndInstallVerifiesEd25519SignatureAndSha256() {
        val kp = KeyPairGenerator.getInstance("Ed25519").generateKeyPair()
        val pubB64 = Base64.getEncoder().encodeToString(kp.public.encoded)
        val archive = buildTinyMesaArchive()
        val goodSha = sha256Hex(archive)
        val goodManifest =
            ("""{"version":"25.0.1","arch":"arm64","archive":"mesa.tar.gz",""" +
                    """"sha256":"$goodSha","sizeBytes":${archive.size}}""")
                .toByteArray(Charsets.UTF_8)
        val goodSig = signBase64(kp.private, goodManifest)
        val badManifest =
            ("""{"version":"25.0.1","arch":"arm64","archive":"mesa.tar.gz",""" +
                    """"sha256":"${"0".repeat(64)}","sizeBytes":${archive.size}}""")
                .toByteArray(Charsets.UTF_8)
        val badSig = signBase64(kp.private, badManifest)

        val okStatus =
            runDownloadCase(
                    pubB64,
                    mapOf(
                        "/mesa-manifest-arm64.json" to goodManifest,
                        "/mesa-manifest-arm64.json.sig" to goodSig,
                        "/mesa.tar.gz" to archive,
                    ),
                )
                .getOrThrow()
        assertTrue(okStatus.installed)
        assertEquals("25.0.1", okStatus.version)
        assertTrue(okStatus.hasVirtioIcd)

        val tamperedRes =
            runDownloadCase(
                pubB64,
                mapOf(
                    "/mesa-manifest-arm64.json" to goodManifest.copyOf().also { it[0] = ' '.code.toByte() },
                    "/mesa-manifest-arm64.json.sig" to goodSig,
                    "/mesa.tar.gz" to archive,
                ),
            )
        assertTrue(tamperedRes.isFailure)
        assertTrue(tamperedRes.exceptionOrNull() is SecurityException)

        val noSigRes =
            runDownloadCase(
                pubB64,
                mapOf("/mesa-manifest-arm64.json" to goodManifest, "/mesa.tar.gz" to archive),
            )
        assertTrue(noSigRes.isFailure)

        val badShaRes =
            runDownloadCase(
                pubB64,
                mapOf(
                    "/mesa-manifest-arm64.json" to badManifest,
                    "/mesa-manifest-arm64.json.sig" to badSig,
                    "/mesa.tar.gz" to archive,
                ),
            )
        assertTrue(badShaRes.isFailure)
    }

    private fun runDownloadCase(
        pubB64: String,
        routes: Map<String, ByteArray>,
    ): Result<MesaPackStatus> {
        val rootfs = Files.createTempDirectory("caracal-mesa-dl-").toFile()
        return try {
            var res: Result<MesaPackStatus> = Result.failure(IllegalStateException("not run"))
            serveHttp(routes) { baseUrl ->
                res =
                    MesaPackDownloader.downloadAndInstall(
                        manifestUrl = "$baseUrl/mesa-manifest-arm64.json",
                        pubkeyBase64 = pubB64,
                        rootfsDir = rootfs,
                        mirrorSelection = DebianMirrorSelection.DEFAULT,
                        allowLoopbackHttp = true,
                    )
                if (res.isFailure) {
                    assertFalse(MesaPackManager.inspect(rootfs).installed)
                }
            }
            res
        } finally {
            rootfs.deleteRecursively()
        }
    }

    private fun signBase64(privateKey: PrivateKey, payload: ByteArray): ByteArray {
        val sig =
            Signature.getInstance("Ed25519")
                .apply {
                    initSign(privateKey)
                    update(payload)
                }
                .sign()
        return Base64.getEncoder().encodeToString(sig).toByteArray(Charsets.UTF_8)
    }

    private fun serveHttp(routes: Map<String, ByteArray>, block: (String) -> Unit) {
        ServerSocket(0, 4, InetAddress.getByName("127.0.0.1")).use { server ->
            val running = AtomicBoolean(true)
            val worker =
                thread(isDaemon = true) {
                    while (running.get()) {
                        val socket =
                            try {
                                server.accept()
                            } catch (_: Exception) {
                                break
                            }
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

    private fun buildTinyMesaArchive(): ByteArray {
        val out = ByteArrayOutputStream()
        GZIPOutputStream(out).use { gz ->
            val data = "{}".toByteArray(Charsets.UTF_8)
            PosixTarIo.writeEntry(
                gz,
                TarHeader(
                    "share/vulkan/icd.d/virtio_icd.json",
                    data.size.toLong(),
                    PosixTarIo.MODE_FILE,
                    PosixTarIo.TYPE_FILE,
                ),
            )
            gz.write(data)
            PosixTarIo.writePadding(gz, data.size.toLong())
            PosixTarIo.writeEof(gz)
        }
        return out.toByteArray()
    }

    private fun sha256Hex(bytes: ByteArray): String =
        MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }
}
