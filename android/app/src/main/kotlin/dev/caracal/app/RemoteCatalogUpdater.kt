package dev.caracal.app

import android.content.Context
import android.system.Os
import android.system.OsConstants
import dev.caracal.backend.tracebox.DebianMirrorSelection
import dev.caracal.protocol.Ed25519Keyring
import dev.caracal.protocol.ManifestFreshnessPolicy
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URI
import java.net.URL

internal object RemoteCatalogUpdater {
    private const val CACHE_DIR_NAME = "catalog"
    private const val CATALOG_FILE_NAME = "catalog.json"
    private const val SIG_FILE_NAME = "catalog.sig"
    private const val MAX_CATALOG_BYTES = 2 * 1024 * 1024
    private const val MAX_SIG_BYTES = 4096
    private const val CONNECT_TIMEOUT_MS = 15_000
    private const val READ_TIMEOUT_MS = 30_000
    private const val HTTP_OK_START = 200
    private const val HTTP_OK_END = 299
    private val OWNER_RW_MODE = OsConstants.S_IRUSR or OsConstants.S_IWUSR

    fun loadCachedVerifiedCatalog(
        context: Context,
        bundledVersion: Int,
        keyring: Ed25519Keyring,
        nowEpochMs: Long = System.currentTimeMillis(),
    ): CatalogManager.VerifiedCatalog? {
        val dir = File(context.filesDir, CACHE_DIR_NAME)
        val jsonFile = File(dir, CATALOG_FILE_NAME)
        val sigFile = File(dir, SIG_FILE_NAME)
        if (!jsonFile.isFile || !sigFile.isFile) return null
        val verified = runCatching {
            val rawJson = jsonFile.readBytes()
            val sigValue = sigFile.readText(Charsets.UTF_8)
            verifyAndParse(rawJson, sigValue, keyring, bundledVersion, nowEpochMs)
        }
            .getOrNull()
        if (verified == null) {
            clearCache(jsonFile, sigFile)
        }
        return verified
    }

    fun fetchAndCacheVerifiedCatalog(
        context: Context,
        catalogJsonUrl: String,
        keyring: Ed25519Keyring,
        currentVersion: Int,
        mirrorSelection: DebianMirrorSelection = DebianMirrorSelection.DEFAULT,
        nowEpochMs: Long = System.currentTimeMillis(),
    ): Result<CatalogManager.VerifiedCatalog> = runCatching {
        requireHttps(catalogJsonUrl)
        val rawJson = fetchBoundedHttps(catalogJsonUrl, MAX_CATALOG_BYTES, mirrorSelection)
        val sigValue =
            fetchBoundedHttps("$catalogJsonUrl.sig", MAX_SIG_BYTES, mirrorSelection).toString(Charsets.UTF_8)
        val catalog = verifyAndParse(rawJson, sigValue, keyring, currentVersion, nowEpochMs)
        val dir = File(context.filesDir, CACHE_DIR_NAME).apply { mkdirs() }
        writePrivateAtomic(File(dir, CATALOG_FILE_NAME), rawJson)
        writePrivateAtomic(File(dir, SIG_FILE_NAME), sigValue.trim().toByteArray(Charsets.UTF_8))
        catalog
    }

    fun refreshFromPolicyIfConfigured(
        context: Context,
        mirrorSelection: DebianMirrorSelection,
    ): CatalogManager.VerifiedCatalog? {
        val url = EnterprisePolicyManager.readPolicy(context).customCatalogUrl
        return if (url.isEmpty()) {
            null
        } else {
            runCatching {
                val pubkey =
                    CatalogManager.readAssetBytes(context, CatalogManager.ASSET_PUBKEY)
                        .toString(Charsets.UTF_8)
                val bundled =
                    CatalogManager.parseCatalog(
                        CatalogManager.readAssetBytes(context, CatalogManager.ASSET_CATALOG_JSON),
                    )
                val keyring = Ed25519Keyring.fromSingleKey(pubkey)
                fetchAndCacheVerifiedCatalog(context, url, keyring, bundled.version, mirrorSelection)
                    .getOrNull()
            }
                .getOrNull()
        }
    }

    internal fun verifyAndParse(
        rawJson: ByteArray,
        sigValue: String,
        keyring: Ed25519Keyring,
        minVersion: Int,
        nowEpochMs: Long,
    ): CatalogManager.VerifiedCatalog {
        if (!keyring.verify(rawJson, sigValue)) {
            throw SecurityException("Remote catalog Ed25519 signature verification failed")
        }
        val text = rawJson.toString(Charsets.UTF_8)
        val root = CatalogJson.parseObject(text)
        val expiresAt = root["expiresAt"] as? String
        val catalog = CatalogManager.parseCatalog(rawJson)
        val fresh =
            ManifestFreshnessPolicy.validateAntiRollback(
                candidateVersion = catalog.version.toLong(),
                minAllowedVersion = minVersion.toLong(),
                expiresAtIso = expiresAt,
                nowEpochMs = nowEpochMs,
            )
        if (!fresh) {
            throw SecurityException("Remote catalog failed anti-rollback or expiry check")
        }
        return catalog
    }

    private fun clearCache(jsonFile: File, sigFile: File) {
        jsonFile.delete()
        sigFile.delete()
    }

    private fun writePrivateAtomic(target: File, bytes: ByteArray) {
        val tmp = File(target.parentFile, "${target.name}.tmp")
        tmp.writeBytes(bytes)
        runCatching { Os.chmod(tmp.absolutePath, OWNER_RW_MODE) }
        if (!tmp.renameTo(target)) {
            target.writeBytes(bytes)
            runCatching { Os.chmod(target.absolutePath, OWNER_RW_MODE) }
            tmp.delete()
        }
    }

    private fun requireHttps(rawUrl: String) {
        val uri = runCatching { URI(rawUrl.trim()) }.getOrNull()
        val ok = uri?.scheme?.lowercase() == "https" && !uri.host.isNullOrBlank()
        if (!ok) throw IOException("Refusing non-HTTPS catalog URL: $rawUrl")
    }

    private fun fetchBoundedHttps(
        url: String,
        maxBytes: Int,
        mirrorSelection: DebianMirrorSelection,
    ): ByteArray {
        val errors = mutableListOf<String>()
        for (candidate in MesaPackDownloader.resolveCandidateUrls(url, mirrorSelection)) {
            try {
                return readSingleHttps(candidate, maxBytes)
            } catch (e: IOException) {
                errors.add("$candidate: ${e.message}")
            }
        }
        throw IOException("Failed to fetch $url: ${errors.joinToString("; ")}")
    }

    private fun readSingleHttps(candidate: String, maxBytes: Int): ByteArray {
        requireHttps(candidate)
        val conn =
            (URL(candidate).openConnection() as HttpURLConnection).apply {
                instanceFollowRedirects = false
                connectTimeout = CONNECT_TIMEOUT_MS
                readTimeout = READ_TIMEOUT_MS
            }
        return try {
            val code = conn.responseCode
            if (code !in HTTP_OK_START..HTTP_OK_END) throw IOException("HTTP $code")
            conn.inputStream.use { input ->
                val raw = input.readNBytes(maxBytes + 1)
                if (raw.size > maxBytes) throw IOException("Response exceeds $maxBytes bytes")
                raw
            }
        } finally {
            conn.disconnect()
        }
    }
}
