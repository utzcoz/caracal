package dev.caracal.bridge

import android.content.pm.PackageManager
import android.content.pm.Signature
import java.security.MessageDigest

/** Verifies that an Android caller package holds the expected signing certificate SHA-256 digest. */
object BridgeCallerVerifier {
    private const val HEX_RADIX = 16
    private const val SHA256_BYTES = 32
    private const val SHA256_HEX_LEN = SHA256_BYTES * 2

    /** Returns `true` if [packageName] is signed with a certificate matching [expectedSha256Hex]. */
    fun verifyCaller(
        packageManager: PackageManager,
        packageName: String,
        expectedSha256Hex: String,
    ): Boolean {
        val expectedBytes = decodeSha256Hex(expectedSha256Hex) ?: return false
        val signatures = readPackageSignatures(packageManager, packageName)
        return signatures.any { cert -> verifyDigestConstantTime(cert.toByteArray(), expectedBytes) }
    }

    /** Constant-time check that SHA-256([certDer]) equals [expectedSha256Bytes]. */
    fun verifyDigestConstantTime(certDer: ByteArray, expectedSha256Bytes: ByteArray): Boolean {
        val actualDigest = MessageDigest.getInstance("SHA-256").digest(certDer)
        return MessageDigest.isEqual(actualDigest, expectedSha256Bytes)
    }

    private fun readPackageSignatures(packageManager: PackageManager, packageName: String): Array<Signature> {
        return try {
            val info = packageManager.getPackageInfo(packageName, PackageManager.GET_SIGNING_CERTIFICATES)
            val signingInfo = info.signingInfo ?: return emptyArray()
            if (signingInfo.hasMultipleSigners()) {
                signingInfo.apkContentsSigners
            } else {
                signingInfo.signingCertificateHistory
            }
        } catch (_: PackageManager.NameNotFoundException) {
            emptyArray()
        }
    }

    internal fun decodeSha256Hex(hex: String): ByteArray? {
        val normalized = hex.trim().lowercase().replace(":", "")
        if (normalized.length != SHA256_HEX_LEN || normalized.any { !it.isHexDigit() }) {
            return null
        }
        return ByteArray(SHA256_BYTES) { index ->
            normalized.substring(index * 2, index * 2 + 2).toInt(HEX_RADIX).toByte()
        }
    }

    private fun Char.isHexDigit(): Boolean = this in '0'..'9' || this in 'a'..'f'
}
