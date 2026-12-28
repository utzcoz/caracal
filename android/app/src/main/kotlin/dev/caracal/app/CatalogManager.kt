package dev.caracal.app

import android.content.Context
import android.util.Log
import java.io.IOException
import java.security.GeneralSecurityException
import java.security.KeyFactory
import java.security.NoSuchAlgorithmException
import java.security.Signature
import java.security.spec.X509EncodedKeySpec
import java.util.Base64
import org.json.JSONException

object CatalogManager {
    private const val TAG = "CaracalCatalog"
    const val ASSET_CATALOG_JSON = "catalog/catalog.json"
    const val ASSET_CATALOG_SIG = "catalog/catalog.sig"
    const val ASSET_PUBKEY = "catalog/pubkey.ed25519"
    private const val SIGNATURE_ALGO = "Ed25519"
    private const val HASH_PRIME = 31

    data class ArchPackageSpec(
        val packages: List<String>? = null,
        val exec: String? = null,
        val debUrl: String? = null,
    )

    data class ResolvedAppSpec(
        val app: CatalogApp,
        val hostArch: HostArchitecture,
        val packages: List<String>,
        val exec: String,
        val debUrl: String?,
    )

    data class CatalogApp(
        val id: String,
        val name: String,
        val summary: String,
        val packageName: String,
        val version: String,
        val exec: String,
        val packages: List<String> = if (packageName.isNotEmpty()) listOf(packageName) else emptyList(),
        val categories: List<String> = emptyList(),
        val quirkProfile: String = "",
        val architectures: Set<HostArchitecture> = setOf(HostArchitecture.ARM64, HostArchitecture.X86_64),
        val archOverrides: Map<HostArchitecture, ArchPackageSpec> = emptyMap(),
    ) {
        fun supports(arch: HostArchitecture): Boolean = arch in architectures

        fun resolveFor(arch: HostArchitecture): ResolvedAppSpec {
            require(supports(arch)) { "App '$id' does not support architecture ${arch.catalogArch}" }
            val override = archOverrides[arch]
            val resolvedPackages = override?.packages?.takeIf { it.isNotEmpty() } ?: packages
            val resolvedExec = override?.exec?.takeIf { it.isNotBlank() } ?: exec
            return ResolvedAppSpec(
                app = this,
                hostArch = arch,
                packages = resolvedPackages,
                exec = resolvedExec,
                debUrl = override?.debUrl?.takeIf { it.isNotBlank() },
            )
        }
    }

    data class VerifiedCatalog(
        val version: Int,
        val apps: List<CatalogApp>,
        val rawBytes: ByteArray,
    ) {
        fun compatibleApps(arch: HostArchitecture = HostArchitecture.detect()): List<CatalogApp> =
            filterForArchitecture(apps, arch)

        fun incompatibleCount(arch: HostArchitecture = HostArchitecture.detect()): Int = apps.count {
            !it.supports(arch)
        }

        override fun equals(other: Any?): Boolean =
            when {
                this === other -> true
                other !is VerifiedCatalog -> false
                else ->
                    version == other.version && apps == other.apps && rawBytes.contentEquals(other.rawBytes)
            }

        override fun hashCode(): Int {
            var result = version
            result = HASH_PRIME * result + apps.hashCode()
            result = HASH_PRIME * result + rawBytes.contentHashCode()
            return result
        }
    }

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

    fun filterForArchitecture(
        apps: List<CatalogApp>,
        arch: HostArchitecture = HostArchitecture.detect(),
    ): List<CatalogApp> = apps.filter { it.supports(arch) }

