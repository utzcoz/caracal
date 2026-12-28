package dev.caracal.app

import dev.caracal.backend.tracebox.DebianMirrorPreset
import dev.caracal.backend.tracebox.DebianMirrorSelection
import java.io.BufferedInputStream
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL

internal data class MesaRemoteManifest(
    val version: String,
    val arch: String,
    val archive: String,
    val sha256: String,
    val sizeBytes: Long,
)

internal object MesaPackDownloader {
    const val DEFAULT_REPO_SLUG = "utzcoz/caracal"
    private const val MAX_MANIFEST_BYTES = 64 * 1024
    const val MAX_MESA_ARCHIVE_BYTES = 256L * 1024L * 1024L
    private const val CONNECT_TIMEOUT_MS = 15_000
    private const val READ_TIMEOUT_MS = 120_000
    private const val HTTP_OK_START = 200
    private const val HTTP_OK_END = 299
    private const val COPY_BUF_BYTES = 16 * 1024
    private const val SHA256_LEN = 64
    private val SHA256_REGEX = Regex("^[0-9a-fA-F]{$SHA256_LEN}$")

    fun defaultManifestUrl(
        arch: HostArchitecture,
        repoSlug: String = DEFAULT_REPO_SLUG,
    ): String = "https://github.com/$repoSlug/releases/latest/download/mesa-manifest-${arch.debianArch}.json"

    fun resolveCandidateUrls(rawUrl: String, selection: DebianMirrorSelection): List<String> {
        val candidates = LinkedHashSet<String>()
        val custom = selection.customRootfsMirror.trim().trimEnd('/')
        when {
            selection.preset == DebianMirrorPreset.CUSTOM && custom.isNotEmpty() -> {
                if (
                    (custom.startsWith("http://") || custom.startsWith("https://")) &&
                        !custom.endsWith(".tar.gz")
                ) {
                    candidates.add("$custom/$rawUrl")
                }
            }
            selection.preset.rootfsProxyPrefixes.isNotEmpty() -> {
                for (prefix in selection.preset.rootfsProxyPrefixes) {
                    val norm = prefix.trim().trimEnd('/')
                    if (norm.isNotEmpty()) candidates.add("$norm/$rawUrl")
                }
            }
        }
        candidates.add(rawUrl)
        return candidates.toList()
    }

    fun parseMesaManifest(json: String): MesaRemoteManifest {
        val version = extractString(json, "version")
        val arch = extractString(json, "arch")
        val archive = extractString(json, "archive")
        val sha256 = extractString(json, "sha256").lowercase()
        val sizeBytes =
            Regex(""""sizeBytes"\s*:\s*(\d+)""").find(json)?.groupValues?.get(1)?.toLongOrNull() ?: -1L
        val invalidArchive =
            archive.isBlank() || '/' in archive || '\\' in archive || ".." in archive || '\u0000' in archive
        require(version.isNotBlank()) { "Mesa manifest missing version" }
        require(!invalidArchive) { "Mesa manifest has unsafe archive name: $archive" }
        require(SHA256_REGEX.matches(sha256)) { "Mesa manifest has invalid sha256: $sha256" }
        require(sizeBytes in 1..MAX_MESA_ARCHIVE_BYTES) { "Mesa manifest size out of range: $sizeBytes" }
        return MesaRemoteManifest(version, arch, archive, sha256, sizeBytes)
    }

    fun downloadAndInstall(
        manifestUrl: String,
        rootfsDir: File,
        mirrorSelection: DebianMirrorSelection,
        onProgress: (Long, Long) -> Unit = { _, _ -> },
    ): Result<MesaPackStatus> = runCatching {
        val manifest = parseMesaManifest(fetchManifestText(manifestUrl, mirrorSelection))
        val archiveUrl = "${manifestUrl.substringBeforeLast('/')}/${manifest.archive}"
        val tempFile = File(rootfsDir.parentFile ?: rootfsDir, "mesa-download-${manifest.arch}.tar.gz.part")
        try {
            downloadArchiveWithFallback(archiveUrl, mirrorSelection, tempFile, manifest.sizeBytes, onProgress)
            tempFile.inputStream().use { stream ->
                MesaPackManager.installFromTarGz(
                        inputStream = stream,
                        rootfsDir = rootfsDir,
                        expectedSha256 = manifest.sha256,
                        version = manifest.version,
                    )
                    .getOrThrow()
            }
        } finally {
            tempFile.delete()
        }
    }

