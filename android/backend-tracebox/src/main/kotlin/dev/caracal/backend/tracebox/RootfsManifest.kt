package dev.caracal.backend.tracebox

import android.content.Context
import dev.caracal.protocol.Ed25519Keyring
import dev.caracal.protocol.ManifestFreshnessPolicy
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URI
import java.net.URL
import java.util.Locale

data class SignedArtifactEntry(
    val format: String,
    val urls: List<String>,
    val sha256: String,
    val sizeBytes: Long,
    val chunkSizeBytes: Long = RootfsManifest.DEFAULT_CHUNK_BYTES,
    val chunkSha256: List<String> = emptyList(),
)

data class BaseImageEntry(
    val id: String,
    val codename: String,
    val debianMajor: Int,
    val snapshotId: String,
    val artifacts: Map<String, SignedArtifactEntry>,
)

data class RuntimePackEntry(
    val id: String,
    val version: String,
    val installPrefix: String,
    val minProtoVersion: Int,
    val maxProtoVersion: Int,
    val artifacts: Map<String, SignedArtifactEntry>,
)

data class VerifiedRootfsManifest(
    val manifestVersion: Int,
    val generatedAt: String,
    val minApkVersionCode: Long,
    val protoVersion: Int,
    val baseImages: Map<String, BaseImageEntry>,
    val runtimePacks: Map<String, RuntimePackEntry>,
    val expiresAt: String? = null,
)

/**
 * Verifies and parses Ed25519-signed `rootfs-manifest.json` metadata using pure Kotlin so JVM unit tests do
 * not depend on Android's stubbed `org.json`.
 */
object RootfsManifest {
    const val ASSET_MANIFEST_JSON = "rootfs/rootfs-manifest.json"
    const val ASSET_MANIFEST_SIG = "rootfs/rootfs-manifest.sig"
    const val ASSET_PUBKEY = "rootfs/rootfs-pubkey.ed25519"
    const val ASSET_KEYRING = "rootfs/rootfs-keyring.json"
    const val DEFAULT_BASE_IMAGE_ID = "debian-13-trixie"
    const val DEFAULT_CHUNK_BYTES = 4L * 1024L * 1024L
    private const val MAX_MANIFEST_BYTES = 256 * 1024

    @Throws(SecurityException::class, IllegalArgumentException::class)
    fun verifyAndParse(
        rawJson: ByteArray,
        sigBase64: String,
        pubkeyBase64: String,
    ): VerifiedRootfsManifest =
        verifyAndParse(
            rawJson = rawJson,
            sigValue = sigBase64,
            keyring = Ed25519Keyring.fromSingleKey(pubkeyBase64),
        )

    @Throws(SecurityException::class, IllegalArgumentException::class)
    fun verifyAndParse(
        rawJson: ByteArray,
        sigValue: String,
        keyring: Ed25519Keyring,
        minVersion: Int = 1,
        nowEpochMs: Long = System.currentTimeMillis(),
    ): VerifiedRootfsManifest {
        if (!keyring.verify(rawJson, sigValue)) {
            throw SecurityException("Rootfs manifest Ed25519 signature verification failed")
        }
        val manifest = RootfsManifestParser.parseVerifiedJson(rawJson.toString(Charsets.UTF_8))
        val fresh =
            ManifestFreshnessPolicy.validateAntiRollback(
                candidateVersion = manifest.manifestVersion.toLong(),
                minAllowedVersion = minVersion.toLong(),
                expiresAtIso = manifest.expiresAt,
                nowEpochMs = nowEpochMs,
            )
        if (!fresh) {
            throw SecurityException("Rootfs manifest failed anti-rollback or expiry check")
        }
        return manifest
    }

    @Throws(IOException::class)
    fun loadBundledKeyring(context: Context): Ed25519Keyring = runCatching {
        Ed25519Keyring.fromJson(readAssetBytes(context, ASSET_KEYRING).toString(Charsets.UTF_8))
    }
        .getOrElse { Ed25519Keyring.fromSingleKey(readBundledPubkey(context)) }

