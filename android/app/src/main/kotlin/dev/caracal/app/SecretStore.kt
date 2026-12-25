package dev.caracal.app

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import android.util.Log
import java.io.File
import java.io.IOException
import java.security.GeneralSecurityException
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

class SecretStore(context: Context) {
    private val storeFile = File(context.filesDir, SECRETS_FILENAME)
    private val lock = Any()

    fun put(key: String, value: String) {
        require(key.isNotEmpty()) { "Secret key must not be empty" }
        synchronized(lock) {
            val entries = loadRawEntries()
            val secretKey = getOrCreateKey()
            val cipher = Cipher.getInstance(CIPHER_TRANSFORM)
            cipher.init(Cipher.ENCRYPT_MODE, secretKey)
            val ivB64 = Base64.encodeToString(cipher.iv, Base64.NO_WRAP)
            val ciphertext = cipher.doFinal(value.toByteArray(Charsets.UTF_8))
            val cipherB64 = Base64.encodeToString(ciphertext, Base64.NO_WRAP)
            entries[encodeKey(key)] = ivB64 to cipherB64
            saveRawEntries(entries)
        }
    }

    fun get(key: String): String? =
        synchronized(lock) {
            val pair = loadRawEntries()[encodeKey(key)]
            if (pair != null) decryptPair(pair.first, pair.second) else null
        }

    fun delete(key: String): Boolean =
        synchronized(lock) {
            val entries = loadRawEntries()
            val removed = entries.remove(encodeKey(key)) != null
            if (removed) {
                saveRawEntries(entries)
            }
            removed
        }

    private fun decryptPair(ivB64: String, cipherB64: String): String? =
        try {
            val iv = Base64.decode(ivB64, Base64.NO_WRAP)
            val ciphertext = Base64.decode(cipherB64, Base64.NO_WRAP)
            val cipher = Cipher.getInstance(CIPHER_TRANSFORM)
            cipher.init(Cipher.DECRYPT_MODE, getOrCreateKey(), GCMParameterSpec(GCM_TAG_BITS, iv))
            String(cipher.doFinal(ciphertext), Charsets.UTF_8)
        } catch (e: GeneralSecurityException) {
            Log.w(TAG, "Failed to decrypt secret: ${e.message}")
            null
        } catch (e: IllegalArgumentException) {
            Log.w(TAG, "Malformed secret encoding: ${e.message}")
            null
        }

    private fun getOrCreateKey(): SecretKey {
        val keyStore = KeyStore.getInstance(ANDROID_KEY_STORE).apply { load(null) }
        val existing = keyStore.getKey(KEY_ALIAS, null) as? SecretKey
        return existing ?: generateAesKey()
    }

    private fun generateAesKey(): SecretKey {
        val spec =
            KeyGenParameterSpec.Builder(
                    KEY_ALIAS,
                    KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
                )
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(AES_KEY_BITS)
                .build()
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, ANDROID_KEY_STORE)
            .apply { init(spec) }
            .generateKey()
    }

    private fun loadRawEntries(): LinkedHashMap<String, Pair<String, String>> {
        val map = LinkedHashMap<String, Pair<String, String>>()
        if (!storeFile.isFile) return map
        try {
            storeFile.forEachLine(Charsets.UTF_8) { line ->
                val parts = line.split(FIELD_DELIMITER)
                if (parts.size == ENTRY_FIELD_COUNT) {
                    map[parts[0]] = parts[1] to parts[2]
                }
            }
        } catch (e: IOException) {
            Log.w(TAG, "Failed to read secrets store: ${e.message}")
        }
        return map
    }

    private fun saveRawEntries(entries: Map<String, Pair<String, String>>) {
        val parent = storeFile.parentFile
        if (parent != null && !parent.exists()) {
            parent.mkdirs()
        }
        val tmpFile = File(parent, "$SECRETS_FILENAME.tmp")
        val content =
            entries.entries.joinToString(separator = "\n", postfix = if (entries.isEmpty()) "" else "\n") {
                "${it.key}$FIELD_DELIMITER${it.value.first}$FIELD_DELIMITER${it.value.second}"
            }
        tmpFile.writeText(content, Charsets.UTF_8)
        if (!tmpFile.renameTo(storeFile)) {
            storeFile.writeText(content, Charsets.UTF_8)
            tmpFile.delete()
        }
    }

    private fun encodeKey(key: String): String =
        Base64.encodeToString(key.toByteArray(Charsets.UTF_8), Base64.NO_WRAP)

    companion object {
        private const val TAG = "CaracalSecretStore"
        private const val ANDROID_KEY_STORE = "AndroidKeyStore"
        private const val KEY_ALIAS = "caracal_secret_key"
        private const val SECRETS_FILENAME = "secrets.enc"
        private const val CIPHER_TRANSFORM = "AES/GCM/NoPadding"
        private const val AES_KEY_BITS = 256
        private const val GCM_TAG_BITS = 128
        private const val FIELD_DELIMITER = ':'
        private const val ENTRY_FIELD_COUNT = 3
    }
}
