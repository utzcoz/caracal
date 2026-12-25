package dev.caracal.app

import android.content.Context
import android.util.Base64
import android.util.Log
import java.io.IOException
import java.security.GeneralSecurityException
import java.security.KeyFactory
import java.security.Signature
import java.security.spec.X509EncodedKeySpec
import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject

object CatalogManager {
    private const val TAG = "CaracalCatalog"
    const val ASSET_CATALOG_JSON = "catalog/catalog.json"
    const val ASSET_CATALOG_SIG = "catalog/catalog.sig"
    const val ASSET_PUBKEY = "catalog/pubkey.ed25519"
    private const val SIGNATURE_ALGO = "Ed25519"

    data class CatalogApp(
        val id: String,
        val name: String,
        val summary: String,
        val packageName: String,
        val version: String,
        val exec: String,
    )

    data class VerifiedCatalog(
        val version: Int,
        val apps: List<CatalogApp>,
        val rawBytes: ByteArray,
    ) {
        override fun equals(other: Any?): Boolean =
            when {
                this === other -> true
                other !is VerifiedCatalog -> false
                else -> version == other.version && apps == other.apps && rawBytes.contentEquals(other.rawBytes)
            }

        override fun hashCode(): Int {
            var result = version
            result = HASH_PRIME * result + apps.hashCode()
            result = HASH_PRIME * result + rawBytes.contentHashCode()
            return result
        }
    }

    private const val HASH_PRIME = 31

    @Throws(IOException::class, SecurityException::class, JSONException::class)
    fun loadVerifiedCatalog(context: Context): VerifiedCatalog {
        val rawJson = readAssetBytes(context, ASSET_CATALOG_JSON)
        val sigBase64 = readAssetBytes(context, ASSET_CATALOG_SIG).toString(Charsets.UTF_8)
        val pubkeyBase64 = readAssetBytes(context, ASSET_PUBKEY).toString(Charsets.UTF_8)
        if (!verifyRaw(rawJson, sigBase64, pubkeyBase64)) {
            throw SecurityException("Catalog Ed25519 signature verification failed")
        }
        return parseCatalog(rawJson)
    }

    fun verifyRaw(data: ByteArray, sigBase64: String, pubkeyBase64: String): Boolean =
        try {
            val sigBytes = Base64.decode(sigBase64.trim(), Base64.DEFAULT)
            val keyBytes = Base64.decode(pubkeyBase64.trim(), Base64.DEFAULT)
            val pubKey = KeyFactory.getInstance(SIGNATURE_ALGO).generatePublic(X509EncodedKeySpec(keyBytes))
            val verifier = Signature.getInstance(SIGNATURE_ALGO)
            verifier.initVerify(pubKey)
            verifier.update(data)
            verifier.verify(sigBytes)
        } catch (e: GeneralSecurityException) {
            Log.d(TAG, "Ed25519 verify failed: ${e.message}")
            false
        } catch (e: IllegalArgumentException) {
            Log.d(TAG, "Ed25519 base64 decode failed: ${e.message}")
            false
        }

    internal fun readAssetBytes(context: Context, assetPath: String): ByteArray =
        context.assets.open(assetPath).use { it.readBytes() }

    private fun parseCatalog(rawBytes: ByteArray): VerifiedCatalog {
        val root = JSONObject(rawBytes.toString(Charsets.UTF_8))
        val version = root.optInt("version", 1)
        val appsArray = root.optJSONArray("apps") ?: JSONArray()
        val apps = ArrayList<CatalogApp>(appsArray.length())
        for (i in 0 until appsArray.length()) {
            val obj = appsArray.getJSONObject(i)
            val pkgArray = obj.optJSONArray("packages")
            val primaryPkg =
                if (pkgArray != null && pkgArray.length() > 0) {
                    pkgArray.optString(0, "")
                } else {
                    obj.optString("package", obj.optString("deb", ""))
                }
            apps.add(
                CatalogApp(
                    id = obj.optString("id", ""),
                    name = obj.optString("name", obj.optString("title", "")),
                    summary = obj.optString("summary", obj.optString("description", "")),
                    packageName = primaryPkg,
                    version = obj.optString("version", ""),
                    exec = obj.optString("exec", ""),
                ),
            )
        }
        return VerifiedCatalog(version = version, apps = apps, rawBytes = rawBytes)
    }
}