    @Throws(IOException::class, SecurityException::class)
    fun loadBundled(context: Context): VerifiedRootfsManifest {
        val rawJson = readAssetBytes(context, ASSET_MANIFEST_JSON)
        val sigBase64 = readAssetBytes(context, ASSET_MANIFEST_SIG).toString(Charsets.UTF_8)
        return verifyAndParse(rawJson, sigBase64, loadBundledKeyring(context))
    }

    @Throws(IOException::class)
    fun readBundledPubkey(context: Context): String =
        readAssetBytes(context, ASSET_PUBKEY).toString(Charsets.UTF_8).trim()

    @Throws(IOException::class, SecurityException::class)
    fun loadVerifiedOrFallback(
        context: Context,
        remoteManifestUrl: String? = null,
        mirrorSelection: DebianMirrorSelection = DebianMirrorSelection.DEFAULT,
    ): VerifiedRootfsManifest {
        val bundled = loadBundled(context)
        val keyring = loadBundledKeyring(context)
        return if (!remoteManifestUrl.isNullOrBlank()) {
            fetchRemoteManifest(remoteManifestUrl, mirrorSelection, keyring, bundled.manifestVersion)
                ?: bundled
        } else {
            bundled
        }
    }

    fun resolveBaseImageArtifact(
        manifest: VerifiedRootfsManifest,
        arch: String,
        imageId: String = DEFAULT_BASE_IMAGE_ID,
    ): Pair<BaseImageEntry, SignedArtifactEntry> {
        val image = manifest.baseImages[imageId] ?: error("Unknown base image '$imageId' in manifest")
        val artifact = image.artifacts[arch] ?: error("Unsupported arch '$arch' for base image '$imageId'")
        return image to artifact
    }

    private fun fetchRemoteManifest(
        remoteManifestUrl: String,
        mirrorSelection: DebianMirrorSelection,
        keyring: Ed25519Keyring,
        minVersion: Int,
    ): VerifiedRootfsManifest? {
        val candidates = resolveProxyCandidates(remoteManifestUrl, mirrorSelection)
        var verified: VerifiedRootfsManifest? = null
        var idx = 0
        while (idx < candidates.size && verified == null) {
            val url = candidates[idx++]
            try {
                val rawJson = ManifestHttpsFetcher.readBoundedHttps(url, MAX_MANIFEST_BYTES)
                val sigText =
                    ManifestHttpsFetcher.readBoundedHttps("$url.sig", MAX_MANIFEST_BYTES)
                        .toString(Charsets.UTF_8)
                verified = verifyAndParse(rawJson, sigText, keyring, minVersion)
            } catch (_: IOException) {
                verified = null
            }
        }
        return verified
    }

    private fun resolveProxyCandidates(rawUrl: String, selection: DebianMirrorSelection): List<String> {
        val out = LinkedHashSet<String>()
        val custom = selection.customRootfsMirror.trim().trimEnd('/')
        when {
            selection.preset == DebianMirrorPreset.CUSTOM && custom.isNotEmpty() -> {
                if (DebianMirrorConfig.isValidHttpUrl(custom) && !custom.endsWith(".tar.gz")) {
                    out.add("$custom/$rawUrl")
                }
            }
            selection.preset.rootfsProxyPrefixes.isNotEmpty() -> {
                for (prefix in selection.preset.rootfsProxyPrefixes) {
                    val norm = prefix.trim().trimEnd('/')
                    if (norm.isNotEmpty()) out.add("$norm/$rawUrl")
                }
            }
        }
        out.add(rawUrl)
        return out.toList()
    }

    private fun readAssetBytes(context: Context, assetPath: String): ByteArray =
        context.assets.open(assetPath).use { it.readBytes() }
}

internal object ManifestHttpsFetcher {
    private const val CONNECT_TIMEOUT_MS = 15_000
    private const val READ_TIMEOUT_MS = 20_000
    private const val MAX_REDIRECTS = 5
    private const val HTTP_OK_START = 200
    private const val HTTP_OK_END = 299
    private val REDIRECT_CODES = setOf(301, 302, 303, 307, 308)

