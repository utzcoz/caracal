package dev.caracal.app

import dev.caracal.protocol.Ed25519SignatureVerifier

/** Delegates to the shared [Ed25519SignatureVerifier] in `:core-protocol`. */
internal object Ed25519Verifier {
    fun verifySpki(message: ByteArray, signature: ByteArray, spkiPublicKey: ByteArray): Boolean =
        Ed25519SignatureVerifier.verifySpki(message, signature, spkiPublicKey)

    fun verify(message: ByteArray, signature: ByteArray, rawPublicKey: ByteArray): Boolean =
        Ed25519SignatureVerifier.verify(message, signature, rawPublicKey)
}
