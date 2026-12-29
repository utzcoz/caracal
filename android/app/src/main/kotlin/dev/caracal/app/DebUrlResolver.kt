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
        return validateHttpUrl(candidate)
    }

    fun resolveAndDownloadDeb(
        urlString: String,
        target: File,
        connectTimeoutMs: Int,
        readTimeoutMs: Int,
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
                ) ?: return
            jsonSteps++
            if (jsonSteps > MAX_JSON_DEPTH) {
                throw IOException("Exceeded JSON deb URL resolution depth for $urlString")
            }
            currentUrl = nextUrl
        }
    }

    private fun fetchDebOrNextUrl(
        requestUrl: String,
        fragment: String?,
        target: File,
        connectTimeoutMs: Int,
        readTimeoutMs: Int,
    ): String? {
        val conn = openConnection(requestUrl, connectTimeoutMs, readTimeoutMs)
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
                    ?: throw IOException("No valid download URL in JSON response from $requestUrl")
            } else {
                checkDebHeader(header, headerLen, requestUrl)
                FileOutputStream(target).use { output -> pushback.copyTo(output) }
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
        val conn = openConnection(QQ_SIGN_ENDPOINT, connectTimeoutMs, readTimeoutMs)
        conn.requestMethod = "POST"
        conn.doOutput = true
        conn.setRequestProperty("Content-Type", "application/json")
        conn.setRequestProperty("x-oidb", QQ_OIDB_HEADER)
        try {
            val escaped = rawUrl.replace("\\", "\\\\").replace("\"", "\\\"")
            val payload = "{\"url\":\"$escaped\"}".toByteArray(Charsets.UTF_8)
            conn.outputStream.use { it.write(payload) }
            val code = conn.responseCode
            if (code !in HTTP_OK_START..HTTP_OK_END) {
                throw IOException("HTTP $code signing QQ download URL")
            }
            val body = conn.inputStream.use { readBoundedUtf8(it) }
            return extractDownloadUrlFromJson(body, "data.url")
                ?: throw IOException("QQ UrlSign response did not include a signed data.url")
        } finally {
            conn.disconnect()
        }
    }

    private fun openConnection(
        urlString: String,
        connectTimeoutMs: Int,
        readTimeoutMs: Int,
    ): HttpURLConnection =
        (URL(urlString).openConnection() as HttpURLConnection).apply {
            instanceFollowRedirects = true
            connectTimeout = connectTimeoutMs
            readTimeout = readTimeoutMs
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

private fun walkJsonPath(root: Map<*, *>, path: String): String? {
    var current: Any? = root
    for (segment in path.split('.')) {
        val map = current as? Map<*, *>
        current = if (segment.isNotEmpty() && map != null) map[segment] else null
        if (current == null) break
    }
    return current as? String
}

private fun validateHttpUrl(raw: String?): String? {
    val trimmed = raw?.trim().orEmpty()
    val uri = if (trimmed.isNotEmpty()) runCatching { URI(trimmed) }.getOrNull() else null
    val scheme = uri?.scheme?.lowercase(Locale.ROOT)
    return trimmed.takeIf { (scheme == "https" || scheme == "http") && !uri.host.isNullOrBlank() }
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
