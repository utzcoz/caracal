package dev.caracal.app

import android.content.Context
import dev.caracal.backend.tracebox.ChunkedDownloadSpec
import dev.caracal.backend.tracebox.DebianMirrorPreset
import dev.caracal.backend.tracebox.DebianMirrorSelection
import dev.caracal.backend.tracebox.ResumableChunkedDownloader
import dev.caracal.backend.tracebox.RootfsManifest
import dev.caracal.protocol.Ed25519Keyring
import dev.caracal.protocol.ManifestFreshnessPolicy
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URI
import java.net.URL
import java.util.Locale

internal data class MesaRemoteManifest(
    val version: String,
    val arch: String,
    val archive: String,
    val sha256: String,
    val sizeBytes: Long,
    val expiresAt: String? = null,
)

internal object MesaPackDownloader {
    const val DEFAULT_REPO_SLUG = "utzcoz/caracal"
    private const val MAX_MANIFEST_BYTES = 64 * 1024
    const val MAX_MESA_ARCHIVE_BYTES = 256L * 1024L * 1024L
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
        val expiresAt = extractString(json, "expiresAt").trim().ifEmpty { null }
        val sizeBytes =
            Regex(""""sizeBytes"\s*:\s*(\d+)""").find(json)?.groupValues?.get(1)?.toLongOrNull() ?: -1L
        val invalidArchive =
            archive.isBlank() || '/' in archive || '\\' in archive || ".." in archive || '\u0000' in archive
        require(version.isNotBlank()) { "Mesa manifest missing version" }
        require(!invalidArchive) { "Mesa manifest has unsafe archive name: $archive" }
        require(SHA256_REGEX.matches(sha256)) { "Mesa manifest has invalid sha256: $sha256" }
        require(sizeBytes in 1..MAX_MESA_ARCHIVE_BYTES) { "Mesa manifest size out of range: $sizeBytes" }
        return MesaRemoteManifest(version, arch, archive, sha256, sizeBytes, expiresAt)
    }

    fun downloadAndInstall(
        context: Context,
        manifestUrl: String,
        rootfsDir: File,
        mirrorSelection: DebianMirrorSelection,
        onProgress: (Long, Long) -> Unit = { _, _ -> },
    ): Result<MesaPackStatus> = runCatching {
        val keyring = RootfsManifest.loadBundledKeyring(context)
        downloadAndInstall(manifestUrl, keyring, rootfsDir, mirrorSelection, onProgress).getOrThrow()
    }

    fun downloadAndInstall(
        manifestUrl: String,
        pubkeyBase64: String,
        rootfsDir: File,
        mirrorSelection: DebianMirrorSelection,
        onProgress: (Long, Long) -> Unit = { _, _ -> },
        allowLoopbackHttp: Boolean = false,
    ): Result<MesaPackStatus> =
        downloadAndInstall(
            manifestUrl = manifestUrl,
            keyring = Ed25519Keyring.fromSingleKey(pubkeyBase64),
            rootfsDir = rootfsDir,
            mirrorSelection = mirrorSelection,
            onProgress = onProgress,
            allowLoopbackHttp = allowLoopbackHttp,
        )

    fun downloadAndInstall(
        manifestUrl: String,
        keyring: Ed25519Keyring,
        rootfsDir: File,
        mirrorSelection: DebianMirrorSelection,
        onProgress: (Long, Long) -> Unit = { _, _ -> },
        nowEpochMs: Long = System.currentTimeMillis(),
        allowLoopbackHttp: Boolean = false,
    ): Result<MesaPackStatus> = runCatching {
        val manifestBytes = fetchBoundedBytes(manifestUrl, mirrorSelection, allowLoopbackHttp)
        val sigValue =
            fetchBoundedBytes("$manifestUrl.sig", mirrorSelection, allowLoopbackHttp).toString(Charsets.UTF_8)
        val manifest = verifyMesaManifest(manifestBytes, sigValue, keyring, nowEpochMs)
        val archiveUrl = "${manifestUrl.substringBeforeLast('/')}/${manifest.archive}"
        val tempFile = File(rootfsDir.parentFile ?: rootfsDir, "mesa-download-${manifest.arch}.tar.gz")
        try {
            val spec =
                ChunkedDownloadSpec(
                    urls = resolveCandidateUrls(archiveUrl, mirrorSelection),
                    expectedSha256 = manifest.sha256,
                    expectedSizeBytes = manifest.sizeBytes,
                    maxBytes = MAX_MESA_ARCHIVE_BYTES,
                )
            ResumableChunkedDownloader.downloadVerified(spec, tempFile, onProgress)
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

    internal fun verifyMesaManifest(
        manifestBytes: ByteArray,
        sigValue: String,
        keyring: Ed25519Keyring,
        nowEpochMs: Long = System.currentTimeMillis(),
    ): MesaRemoteManifest {
        if (!keyring.verify(manifestBytes, sigValue)) {
            throw SecurityException("Mesa manifest Ed25519 signature verification failed")
        }
        val manifest = parseMesaManifest(manifestBytes.toString(Charsets.UTF_8))
        val fresh =
            ManifestFreshnessPolicy.validateAntiRollback(
                candidateVersion = 1L,
                minAllowedVersion = 1L,
                expiresAtIso = manifest.expiresAt,
                nowEpochMs = nowEpochMs,
            )
        if (!fresh) {
            throw SecurityException("Mesa manifest failed expiry check")
        }
        return manifest
    }

    internal fun resolveHttpsRedirect(currentUrl: String, location: String?): String =
        MesaHttpsFetcher.resolveRedirect(currentUrl, location)

    private fun fetchBoundedBytes(
        url: String,
        mirrorSelection: DebianMirrorSelection,
        allowLoopbackHttp: Boolean,
    ): ByteArray {
        val errors = mutableListOf<String>()
        for (candidate in resolveCandidateUrls(url, mirrorSelection)) {
            try {
                return MesaHttpsFetcher.readBoundedHttps(candidate, MAX_MANIFEST_BYTES, allowLoopbackHttp)
            } catch (e: IOException) {
                errors.add("$candidate: ${e.message}")
            }
        }
        throw IOException("Failed to fetch $url: ${errors.joinToString("; ")}")
    }

    private fun extractString(json: String, key: String): String =
        Regex(""""$key"\s*:\s*"([^"]*)"""").find(json)?.groupValues?.get(1).orEmpty()
}

private object MesaHttpsFetcher {
    private const val CONNECT_TIMEOUT_MS = 15_000
    private const val READ_TIMEOUT_MS = 120_000
    private const val MAX_REDIRECTS = 5
    private const val HTTP_OK_START = 200
    private const val HTTP_OK_END = 299
    private val REDIRECT_CODES = setOf(301, 302, 303, 307, 308)

    fun resolveRedirect(
        currentUrl: String,
        location: String?,
        allowLoopbackHttp: Boolean = false,
    ): String {
        val target = location?.trim().orEmpty()
        if (target.isEmpty()) throw IOException("Redirect missing Location header")
        val resolved = requireAllowedUri(currentUrl, allowLoopbackHttp).resolve(target).toString()
        requireAllowedUri(resolved, allowLoopbackHttp)
        return resolved
    }

    fun readBoundedHttps(
        initialUrl: String,
        maxBytes: Int,
        allowLoopbackHttp: Boolean = false,
    ): ByteArray {
        var current = initialUrl
        for (hop in 0..MAX_REDIRECTS) {
            requireAllowedUri(current, allowLoopbackHttp)
            val conn =
                (URL(current).openConnection() as HttpURLConnection).apply {
                    instanceFollowRedirects = false
                    connectTimeout = CONNECT_TIMEOUT_MS
                    readTimeout = READ_TIMEOUT_MS
                }
            val (nextUrl, body) = readStep(conn, current, maxBytes, allowLoopbackHttp)
            if (body != null) return body
            current = requireNotNull(nextUrl)
        }
        throw IOException("Too many redirects fetching $initialUrl")
    }

    private fun readStep(
        conn: HttpURLConnection,
        current: String,
        maxBytes: Int,
        allowLoopbackHttp: Boolean,
    ): Pair<String?, ByteArray?> =
        try {
            val code = conn.responseCode
            if (code in REDIRECT_CODES) {
                resolveRedirect(current, conn.getHeaderField("Location"), allowLoopbackHttp) to null
            } else {
                null to readOkBody(conn, code, maxBytes)
            }
        } finally {
            conn.disconnect()
        }

    private fun readOkBody(conn: HttpURLConnection, code: Int, maxBytes: Int): ByteArray {
        if (code !in HTTP_OK_START..HTTP_OK_END) throw IOException("HTTP $code")
        return conn.inputStream.use { input ->
            val raw = input.readNBytes(maxBytes + 1)
            if (raw.size > maxBytes) throw IOException("Response exceeds $maxBytes bytes")
            raw
        }
    }

    private fun requireAllowedUri(rawUrl: String, allowLoopbackHttp: Boolean): URI {
        val uri = runCatching { URI(rawUrl.trim()) }.getOrNull() ?: throw IOException("Invalid URL: $rawUrl")
        val scheme = uri.scheme?.lowercase(Locale.ROOT)
        val host = uri.host?.lowercase(Locale.ROOT).orEmpty()
        val isLoopback = host == "127.0.0.1" || host == "localhost" || host == "::1"
        val allowed =
            host.isNotBlank() && (scheme == "https" || (allowLoopbackHttp && isLoopback && scheme == "http"))
        if (!allowed) {
            throw IOException("Refusing non-HTTPS Mesa URL: $rawUrl")
        }
        return uri
    }
}
