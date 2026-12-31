package dev.caracal.protocol

import java.time.Instant

/**
 * Ed25519 keyring supporting key-ID (`kid:<id>:<base64>`) signatures, key rollover, and revocation lists
 * while retaining compatibility with legacy raw base64 signatures.
 */
data class Ed25519Keyring(
    val keysById: Map<String, String>,
    val revokedKeyIds: Set<String> = emptySet(),
) {
    fun verify(data: ByteArray, signatureValue: String): Boolean {
        val trimmed = signatureValue.trim()
        if (trimmed.isEmpty()) return false
        return if (trimmed.startsWith(KID_PREFIX)) {
            val parts = trimmed.split(':', limit = KID_PARTS)
            if (parts.size != KID_PARTS) {
                false
            } else {
                val keyId = parts[1].trim()
                val sigBase64 = parts[2].trim()
                val pubkey = if (keyId.isNotEmpty() && keyId !in revokedKeyIds) keysById[keyId] else null
                pubkey != null && Ed25519SignatureVerifier.verifyBase64(data, sigBase64, pubkey)
            }
        } else {
            keysById.entries.any { (id, key) ->
                id !in revokedKeyIds && Ed25519SignatureVerifier.verifyBase64(data, trimmed, key)
            }
        }
    }

    companion object {
        const val DEFAULT_KEY_ID = "default"
        private const val KID_PREFIX = "kid:"
        private const val KID_PARTS = 3

        fun fromSingleKey(pubkeyBase64: String, keyId: String = DEFAULT_KEY_ID): Ed25519Keyring =
            Ed25519Keyring(keysById = mapOf(keyId to pubkeyBase64.trim()))
    }
}

/** Validates monotonic anti-rollback version floors and optional ISO-8601 expiry timestamps. */
object ManifestFreshnessPolicy {
    fun validateAntiRollback(
        candidateVersion: Long,
        minAllowedVersion: Long,
        expiresAtIso: String? = null,
        nowEpochMs: Long = System.currentTimeMillis(),
    ): Boolean {
        if (candidateVersion < minAllowedVersion) return false
        val expiry = expiresAtIso?.trim().orEmpty()
        return if (expiry.isEmpty()) {
            true
        } else {
            val expiresMs = runCatching { Instant.parse(expiry).toEpochMilli() }.getOrNull()
            expiresMs != null && expiresMs > nowEpochMs
        }
    }
}