    private fun fetchManifestText(manifestUrl: String, mirrorSelection: DebianMirrorSelection): String {
        val errors = mutableListOf<String>()
        for (url in resolveCandidateUrls(manifestUrl, mirrorSelection)) {
            try {
                return readBoundedText(url, MAX_MANIFEST_BYTES)
            } catch (e: IOException) {
                errors.add("$url: ${e.message}")
            }
        }
        throw IOException("Failed to fetch Mesa manifest: ${errors.joinToString("; ")}")
    }

    private fun downloadArchiveWithFallback(
        archiveUrl: String,
        mirrorSelection: DebianMirrorSelection,
        dest: File,
        expectedBytes: Long,
        onProgress: (Long, Long) -> Unit,
    ) {
        val errors = mutableListOf<String>()
        var downloaded = false
        for (url in resolveCandidateUrls(archiveUrl, mirrorSelection)) {
            try {
                streamUrlToFile(url, dest, expectedBytes, onProgress)
                downloaded = true
                break
            } catch (e: IOException) {
                dest.delete()
                errors.add("$url: ${e.message}")
            }
        }
        if (!downloaded) {
            throw IOException("Failed to download Mesa archive: ${errors.joinToString("; ")}")
        }
    }

    private fun readBoundedText(urlStr: String, maxBytes: Int): String {
        val conn = openConnection(urlStr)
        return try {
            val code = conn.responseCode
            if (code !in HTTP_OK_START..HTTP_OK_END) throw IOException("HTTP $code")
            conn.inputStream.use { input ->
                val raw = input.readNBytes(maxBytes + 1)
                if (raw.size > maxBytes) throw IOException("Manifest exceeds $maxBytes bytes")
                raw.toString(Charsets.UTF_8)
            }
        } finally {
            conn.disconnect()
        }
    }

    private fun streamUrlToFile(
        urlStr: String,
        dest: File,
        expectedBytes: Long,
        onProgress: (Long, Long) -> Unit,
    ) {
        val conn = openConnection(urlStr)
        try {
            val code = conn.responseCode
            if (code !in HTTP_OK_START..HTTP_OK_END) throw IOException("HTTP $code")
            dest.parentFile?.mkdirs()
            BufferedInputStream(conn.inputStream).use { input ->
                FileOutputStream(dest).use { out -> copyBounded(input, out, expectedBytes, onProgress) }
            }
        } finally {
            conn.disconnect()
        }
    }

    private fun copyBounded(
        input: BufferedInputStream,
        out: FileOutputStream,
        expectedBytes: Long,
        onProgress: (Long, Long) -> Unit,
    ) {
        val buf = ByteArray(COPY_BUF_BYTES)
        var total = 0L
        var n = input.read(buf)
        while (n > 0) {
            total += n
            if (total > MAX_MESA_ARCHIVE_BYTES) {
                throw IOException("Mesa archive exceeds $MAX_MESA_ARCHIVE_BYTES bytes")
            }
            out.write(buf, 0, n)
            onProgress(total, expectedBytes)
            n = input.read(buf)
        }
    }

    private fun openConnection(urlStr: String): HttpURLConnection =
        (URL(urlStr).openConnection() as HttpURLConnection).apply {
            instanceFollowRedirects = true
            connectTimeout = CONNECT_TIMEOUT_MS
            readTimeout = READ_TIMEOUT_MS
        }

    private fun extractString(json: String, key: String): String =
        Regex(""""$key"\s*:\s*"([^"]*)"""").find(json)?.groupValues?.get(1).orEmpty()
}
