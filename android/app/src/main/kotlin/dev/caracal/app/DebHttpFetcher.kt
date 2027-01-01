package dev.caracal.app

import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.io.PushbackInputStream
import java.net.HttpURLConnection
import java.net.URI
import java.net.URL
import java.util.Locale

internal object DebHttpFetcher {
    private const val DEB_MAGIC_SIZE = 8
    private const val HTTP_OK_START = 200
    private const val HTTP_OK_END = 299
    private const val MAX_JSON_BYTES = 2 * 1024 * 1024
    private const val READ_BUF_BYTES = 8192
    private const val MAX_REDIRECTS = 5
    private const val MAX_RETRIES = 3
    private const val RETRY_DELAY_MS = 1_500L
    private const val USER_AGENT = "Caracal/1.0"
    private const val QQ_SIGN_ENDPOINT =
        "https://im.qq.com/http2rpc/gotrpc/noauth/trpc.qqntv2.urlsign.UrlSign/GetSign"
    private const val QQ_OIDB_HEADER = "{\"uint32_command\":\"0x9b8e\",\"uint32_service_type\":1}"
    private val REDIRECT_CODES = setOf(301, 302, 303, 307, 308)

    fun fetchDebOrNextUrl(
        requestUrl: String,
        fragment: String?,
        target: File,
        connectTimeoutMs: Int,
        readTimeoutMs: Int,
        expectedSha256: String?,
    ): AptPackageResolution? {
        var lastError: IOException? = null
        for (attempt in 1..MAX_RETRIES) {
            try {
                return fetchOnce(
                    requestUrl,
                    fragment,
                    target,
                    connectTimeoutMs,
                    readTimeoutMs,
                    expectedSha256,
                )
            } catch (e: IOException) {
                lastError = e
                if (attempt < MAX_RETRIES) Thread.sleep(RETRY_DELAY_MS)
            }
        }
        throw lastError ?: IOException("Failed downloading $requestUrl")
    }

    private fun fetchOnce(
        requestUrl: String,
        fragment: String?,
        target: File,
        connectTimeoutMs: Int,
        readTimeoutMs: Int,
        expectedSha256: String?,
    ): AptPackageResolution? {
        val conn = openHttpsConnection(requestUrl, connectTimeoutMs, readTimeoutMs)
        try {
            val code = conn.responseCode
            if (code !in HTTP_OK_START..HTTP_OK_END) {
                throw IOException("HTTP $code downloading $requestUrl")
            }
            if (fragment != null && fragment.startsWith(AptPackagesResolver.APT_FRAGMENT_PREFIX)) {
                val pkgName = fragment.removePrefix(AptPackagesResolver.APT_FRAGMENT_PREFIX).trim()
                val indexText = readBoundedUtf8(conn.inputStream, AptPackagesResolver.MAX_APT_INDEX_BYTES)
                return AptPackagesResolver.resolveOrThrow(indexText, requestUrl, pkgName)
            }
            return readDebOrJsonBody(conn, fragment, requestUrl, target, expectedSha256)
        } finally {
            conn.disconnect()
        }
    }

    fun signQqUrl(rawUrl: String, connectTimeoutMs: Int, readTimeoutMs: Int): String {
        val escaped = rawUrl.replace("\\", "\\\\").replace("\"", "\\\"")
        val payload = "{\"url\":\"$escaped\"}".toByteArray(Charsets.UTF_8)
        val conn =
            openHttpsConnection(QQ_SIGN_ENDPOINT, connectTimeoutMs, readTimeoutMs) { c ->
                c.requestMethod = "POST"
                c.doOutput = true
                c.setRequestProperty("Content-Type", "application/json")
                c.setRequestProperty("x-oidb", QQ_OIDB_HEADER)
                c.outputStream.use { it.write(payload) }
            }
        try {
            val code = conn.responseCode
            if (code !in HTTP_OK_START..HTTP_OK_END) {
                throw IOException("HTTP $code signing QQ download URL")
            }
            val body = conn.inputStream.use { readBoundedUtf8(it, MAX_JSON_BYTES) }
            return DebUrlResolver.extractDownloadUrlFromJson(body, "data.url")
                ?: throw IOException("QQ UrlSign response did not include a signed HTTPS data.url")
        } finally {
            conn.disconnect()
        }
    }

    private fun readDebOrJsonBody(
        conn: HttpURLConnection,
        fragment: String?,
        requestUrl: String,
        target: File,
        expectedSha256: String?,
    ): AptPackageResolution? {
        val contentType = conn.contentType.orEmpty().lowercase(Locale.ROOT)
        val pushback = PushbackInputStream(conn.inputStream, DEB_MAGIC_SIZE)
        val header = ByteArray(DEB_MAGIC_SIZE)
        val headerLen = readHeader(pushback, header)
        if (headerLen > 0) pushback.unread(header, 0, headerLen)
        val isJson =
            fragment != null ||
                contentType.contains("application/json") ||
                contentType.contains("text/json") ||
                isJsonObjectStart(header, headerLen)
        return if (isJson) {
            val jsonText = readBoundedUtf8(pushback, MAX_JSON_BYTES)
            val nextUrl =
                DebUrlResolver.extractDownloadUrlFromJson(jsonText, fragment)
                    ?: throw IOException("No valid HTTPS download URL in JSON response from $requestUrl")
            AptPackageResolution(nextUrl, null)
        } else {
            if (!DebUrlResolver.isDebArchiveHeader(header, headerLen)) {
                throw IOException("Downloaded payload is not a valid Debian archive: $requestUrl")
            }
            DebUrlResolver.copyBoundedAndHash(pushback, target, DebUrlResolver.MAX_DEB_BYTES, expectedSha256)
            null
        }
    }

    private fun openHttpsConnection(
        urlString: String,
        connectTimeoutMs: Int,
        readTimeoutMs: Int,
        configure: (HttpURLConnection) -> Unit = {},
    ): HttpURLConnection {
        var current = urlString
        var redirects = 0
        while (true) {
            requireHttpsUrl(current)
            val conn =
                (URL(current).openConnection() as HttpURLConnection).apply {
                    instanceFollowRedirects = false
                    connectTimeout = connectTimeoutMs
                    readTimeout = readTimeoutMs
                    setRequestProperty("User-Agent", USER_AGENT)
                }
            val code = openAndReadCode(conn, configure)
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

    private fun requireHttpsUrl(url: String) {
        if (DebUrlResolver.validateHttpsUrl(url) == null) {
            throw IOException("Refusing non-HTTPS URL: $url")
        }
    }

    private fun openAndReadCode(
        conn: HttpURLConnection,
        configure: (HttpURLConnection) -> Unit,
    ): Int =
        try {
            configure(conn)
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
                throw IOException("Deb metadata exceeded $maxBytes bytes")
            }
            out.write(buf, 0, n)
        }
        return out.toString(Charsets.UTF_8.name())
    }

    private fun isJsonObjectStart(header: ByteArray, length: Int): Boolean {
        for (idx in 0 until length) {
            val ch = header[idx].toInt().toChar()
            if (!ch.isWhitespace()) return ch == '{'
        }
        return false
    }

    private fun readHeader(input: InputStream, header: ByteArray): Int {
        var total = 0
        while (total < header.size) {
            val n = input.read(header, total, header.size - total)
            if (n <= 0) break
            total += n
        }
        return total
    }
}
