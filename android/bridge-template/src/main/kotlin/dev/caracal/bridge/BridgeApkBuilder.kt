package dev.caracal.bridge

import java.io.ByteArrayOutputStream
import java.security.KeyPair
import java.security.MessageDigest
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream

/** Signed bridge APK bytes paired with the SHA-256 hex digest of its signing certificate. */
data class SignedBridgeApk(val apkBytes: ByteArray, val certSha256Hex: String) {
    override fun equals(other: Any?): Boolean {
        if (this === other) return true
        if (other !is SignedBridgeApk) return false
        return certSha256Hex == other.certSha256Hex && apkBytes.contentEquals(other.apkBytes)
    }

    override fun hashCode(): Int = 31 * apkBytes.contentHashCode() + certSha256Hex.hashCode()
}

/** Builds a minimal unsigned bridge APK and signs it with APK Signature Scheme v2. */
object BridgeApkBuilder {
    private const val MANIFEST_ENTRY = "META-INF/MANIFEST.MF"
    private const val BRIDGE_METADATA_ENTRY = "assets/caracal-bridge.json"
    private const val MANIFEST_CONTENT = "Manifest-Version: 1.0\r\nCreated-By: Caracal Bridge Builder\r\n\r\n"

    fun buildUnsignedApk(appId: String, label: String, exec: String): ByteArray {
        require(appId.isNotBlank()) { "appId must not be blank" }
        require(label.isNotBlank()) { "label must not be blank" }
        require(exec.isNotBlank()) { "exec must not be blank" }

        val out = ByteArrayOutputStream()
        ZipOutputStream(out).use { zip ->
            writeEntry(zip, MANIFEST_ENTRY, MANIFEST_CONTENT.toByteArray(Charsets.UTF_8))
            writeEntry(
                zip,
                BRIDGE_METADATA_ENTRY,
                buildMetadataJson(appId, label, exec).toByteArray(Charsets.UTF_8),
            )
        }
        return out.toByteArray()
    }

    fun buildAndSign(
        appId: String,
        label: String,
        exec: String,
        keyPair: KeyPair,
        certDer: ByteArray,
    ): SignedBridgeApk {
        val unsigned = buildUnsignedApk(appId, label, exec)
        val signed = ApkSchemeV2Signer.signApkV2(unsigned, keyPair, certDer)
        val certSha256Hex = sha256Hex(certDer)
        return SignedBridgeApk(apkBytes = signed, certSha256Hex = certSha256Hex)
    }

    internal fun sha256Hex(data: ByteArray): String =
        MessageDigest.getInstance("SHA-256").digest(data).joinToString(separator = "") { "%02x".format(it) }

    private fun writeEntry(zip: ZipOutputStream, name: String, content: ByteArray) {
        val entry = ZipEntry(name).apply { time = 0L }
        zip.putNextEntry(entry)
        zip.write(content)
        zip.closeEntry()
    }

    private fun buildMetadataJson(appId: String, label: String, exec: String): String =
        """{"appId":"${escapeJson(appId)}","label":"${escapeJson(label)}","exec":"${escapeJson(exec)}"}"""

    private fun escapeJson(value: String): String =
        buildString(value.length) {
            for (ch in value) {
                when (ch) {
                    '\\' -> append("\\\\")
                    '"' -> append("\\\"")
                    '\n' -> append("\\n")
                    '\r' -> append("\\r")
                    '\t' -> append("\\t")
                    else -> append(ch)
                }
            }
        }
}