    fun verifyRaw(data: ByteArray, sigBase64: String, pubkeyBase64: String): Boolean {
        val (sigBytes, keyBytes) =
            try {
                Base64.getMimeDecoder().decode(sigBase64.trim()) to
                    Base64.getMimeDecoder().decode(pubkeyBase64.trim())
            } catch (e: IllegalArgumentException) {
                Log.d(TAG, "Ed25519 base64 decode failed: ${e.message}")
                return false
            }
        return try {
            val pubKey = KeyFactory.getInstance(SIGNATURE_ALGO).generatePublic(X509EncodedKeySpec(keyBytes))
            val verifier = Signature.getInstance(SIGNATURE_ALGO)
            verifier.initVerify(pubKey)
            verifier.update(data)
            verifier.verify(sigBytes)
        } catch (e: NoSuchAlgorithmException) {
            Log.d(TAG, "JCA Ed25519 unavailable (${e.message}), using pure-Kotlin verifier")
            Ed25519Verifier.verifySpki(data, sigBytes, keyBytes)
        } catch (e: GeneralSecurityException) {
            Log.d(TAG, "Ed25519 verify failed: ${e.message}")
            false
        }
    }

    internal fun readAssetBytes(context: Context, assetPath: String): ByteArray =
        context.assets.open(assetPath).use { it.readBytes() }

    internal fun parseCatalog(rawBytes: ByteArray): VerifiedCatalog {
        val root = CatalogJson.parseObject(rawBytes.toString(Charsets.UTF_8))
        val version = (root["version"] as? Number)?.toInt() ?: 1
        val appsList = root["apps"] as? List<*> ?: emptyList<Any?>()
        val apps = ArrayList<CatalogApp>(appsList.size)
        for (entry in appsList) {
            @Suppress("UNCHECKED_CAST") val obj = entry as? Map<String, Any?> ?: continue
            apps.add(parseApp(obj))
        }
        return VerifiedCatalog(version = version, apps = apps, rawBytes = rawBytes)
    }

    private fun parseApp(obj: Map<String, Any?>): CatalogApp {
        val parsedPackages = parseStringList(obj["packages"])
        val primaryPkg =
            parsedPackages.firstOrNull() ?: (obj["package"] as? String) ?: (obj["deb"] as? String) ?: ""
        val finalPackages = parsedPackages.ifEmpty {
            if (primaryPkg.isNotEmpty()) listOf(primaryPkg) else emptyList()
        }
        val name = (obj["name"] as? String) ?: (obj["title"] as? String) ?: ""
        val summary = (obj["summary"] as? String) ?: (obj["description"] as? String) ?: ""
        return CatalogApp(
            id = (obj["id"] as? String).orEmpty(),
            name = name,
            summary = summary,
            packageName = primaryPkg,
            version = (obj["version"] as? String).orEmpty(),
            exec = (obj["exec"] as? String).orEmpty(),
            packages = finalPackages,
            categories = parseStringList(obj["categories"]),
            quirkProfile = (obj["quirkProfile"] as? String).orEmpty(),
            architectures = parseArchitectures(obj["architectures"]),
            archOverrides = parseArchOverrides(obj["archOverrides"]),
        )
    }

    private fun parseStringList(raw: Any?): List<String> {
        val list = raw as? List<*> ?: return emptyList()
        return list.mapNotNull { (it as? String)?.trim()?.takeIf { s -> s.isNotEmpty() } }
    }

    private fun parseArchitectures(raw: Any?): Set<HostArchitecture> {
        val parsed = parseStringList(raw).mapNotNull { HostArchitecture.parse(it) }.toSet()
        return parsed.ifEmpty { setOf(HostArchitecture.ARM64, HostArchitecture.X86_64) }
    }

    private fun parseArchOverrides(raw: Any?): Map<HostArchitecture, ArchPackageSpec> {
        val obj = raw as? Map<*, *> ?: return emptyMap()
        val map = LinkedHashMap<HostArchitecture, ArchPackageSpec>()
        for ((k, v) in obj) {
            val arch = (k as? String)?.let { HostArchitecture.parse(it) }
            val entry = v as? Map<*, *>
            if (arch != null && entry != null) {
                val packages = parseStringList(entry["packages"]).takeIf { it.isNotEmpty() }
                val exec = (entry["exec"] as? String)?.takeIf { it.isNotBlank() }
                val debUrl = (entry["debUrl"] as? String)?.takeIf { it.isNotBlank() }
                map[arch] = ArchPackageSpec(packages = packages, exec = exec, debUrl = debUrl)
            }
        }
        return map
    }
}
