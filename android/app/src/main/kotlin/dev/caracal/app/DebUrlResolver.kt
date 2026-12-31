package dev.caracal.app

import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream
import java.io.PushbackInputStream
import java.net.HttpURLConnection
import java.net.URI
import java.net.URL
import java.security.MessageDigest
import java.util.Locale

internal object DebUrlResolver {
    private val DEB_MAGIC =
        byteArrayOf(
            '!'.code.toByte(),
            '<'.code.toByte(),
            'a'.code.toByte(),
            'r'.code.toByte(),
            'c'.code.toByte(),
            'h'.code.toByte(),
            '>'.code.toByte(),
            '\n'.code.toByte(),
        )
    const val MAX_DEB_BYTES: Long = 512L * 1024L * 1024L
    private const val MAX_JSON_DEPTH = 2
    private const val MAX_JSON_BYTES = 2 * 1024 * 1024
    private const val READ_BUF_BYTES = 8192
    private const val HTTP_OK_START = 200
    private const val HTTP_OK_END = 299
    private const val QQ_DL_HOST = "qqdl.gtimg.cn"
    private const val QQ_SIGN_ENDPOINT =
        "https://im.qq.com/http2rpc/gotrpc/noauth/trpc.qqntv2.urlsign.UrlSign/GetSign"
    private const val QQ_OIDB_HEADER = "{\"uint32_command\":\"0x9b8e\",\"uint32_service_type\":1}"

    fun splitUrlFragment(url: String): Pair<String, String?> {
        val hashIdx = url.indexOf('#')
        return if (hashIdx < 0) {
            url to null
        } else {
            val base = url.substring(0, hashIdx)
            val fragment = url.substring(hashIdx + 1).trim().ifEmpty { null }
            base to fragment
        }
    }

    fun isDebArchiveHeader(header: ByteArray, length: Int): Boolean =
        length >= DEB_MAGIC.size && DEB_MAGIC.indices.all { header[it] == DEB_MAGIC[it] }

    fun needsQqUrlSign(url: String): Boolean {
        val uri = runCatching { URI(url) }.getOrNull()
        val host = uri?.host?.lowercase(Locale.ROOT)
        return host == QQ_DL_HOST && !uri.rawQuery.orEmpty().contains("sign=")
    }

    fun extractVendorHost(urlString: String): String {
        val (base, _) = splitUrlFragment(urlString.trim())
        val host = runCatching { URI(base).host }.getOrNull()?.lowercase(Locale.ROOT)
        return host?.takeIf { it.isNotBlank() } ?: base
    }

    fun extractDownloadUrlFromJson(jsonText: String, fragmentPath: String?): String? {
        val root = runCatching { CatalogJson.parseObject(jsonText) }.getOrNull() ?: return null
        val candidate =
            if (!fragmentPath.isNullOrBlank()) {
                walkJsonPath(root, fragmentPath)
            } else {
                val dataObj = root["data"] as? Map<*, *>
                (dataObj?.get("download_link") as? String)
                    ?: (dataObj?.get("url") as? String)
                    ?: (root["download_link"] as? String)
                    ?: (root["url"] as? String)
            }
        return validateHttpsUrl(candidate)
    }

    fun resolveAndDownloadDeb(
        urlString: String,
        target: File,
        connectTimeoutMs: Int,
        readTimeoutMs: Int,
        expectedSha256: String? = null,
    ) {
        var currentUrl = urlString
        var jsonSteps = 0
        while (true) {
            val (baseUrl, fragment) = splitUrlFragment(currentUrl)
            val requestUrl =
                if (needsQqUrlSign(baseUrl)) {
                    signQqUrl(baseUrl, connectTimeoutMs, readTimeoutMs)
                } else {
                    baseUrl
                }
            val nextUrl =
                fetchDebOrNextUrl(
                    requestUrl = requestUrl,
                    fragment = fragment,
                    target = target,
                    connectTimeoutMs = connectTimeoutMs,
                    readTimeoutMs = readTimeoutMs,
                    expectedSha256 = expectedSha256,
                ) ?: return
            jsonSteps++
            if (jsonSteps > MAX_JSON_DEPTH) {
                throw IOException("Exceeded JSON deb URL resolution depth for $urlString")
            }
            currentUrl = nextUrl
        }
    }

    internal fun copyBoundedAndHash(
        input: InputStream,
        target: File,
        maxBytes: Long = MAX_DEB_BYTES,
        expectedSha256: String? = null,
    ): String = copyBoundedAndHashInternal(input, target, maxBytes, expectedSha256)