    fun requireHttps(rawUrl: String): URI {
        val uri = runCatching { URI(rawUrl.trim()) }.getOrNull() ?: throw IOException("Invalid URL: $rawUrl")
        if (uri.scheme?.lowercase(Locale.ROOT) != "https" || uri.host.isNullOrBlank()) {
            throw IOException("Refusing non-HTTPS URL: $rawUrl")
        }
        return uri
    }

    fun resolveRedirect(currentUrl: String, location: String?): String {
        val target = location?.trim().orEmpty()
        if (target.isEmpty()) throw IOException("Redirect missing Location header")
        val resolved = requireHttps(currentUrl).resolve(target).toString()
        requireHttps(resolved)
        return resolved
    }

    fun readBoundedHttps(initialUrl: String, maxBytes: Int): ByteArray {
        var current = initialUrl
        for (hop in 0..MAX_REDIRECTS) {
            requireHttps(current)
            val conn =
                (URL(current).openConnection() as HttpURLConnection).apply {
                    connectTimeout = CONNECT_TIMEOUT_MS
                    readTimeout = READ_TIMEOUT_MS
                    instanceFollowRedirects = false
                }
            val (nextUrl, body) = readStep(conn, current, maxBytes)
            if (body != null) return body
            current = requireNotNull(nextUrl)
        }
        throw IOException("Too many redirects fetching $initialUrl")
    }

    private fun readStep(
        conn: HttpURLConnection,
        current: String,
        maxBytes: Int,
    ): Pair<String?, ByteArray?> =
        try {
            val code = conn.responseCode
            if (code in REDIRECT_CODES) {
                resolveRedirect(current, conn.getHeaderField("Location")) to null
            } else {
                null to readOkBody(conn, code, maxBytes)
            }
        } finally {
            conn.disconnect()
        }

    private fun readOkBody(conn: HttpURLConnection, code: Int, maxBytes: Int): ByteArray {
        if (code !in HTTP_OK_START..HTTP_OK_END) throw IOException("HTTP $code")
        return conn.inputStream.use { input ->
            val data = input.readNBytes(maxBytes + 1)
            if (data.size > maxBytes) throw IOException("Manifest exceeds $maxBytes bytes")
            data
        }
    }
}

private object RootfsManifestParser {
    private const val EXPECTED_MANIFEST_VERSION = 1
    private const val SHA256_LEN = 64
    private val SHA256_REGEX = Regex("^[0-9a-f]{$SHA256_LEN}$")

    fun parseVerifiedJson(jsonText: String): VerifiedRootfsManifest {
        val root = ManifestJsonParser(jsonText).parseObject()
        val version = asInt(root["manifestVersion"])
        require(version == EXPECTED_MANIFEST_VERSION) { "Unsupported manifestVersion: $version" }
        val baseImagesObj = asMap(root["baseImages"], "baseImages")
        val baseImages = LinkedHashMap<String, BaseImageEntry>()
        for ((id, value) in baseImagesObj) {
            baseImages[id] = parseBaseImage(id, asMap(value, "baseImages.$id"))
        }
        require(baseImages.isNotEmpty()) { "baseImages must not be empty" }
        val packsObj = asMapOptional(root["runtimePacks"])
        val packs = LinkedHashMap<String, RuntimePackEntry>()
        for ((id, value) in packsObj) {
            packs[id] = parseRuntimePack(id, asMap(value, "runtimePacks.$id"))
        }
        return VerifiedRootfsManifest(
            manifestVersion = version,
            generatedAt = (root["generatedAt"] as? String).orEmpty(),
            minApkVersionCode = asLong(root["minApkVersionCode"]),
            protoVersion = asInt(root["protoVersion"]),
            baseImages = baseImages,
            runtimePacks = packs,
            expiresAt = (root["expiresAt"] as? String)?.trim()?.takeIf { it.isNotEmpty() },
        )
    }

