package dev.caracal.app

import android.content.Context
import android.content.Intent
import androidx.core.content.FileProvider
import dev.caracal.backend.tracebox.ChunkedDownloadSpec
import dev.caracal.backend.tracebox.ResumableChunkedDownloader
import dev.caracal.protocol.Ed25519Keyring
import dev.caracal.protocol.ManifestFreshnessPolicy
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URI
import java.net.URL

internal data class AppUpdateArtifact(
    val url: String,
    val sha256: String,
    val sizeBytes: Long,
)

internal data class AppUpdateManifest(
    val versionCode: Int,
    val versionName: String,
    val expiresAt: String?,
    val releaseNotes: String,
    val artifacts: Map<String, AppUpdateArtifact>,
)

internal object AppUpdateChecker {
    const val MAX_APK_BYTES: Long = 256L * 1024L * 1024L
    private const val MAX_MANIFEST_BYTES = 64 * 1024
    private const val MAX_SIG_BYTES = 4096
    private const val CONNECT_TIMEOUT_MS = 15_000
    private const val READ_TIMEOUT_MS = 30_000
    private const val HTTP_OK_START = 200
    private const val HTTP_OK_END = 299
    private val SHA256_REGEX = Regex("^[0-9a-fA-F]{64}$")

    fun parseUpdateManifest(jsonText: String): AppUpdateManifest {
        val root = CatalogJson.parseObject(jsonText)
        val versionCode = (root["versionCode"] as? Number)?.toInt() ?: 0
        val versionName = (root["versionName"] as? String)?.trim().orEmpty()
        val expiresAt = (root["expiresAt"] as? String)?.trim()?.takeIf { it.isNotEmpty() }
        val releaseNotes = (root["releaseNotes"] as? String).orEmpty()
        require(versionCode >= 1) { "Update manifest versionCode must be >= 1" }
        require(versionName.isNotBlank()) { "Update manifest missing versionName" }
        val rawArtifacts = root["artifacts"] as? Map<*, *> ?: emptyMap<Any?, Any?>()
        val artifacts = LinkedHashMap<String, AppUpdateArtifact>()
        for ((k, v) in rawArtifacts) {
            val abi = (k as? String)?.trim().orEmpty()
            val obj = v as? Map<*, *> ?: continue
            if (abi.isNotEmpty()) {
                artifacts[abi] = parseArtifact(abi, obj)
            }
        }
        require(artifacts.isNotEmpty()) { "Update manifest missing artifacts" }
        return AppUpdateManifest(
            versionCode = versionCode,
            versionName = versionName,
            expiresAt = expiresAt,
            releaseNotes = releaseNotes,
            artifacts = artifacts,
        )
    }

    fun selectArtifactForArch(
        manifest: AppUpdateManifest,
        hostArch: HostArchitecture,
    ): AppUpdateArtifact? {
        val preferredAbi = if (hostArch == HostArchitecture.ARM64) "arm64-v8a" else "x86_64"
        return manifest.artifacts[preferredAbi] ?: manifest.artifacts["universal"]
    }

    fun verifyAndFilterUpdate(
        manifestBytes: ByteArray,
        sigValue: String,
        keyring: Ed25519Keyring,
        currentVersionCode: Int,
        nowEpochMs: Long = System.currentTimeMillis(),
    ): AppUpdateManifest? {
        if (!keyring.verify(manifestBytes, sigValue)) {
            throw SecurityException("App update manifest Ed25519 signature verification failed")
        }
        val manifest = parseUpdateManifest(manifestBytes.toString(Charsets.UTF_8))
        val fresh =
            ManifestFreshnessPolicy.validateAntiRollback(
                candidateVersion = manifest.versionCode.toLong(),
                minAllowedVersion = 1L,
                expiresAtIso = manifest.expiresAt,
                nowEpochMs = nowEpochMs,
            )
        if (!fresh) {
            throw SecurityException("App update manifest is expired or invalid")
        }
        return manifest.takeIf { it.versionCode > currentVersionCode }
    }

