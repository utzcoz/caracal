package dev.caracal.app

import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream
import java.net.URI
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
    private const val QQ_DL_HOST = "qqdl.gtimg.cn"
    private const val COPY_BUF_BYTES = 8192
    private val SHA256_REGEX = Regex("^[0-9a-fA-F]{64}$")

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
        var effectiveSha256 = expectedSha256
        var jsonSteps = 0
        while (true) {
            val (baseUrl, fragment) = splitUrlFragment(currentUrl)
            val requestUrl =
                if (needsQqUrlSign(baseUrl)) {
                    DebHttpFetcher.signQqUrl(baseUrl, connectTimeoutMs, readTimeoutMs)
                } else {
                    baseUrl
                }
            val next =
                DebHttpFetcher.fetchDebOrNextUrl(
                    requestUrl = requestUrl,
                    fragment = fragment,
                    target = target,
                    connectTimeoutMs = connectTimeoutMs,
                    readTimeoutMs = readTimeoutMs,
                    expectedSha256 = effectiveSha256,
                ) ?: return
            currentUrl = next.downloadUrl
            if (effectiveSha256.isNullOrBlank() && next.sha256 != null) {
                effectiveSha256 = next.sha256
            }
            jsonSteps++
            if (jsonSteps > MAX_JSON_DEPTH) {
                throw IOException("Exceeded JSON deb URL resolution depth for $urlString")
            }
        }
    }

    internal fun copyBoundedAndHash(
        input: InputStream,
        target: File,
        maxBytes: Long = MAX_DEB_BYTES,
        expectedSha256: String? = null,
    ): String {
        val normalizedExpected = normalizeExpectedSha256(expectedSha256)
        val digest = MessageDigest.getInstance("SHA-256")
        val buf = ByteArray(COPY_BUF_BYTES)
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

    internal fun validateHttpsUrl(raw: String?): String? {
        val trimmed = raw?.trim().orEmpty()
        val uri = if (trimmed.isNotEmpty()) runCatching { URI(trimmed) }.getOrNull() else null
        val scheme = uri?.scheme?.lowercase(Locale.ROOT)
        return trimmed.takeIf { scheme == "https" && !uri.host.isNullOrBlank() }
    }

    private fun normalizeExpectedSha256(expectedSha256: String?): String? {
        val normalized = expectedSha256?.trim()?.takeIf { it.isNotEmpty() }?.lowercase(Locale.ROOT)
        if (normalized != null && !SHA256_REGEX.matches(normalized)) {
            throw SecurityException("Invalid expected SHA-256 digest: $normalized")
        }
        return normalized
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

    private fun walkJsonPath(root: Map<*, *>, path: String): String? {
        var current: Any? = root
        for (segment in path.split('.')) {
            val map = current as? Map<*, *>
            current = if (segment.isNotEmpty() && map != null) map[segment] else null
            if (current == null) break
        }
        return current as? String
    }
}