    private fun parseBaseImage(id: String, obj: Map<String, Any?>): BaseImageEntry {
        val artObj = asMap(obj["artifacts"], "baseImages.$id.artifacts")
        val artifacts = LinkedHashMap<String, SignedArtifactEntry>()
        for ((arch, value) in artObj) {
            artifacts[arch] = parseArtifact(asMap(value, "baseImages.$id.artifacts.$arch"))
        }
        require(artifacts.isNotEmpty()) { "baseImages.$id.artifacts must not be empty" }
        return BaseImageEntry(
            id = id,
            codename = (obj["codename"] as? String).orEmpty(),
            debianMajor = asInt(obj["debianMajor"]),
            snapshotId = (obj["snapshotId"] as? String).orEmpty(),
            artifacts = artifacts,
        )
    }

    private fun parseRuntimePack(id: String, obj: Map<String, Any?>): RuntimePackEntry {
        val artObj = asMapOptional(obj["artifacts"])
        val artifacts = LinkedHashMap<String, SignedArtifactEntry>()
        for ((arch, value) in artObj) {
            artifacts[arch] = parseArtifact(asMap(value, "runtimePacks.$id.artifacts.$arch"))
        }
        return RuntimePackEntry(
            id = id,
            version = (obj["version"] as? String).orEmpty(),
            installPrefix = (obj["installPrefix"] as? String).orEmpty(),
            minProtoVersion = asInt(obj["minProtoVersion"]),
            maxProtoVersion = asInt(obj["maxProtoVersion"]),
            artifacts = artifacts,
        )
    }

    private fun parseArtifact(obj: Map<String, Any?>): SignedArtifactEntry {
        val urls = parseStringList(obj["urls"])
        require(urls.isNotEmpty()) { "Artifact urls must not be empty" }
        val sha256 = (obj["sha256"] as? String).orEmpty().lowercase()
        require(SHA256_REGEX.matches(sha256)) { "Invalid artifact sha256: $sha256" }
        val sizeBytes = asLong(obj["sizeBytes"])
        require(sizeBytes > 0L) { "Artifact sizeBytes must be positive: $sizeBytes" }
        val chunkSize = asLong(obj["chunkSizeBytes"]).takeIf { it > 0L } ?: RootfsManifest.DEFAULT_CHUNK_BYTES
        val chunks = parseStringList(obj["chunkSha256"]).map { it.lowercase() }
        require(chunks.all { SHA256_REGEX.matches(it) }) { "Invalid chunkSha256 entry" }
        return SignedArtifactEntry(
            format = (obj["format"] as? String).orEmpty().ifEmpty { "tar.gz" },
            urls = urls,
            sha256 = sha256,
            sizeBytes = sizeBytes,
            chunkSizeBytes = chunkSize,
            chunkSha256 = chunks,
        )
    }

    private fun parseStringList(raw: Any?): List<String> =
        (raw as? List<*>).orEmpty().mapNotNull { (it as? String)?.trim()?.takeIf { s -> s.isNotEmpty() } }

    @Suppress("UNCHECKED_CAST")
    private fun asMap(raw: Any?, name: String): Map<String, Any?> =
        (raw as? Map<String, Any?>) ?: throw IllegalArgumentException("Expected object for $name")

    @Suppress("UNCHECKED_CAST")
    private fun asMapOptional(raw: Any?): Map<String, Any?> = (raw as? Map<String, Any?>) ?: emptyMap()

    private fun asInt(raw: Any?): Int = (raw as? Number)?.toInt() ?: 0

    private fun asLong(raw: Any?): Long = (raw as? Number)?.toLong() ?: 0L
}

private class ManifestJsonParser(private val text: String) {
    private var idx = 0

