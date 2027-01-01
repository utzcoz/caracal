package dev.caracal.app

import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URI
import java.net.URL
import java.util.Locale

internal data class ArchiveResolution(
    val downloadUrl: String,
    val sha256: String?,
    val checksumUrl: String?,
)

internal object ArchiveUrlResolver {
    const val MAX_ARCHIVE_BYTES: Long = 4L * 1024L * 1024L * 1024L
    const val JB_FRAGMENT_PREFIX = "jb:"
    private const val MAX_METADATA_BYTES = 2 * 1024 * 1024
    private const val MAX_REDIRECTS = 5
    private const val MAX_RETRIES = 3
    private const val RETRY_DELAY_MS = 1_500L
    private const val READ_BUF_BYTES = 8192
    private const val HTTP_OK_START = 200
    private const val HTTP_OK_END = 299
    private const val USER_AGENT = "Caracal/1.0"
    private val REDIRECT_CODES = setOf(301, 302, 303, 307, 308)
    private val SHA256_TOKEN_REGEX = Regex("^[0-9a-fA-F]{64}")

    fun extractJetBrainsDownload(jsonText: String, fragmentSpec: String): ArchiveResolution? {
        val parts = fragmentSpec.trim().split('.')
        val code = parts.getOrNull(0).orEmpty().trim()
        val platform = parts.getOrNull(1).orEmpty().trim()
        val root =
            if (parts.size == 2 && code.isNotEmpty() && platform.isNotEmpty()) {
                runCatching { CatalogJson.parseObject(jsonText) }.getOrNull()
            } else {
                null
            }
        val latest = (root?.get(code) as? List<*>)?.firstOrNull() as? Map<*, *>
        val entry = (latest?.get("downloads") as? Map<*, *>)?.get(platform) as? Map<*, *>
        val link = DebUrlResolver.validateHttpsUrl(entry?.get("link") as? String)
        val checksumUrl = DebUrlResolver.validateHttpsUrl(entry?.get("checksumLink") as? String)
        return link?.let { ArchiveResolution(downloadUrl = it, sha256 = null, checksumUrl = checksumUrl) }
    }

    fun parseSha256Text(checksumText: String): String? {
        val firstLine = checksumText.lineSequence().firstOrNull { it.isNotBlank() }?.trim().orEmpty()
        return SHA256_TOKEN_REGEX.find(firstLine)?.value?.lowercase(Locale.ROOT)
    }

    fun resolveAndDownloadArchive(
        urlString: String,
        target: File,
        connectTimeoutMs: Int,
        readTimeoutMs: Int,
        expectedSha256: String? = null,
    ) {
        val (baseUrl, fragment) = DebUrlResolver.splitUrlFragment(urlString)
        val resolution =
            if (fragment != null && fragment.startsWith(JB_FRAGMENT_PREFIX)) {
                val spec = fragment.removePrefix(JB_FRAGMENT_PREFIX).trim()
                val jsonText = fetchTextWithRetry(baseUrl, connectTimeoutMs, readTimeoutMs)
                extractJetBrainsDownload(jsonText, spec)
                    ?: throw IOException("No valid JetBrains download for '$spec' in $baseUrl")
            } else {
                val direct =
                    DebUrlResolver.validateHttpsUrl(baseUrl)
                        ?: throw IOException("Refusing non-HTTPS archive URL: $baseUrl")
                ArchiveResolution(direct, null, null)
            }
        val effectiveSha256 =
            expectedSha256?.takeIf { it.isNotBlank() }
                ?: resolution.sha256
                ?: resolution.checksumUrl?.let { url ->
                    runCatching {
                        parseSha256Text(fetchTextWithRetry(url, connectTimeoutMs, readTimeoutMs))
                    }
                        .getOrNull()
                }
        downloadWithRetry(resolution.downloadUrl, target, connectTimeoutMs, readTimeoutMs, effectiveSha256)
    }

    private fun fetchTextWithRetry(url: String, connectTimeoutMs: Int, readTimeoutMs: Int): String =
        withRetry {
            val conn = openHttps(url, connectTimeoutMs, readTimeoutMs)
            try {
                checkHttpOk(conn.responseCode, url)
                conn.inputStream.use { readBoundedUtf8(it, MAX_METADATA_BYTES) }
            } finally {
                conn.disconnect()
            }
        }

    private fun downloadWithRetry(
        url: String,
        target: File,
        connectTimeoutMs: Int,
        readTimeoutMs: Int,
        expectedSha256: String?,
    ) {
        withRetry {
            val conn = openHttps(url, connectTimeoutMs, readTimeoutMs)
            try {
                checkHttpOk(conn.responseCode, url)
                conn.inputStream.use { input ->
                    DebUrlResolver.copyBoundedAndHash(input, target, MAX_ARCHIVE_BYTES, expectedSha256)
                }
            } finally {
                conn.disconnect()
            }
        }
    }

    private fun <T> withRetry(block: () -> T): T {
        var lastError: IOException? = null
        for (attempt in 1..MAX_RETRIES) {
            try {
                return block()
            } catch (e: IOException) {
                lastError = e
                if (attempt < MAX_RETRIES) Thread.sleep(RETRY_DELAY_MS)
            }
        }
        throw lastError ?: IOException("Archive download failed")
    }

    private fun checkHttpOk(code: Int, url: String) {
        if (code !in HTTP_OK_START..HTTP_OK_END) {
            throw IOException("HTTP $code downloading $url")
        }
    }

    private fun openHttps(urlString: String, connectTimeoutMs: Int, readTimeoutMs: Int): HttpURLConnection {
        var current = urlString
        var redirects = 0
        while (true) {
            if (DebUrlResolver.validateHttpsUrl(current) == null) {
                throw IOException("Refusing non-HTTPS URL: $current")
            }
            val conn =
                (URL(current).openConnection() as HttpURLConnection).apply {
                    instanceFollowRedirects = false
                    connectTimeout = connectTimeoutMs
                    readTimeout = readTimeoutMs
                    setRequestProperty("User-Agent", USER_AGENT)
                }
            val code = readResponseCode(conn)
            if (code !in REDIRECT_CODES) return conn
            val location = conn.getHeaderField("Location").orEmpty()
            conn.disconnect()
            if (location.isBlank() || redirects >= MAX_REDIRECTS) {
                throw IOException("Invalid or excessive redirect ($code) for $current")
            }
            current = URI(current).resolve(location).toString()
            redirects++
        }
    }

    private fun readResponseCode(conn: HttpURLConnection): Int =
        try {
            conn.responseCode
        } catch (e: IOException) {
            conn.disconnect()
            throw e
        }

    private fun readBoundedUtf8(input: InputStream, maxBytes: Int): String {
        val out = ByteArrayOutputStream()
        val buf = ByteArray(READ_BUF_BYTES)
        var total = 0
        while (true) {
            val n = input.read(buf)
            if (n <= 0) break
            total += n
            if (total > maxBytes) {
                throw IOException("Archive metadata exceeded $maxBytes bytes")
            }
            out.write(buf, 0, n)
        }
        return out.toString(Charsets.UTF_8.name())
    }
}