    fun checkForUpdate(
        manifestUrl: String,
        keyring: Ed25519Keyring,
        currentVersionCode: Int,
        nowEpochMs: Long = System.currentTimeMillis(),
    ): Result<AppUpdateManifest?> = runCatching {
        val manifestBytes = fetchBoundedHttps(manifestUrl, MAX_MANIFEST_BYTES)
        val sigValue = fetchBoundedHttps("$manifestUrl.sig", MAX_SIG_BYTES).toString(Charsets.UTF_8)
        verifyAndFilterUpdate(manifestBytes, sigValue, keyring, currentVersionCode, nowEpochMs)
    }

    fun checkPolicyUpdate(context: Context): AppUpdateManifest? {
        val url = EnterprisePolicyManager.readPolicy(context).customUpdateUrl
        return if (url.isEmpty()) {
            null
        } else {
            runCatching {
                val pubkey =
                    CatalogManager.readAssetBytes(context, CatalogManager.ASSET_PUBKEY)
                        .toString(Charsets.UTF_8)
                val keyring = Ed25519Keyring.fromSingleKey(pubkey)
                val currentVersionCode = runCatching {
                    context.packageManager.getPackageInfo(context.packageName, 0).longVersionCode.toInt()
                }
                    .getOrDefault(1)
                checkForUpdate(url, keyring, currentVersionCode).getOrNull()
            }
                .getOrNull()
        }
    }

    fun downloadVerifiedApk(
        context: Context,
        artifact: AppUpdateArtifact,
        onProgress: (Long, Long) -> Unit = { _, _ -> },
    ): Result<File> = runCatching {
        val updatesDir = File(context.filesDir, "updates").apply { mkdirs() }
        val target = File(updatesDir, "caracal-update.apk")
        val spec =
            ChunkedDownloadSpec(
                urls = listOf(artifact.url),
                expectedSha256 = artifact.sha256,
                expectedSizeBytes = artifact.sizeBytes,
                maxBytes = MAX_APK_BYTES,
            )
        ResumableChunkedDownloader.downloadVerified(spec, target, onProgress)
        target
    }

    fun createInstallIntent(context: Context, apkFile: File): Intent {
        val uri = FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", apkFile)
        return Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(uri, "application/vnd.android.package-archive")
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
    }

    private fun parseArtifact(abi: String, obj: Map<*, *>): AppUpdateArtifact {
        val url = (obj["url"] as? String)?.trim().orEmpty()
        val sha256 = (obj["sha256"] as? String)?.trim().orEmpty().lowercase()
        val sizeBytes = (obj["sizeBytes"] as? Number)?.toLong() ?: -1L
        val uri = runCatching { URI(url) }.getOrNull()
        require(uri?.scheme?.lowercase() == "https" && !uri.host.isNullOrBlank()) {
            "Update artifact '$abi' must use HTTPS URL"
        }
        require(SHA256_REGEX.matches(sha256)) { "Update artifact '$abi' has invalid sha256" }
        require(sizeBytes in 1..MAX_APK_BYTES) {
            "Update artifact '$abi' size out of range: $sizeBytes"
        }
        return AppUpdateArtifact(url = url, sha256 = sha256, sizeBytes = sizeBytes)
    }

    private fun fetchBoundedHttps(url: String, maxBytes: Int): ByteArray {
        val uri = runCatching { URI(url.trim()) }.getOrNull()
        if (uri?.scheme?.lowercase() != "https" || uri.host.isNullOrBlank()) {
            throw IOException("Refusing non-HTTPS update URL: $url")
        }
        val conn =
            (URL(url).openConnection() as HttpURLConnection).apply {
                instanceFollowRedirects = false
                connectTimeout = CONNECT_TIMEOUT_MS
                readTimeout = READ_TIMEOUT_MS
            }
        return try {
            readBoundedResponse(conn, maxBytes)
        } finally {
            conn.disconnect()
        }
    }

    private fun readBoundedResponse(conn: HttpURLConnection, maxBytes: Int): ByteArray {
        val code = conn.responseCode
        if (code !in HTTP_OK_START..HTTP_OK_END) throw IOException("HTTP $code")
        return conn.inputStream.use { input ->
            val raw = input.readNBytes(maxBytes + 1)
            if (raw.size > maxBytes) throw IOException("Response exceeds $maxBytes bytes")
            raw
        }
    }
}