    fun parseObject(): Map<String, Any?> {
        skipWs()
        expect('{')
        val out = LinkedHashMap<String, Any?>()
        skipWs()
        if (peek() == '}') {
            idx++
            return out
        }
        while (true) {
            skipWs()
            val key = parseString()
            skipWs()
            expect(':')
            out[key] = parseValue()
            skipWs()
            when (peek()) {
                ',' -> idx++
                '}' -> {
                    idx++
                    return out
                }
                else -> throw IllegalArgumentException("Expected ',' or '}' at $idx")
            }
        }
    }

    private fun parseArray(): List<Any?> {
        expect('[')
        val out = ArrayList<Any?>()
        skipWs()
        if (peek() == ']') {
            idx++
            return out
        }
        while (true) {
            out.add(parseValue())
            skipWs()
            when (peek()) {
                ',' -> idx++
                ']' -> {
                    idx++
                    return out
                }
                else -> throw IllegalArgumentException("Expected ',' or ']' at $idx")
            }
        }
    }

    private fun parseValue(): Any? {
        skipWs()
        return when (peek()) {
            '{' -> parseObject()
            '[' -> parseArray()
            '"' -> parseString()
            't' -> consumeLiteral("true", true)
            'f' -> consumeLiteral("false", false)
            'n' -> consumeLiteral("null", null)
            else -> parseNumber()
        }
    }

    private fun parseString(): String {
        expect('"')
        val sb = StringBuilder()
        while (idx < text.length) {
            val ch = text[idx++]
            if (ch == '"') return sb.toString()
            if (ch == '\\') {
                val (decoded, nextIdx) = JsonEscapeDecoder.readEscape(text, idx)
                sb.append(decoded)
                idx = nextIdx
            } else {
                sb.append(ch)
            }
        }
        throw IllegalArgumentException("Unterminated string")
    }

    private fun parseNumber(): Number {
        val start = idx
        if (peek() == '-') idx++
        consumeDigits()
        val isFloat = consumeFractionAndExponent()
        val raw = text.substring(start, idx)
        require(raw.isNotEmpty() && raw != "-") { "Invalid number at $start" }
        return if (isFloat) raw.toDouble() else raw.toLong()
    }

    private fun consumeDigits() {
        while (idx < text.length && text[idx] in '0'..'9') idx++
    }

    private fun consumeFractionAndExponent(): Boolean {
        var isFloat = false
        if (peek() == '.') {
            isFloat = true
            idx++
            consumeDigits()
        }
        if (peek() == 'e' || peek() == 'E') {
            isFloat = true
            idx++
            if (peek() == '+' || peek() == '-') idx++
            consumeDigits()
        }
        return isFloat
    }

    private fun consumeLiteral(lit: String, value: Any?): Any? {
        require(text.startsWith(lit, idx)) { "Expected '$lit' at $idx" }
        idx += lit.length
        return value
    }

    private fun skipWs() {
        while (idx < text.length && text[idx] in " \t\r\n") idx++
    }

    private fun peek(): Char = if (idx < text.length) text[idx] else '\u0000'

    private fun expect(ch: Char) {
        require(idx < text.length && text[idx] == ch) { "Expected '$ch' at $idx" }
        idx++
    }
}

private object JsonEscapeDecoder {
    private const val UNICODE_HEX_LEN = 4
    private const val HEX_RADIX = 16

    fun readEscape(text: String, startIdx: Int): Pair<Char, Int> {
        require(startIdx < text.length) { "Truncated escape sequence" }
        val esc = text[startIdx]
        val next = startIdx + 1
        return when (esc) {
            '"',
            '\\',
            '/' -> esc to next
            'b' -> '\b' to next
            'f' -> '\u000c' to next
            'n' -> '\n' to next
            'r' -> '\r' to next
            't' -> '\t' to next
            'u' -> {
                require(next + UNICODE_HEX_LEN <= text.length) { "Truncated unicode escape" }
                val hex = text.substring(next, next + UNICODE_HEX_LEN)
                hex.toInt(HEX_RADIX).toChar() to (next + UNICODE_HEX_LEN)
            }
            else -> throw IllegalArgumentException("Invalid escape '\\$esc'")
        }
    }
}
