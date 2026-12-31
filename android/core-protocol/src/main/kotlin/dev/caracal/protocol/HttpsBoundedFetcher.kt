package dev.caracal.protocol

import java.io.IOException
import java.net.HttpURLConnection
import java.net.URI
import java.net.URL
import java.util.Locale

/**
 * Shared HTTPS-only bounded downloader with strict redirect validation (rejecting HTTP downgrades and
 * non-HTTPS schemes unless loopback HTTP is explicitly allowed for unit tests).
 */
object HttpsBoundedFetcher {
    private const val CONNECT_TIMEOUT_MS = 15_000
    private const val READ_TIMEOUT_MS = 30_000
    private const val MAX_REDIRECTS = 5
    private const val HTTP_OK_START = 200
    private const val HTTP_OK_END = 299
    private val REDIRECT_CODES = setOf(301, 302, 303, 307, 308)

    fun requireAllowedUri(rawUrl: String, allowLoopbackHttp: Boolean = false): URI {
        val uri = runCatching { URI(rawUrl.trim()) }.getOrNull() ?: throw IOException("Invalid URL: $rawUrl")
        val scheme = uri.scheme?.lowercase(Locale.ROOT)
        val host = uri.host?.lowercase(Locale.ROOT).orEmpty()
        val isLoopback = host == "127.0.0.1" || host == "localhost" || host == "::1"
        val allowed =
            host.isNotBlank() && (scheme == "https" || (allowLoopbackHttp && isLoopback && scheme == "http"))
        if (!allowed) {
            throw IOException("Refusing non-HTTPS URL: $rawUrl")
        }
        return uri
    }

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
        readTimeoutMs: Int = READ_TIMEOUT_MS,
    ): ByteArray {
        var current = initialUrl
        for (hop in 0..MAX_REDIRECTS) {
            requireAllowedUri(current, allowLoopbackHttp)
            val conn =
                (URL(current).openConnection() as HttpURLConnection).apply {
                    instanceFollowRedirects = false
                    connectTimeout = CONNECT_TIMEOUT_MS
                    readTimeout = readTimeoutMs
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
}
