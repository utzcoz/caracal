package dev.caracal.app

import java.io.IOException
import java.net.URI
import java.util.Locale

internal data class AptPackageResolution(
    val downloadUrl: String,
    val sha256: String?,
)

internal object AptPackagesResolver {
    const val APT_FRAGMENT_PREFIX = "apt:"
    const val MAX_APT_INDEX_BYTES = 8 * 1024 * 1024
    private val SHA256_REGEX = Regex("^[0-9a-fA-F]{64}$")

    fun extractDownload(
        indexText: String,
        indexUrl: String,
        packageName: String,
    ): AptPackageResolution? {
        val targetPkg = packageName.trim()
        if (targetPkg.isEmpty()) return null
        val repoRoot = resolveRepoRoot(indexUrl)
        var bestVersion = ""
        var bestFilename = ""
        var bestSha256: String? = null
        for (stanza in parseStanzas(indexText)) {
            val pkg = stanza["Package"]?.trim().orEmpty()
            val version = stanza["Version"]?.trim().orEmpty()
            val filename = stanza["Filename"]?.trim().orEmpty()
            val matches = pkg == targetPkg && version.isNotEmpty() && filename.isNotEmpty()
            if (matches && (bestFilename.isEmpty() || compareDebianVersions(version, bestVersion) > 0)) {
                bestVersion = version
                bestFilename = filename
                bestSha256 =
                    stanza["SHA256"]?.trim()?.lowercase(Locale.ROOT)?.takeIf { SHA256_REGEX.matches(it) }
            }
        }
        val resolved =
            if (bestFilename.isNotEmpty()) {
                runCatching { URI(repoRoot).resolve(bestFilename).toString() }.getOrNull()
            } else {
                null
            }
        return validateAptHttpsUrl(resolved)?.let { AptPackageResolution(it, bestSha256) }
    }

    fun resolveOrThrow(indexText: String, requestUrl: String, pkgName: String): AptPackageResolution =
        extractDownload(indexText, requestUrl, pkgName)
            ?: throw IOException("Package '$pkgName' not found in APT index $requestUrl")

    fun compareDebianVersions(a: String, b: String): Int = DebianVersionComparator.compare(a, b)

    private fun resolveRepoRoot(indexUrl: String): String {
        val distsIdx = indexUrl.indexOf("/dists/")
        return if (distsIdx >= 0) {
            indexUrl.substring(0, distsIdx + 1)
        } else {
            val slashIdx = indexUrl.lastIndexOf('/')
            if (slashIdx >= 0) indexUrl.substring(0, slashIdx + 1) else indexUrl
        }
    }

    private fun parseStanzas(indexText: String): List<Map<String, String>> {
        val stanzas = ArrayList<Map<String, String>>()
        var current = LinkedHashMap<String, String>()
        for (line in indexText.lineSequence()) {
            if (line.isBlank()) {
                if (current.isNotEmpty()) {
                    stanzas.add(current)
                    current = LinkedHashMap()
                }
            } else if (!line[0].isWhitespace()) {
                val colonIdx = line.indexOf(':')
                if (colonIdx > 0) {
                    current[line.substring(0, colonIdx).trim()] = line.substring(colonIdx + 1).trim()
                }
            }
        }
        if (current.isNotEmpty()) stanzas.add(current)
        return stanzas
    }

    private fun validateAptHttpsUrl(raw: String?): String? {
        val trimmed = raw?.trim().orEmpty()
        val uri = if (trimmed.isNotEmpty()) runCatching { URI(trimmed) }.getOrNull() else null
        val scheme = uri?.scheme?.lowercase(Locale.ROOT)
        return trimmed.takeIf { scheme == "https" && !uri.host.isNullOrBlank() }
    }
}