    private fun fetchDebOrNextUrl(
        requestUrl: String,
        fragment: String?,
        target: File,
        connectTimeoutMs: Int,
        readTimeoutMs: Int,
        expectedSha256: String?,
    ): String? {
        val conn = openHttpsConnection(requestUrl, connectTimeoutMs, readTimeoutMs)
        try {
            val code = conn.responseCode
            if (code !in HTTP_OK_START..HTTP_OK_END) {
                throw IOException("HTTP $code downloading $requestUrl")
            }
            val contentType = conn.contentType.orEmpty().lowercase(Locale.ROOT)
            val pushback = PushbackInputStream(conn.inputStream, DEB_MAGIC.size)
            val header = ByteArray(DEB_MAGIC.size)
            val headerLen = readHeader(pushback, header)
            if (headerLen > 0) pushback.unread(header, 0, headerLen)
            val isJson =
                fragment != null ||
                    contentType.contains("application/json") ||
                    contentType.contains("text/json") ||
                    isJsonObjectStart(header, headerLen)
            return if (isJson) {
                val jsonText = readBoundedUtf8(pushback)
                extractDownloadUrlFromJson(jsonText, fragment)
                    ?: throw IOException("No valid HTTPS download URL in JSON response from $requestUrl")
            } else {
                checkDebHeader(header, headerLen, requestUrl)
                copyBoundedAndHashInternal(pushback, target, MAX_DEB_BYTES, expectedSha256)
                null
            }
        } finally {
            conn.disconnect()
        }
    }

    private fun checkDebHeader(header: ByteArray, headerLen: Int, requestUrl: String) {
        if (!isDebArchiveHeader(header, headerLen)) {
            throw IOException("Downloaded payload is not a valid Debian archive: $requestUrl")
        }
    }

    private fun signQqUrl(rawUrl: String, connectTimeoutMs: Int, readTimeoutMs: Int): String {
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
            val body = conn.inputStream.use { readBoundedUtf8(it) }
            return extractDownloadUrlFromJson(body, "data.url")
                ?: throw IOException("QQ UrlSign response did not include a signed HTTPS data.url")
        } finally {
            conn.disconnect()
        }
    }

    private fun readBoundedUtf8(input: InputStream): String {
        val out = ByteArrayOutputStream()
        val buf = ByteArray(READ_BUF_BYTES)
        var total = 0
        while (true) {
            val n = input.read(buf)
            if (n <= 0) break
            total += n
            if (total > MAX_JSON_BYTES) {
                throw IOException("JSON deb metadata exceeded $MAX_JSON_BYTES bytes")
            }
            out.write(buf, 0, n)
        }
        return out.toString(Charsets.UTF_8.name())
    }
}

private val DEB_SHA256_REGEX = Regex("^[0-9a-fA-F]{64}$")
private val DEB_REDIRECT_CODES = setOf(301, 302, 303, 307, 308)
private const val DEB_MAX_REDIRECTS = 5
private const val DEB_COPY_BUF_BYTES = 8192

private fun normalizeExpectedSha256(expectedSha256: String?): String? {
    val normalized = expectedSha256?.trim()?.takeIf { it.isNotEmpty() }?.lowercase(Locale.ROOT)
    if (normalized != null && !DEB_SHA256_REGEX.matches(normalized)) {
        throw SecurityException("Invalid expected SHA-256 digest: $normalized")
    }
    return normalized
}

private fun copyBoundedAndHashInternal(
    input: InputStream,
    target: File,
    maxBytes: Long,
    expectedSha256: String?,
): String {
    val normalizedExpected = normalizeExpectedSha256(expectedSha256)
    val digest = MessageDigest.getInstance("SHA-256")
    val buf = ByteArray(DEB_COPY_BUF_BYTES)
    var total = 0L
    try {
        FileOutputStream(target).use { output ->
            while (true) {
                val n = input.read(buf)
                if (n <= 0) break
                total += n
                if (total > maxBytes) {
                    throw IOException("Debian archive exceeded $maxBytes bytes")
                }
                digest.update(buf, 0, n)
                output.write(buf, 0, n)
            }
        }
    } catch (e: IOException) {
        target.delete()
        throw e
    }
    return verifyDigestOrDelete(target, digest, normalizedExpected)
}

private fun verifyDigestOrDelete(
    target: File,
    digest: MessageDigest,
    normalizedExpected: String?,
): String {
    val actual = digest.digest().joinToString("") { "%02x".format(it) }
    if (normalizedExpected != null && actual != normalizedExpected) {
        target.delete()
        throw SecurityException("SHA-256 mismatch: expected $normalizedExpected, got $actual")
    }
    return actual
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
            }
        val code = openAndReadCode(conn, configure)
        if (code !in DEB_REDIRECT_CODES) return conn
        val location = conn.getHeaderField("Location").orEmpty()
        conn.disconnect()
        if (location.isBlank() || redirects >= DEB_MAX_REDIRECTS) {
            throw IOException("Invalid or excessive redirect ($code) for $current")
        }
        current = URI(current).resolve(location).toString()
        redirects++
    }
}

private fun requireHttpsUrl(url: String) {
    if (validateHttpsUrl(url) == null) {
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

private fun walkJsonPath(root: Map<*, *>, path: String): String? {
    var current: Any? = root
    for (segment in path.split('.')) {
        val map = current as? Map<*, *>
        current = if (segment.isNotEmpty() && map != null) map[segment] else null
        if (current == null) break
    }
    return current as? String
}

private fun validateHttpsUrl(raw: String?): String? {
    val trimmed = raw?.trim().orEmpty()
    val uri = if (trimmed.isNotEmpty()) runCatching { URI(trimmed) }.getOrNull() else null
    val scheme = uri?.scheme?.lowercase(Locale.ROOT)
    return trimmed.takeIf { scheme == "https" && !uri.host.isNullOrBlank() }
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
