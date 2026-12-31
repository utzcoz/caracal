package dev.caracal.backend.tracebox

import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URI
import java.net.URL

private val CHINA_ROOTFS_PROXIES = listOf("https://gh-proxy.com/", "https://gh-proxy.org/")

enum class DebianMirrorPreset(
    val id: String,
    val aptUri: String,
    val securityUri: String,
    val rootfsProxyPrefixes: List<String>,
) {
    OFFICIAL(
        id = "official",
        aptUri = "http://deb.debian.org/debian",
        securityUri = "http://deb.debian.org/debian-security",
        rootfsProxyPrefixes = emptyList(),
    ),
    TUNA(
        id = "tuna",
        aptUri = "http://mirrors.tuna.tsinghua.edu.cn/debian",
        securityUri = "http://mirrors.tuna.tsinghua.edu.cn/debian-security",
        rootfsProxyPrefixes = CHINA_ROOTFS_PROXIES,
    ),
    USTC(
        id = "ustc",
        aptUri = "http://mirrors.ustc.edu.cn/debian",
        securityUri = "http://mirrors.ustc.edu.cn/debian-security",
        rootfsProxyPrefixes = CHINA_ROOTFS_PROXIES,
    ),
    ALIYUN(
        id = "aliyun",
        aptUri = "http://mirrors.aliyun.com/debian",
        securityUri = "http://mirrors.aliyun.com/debian-security",
        rootfsProxyPrefixes = CHINA_ROOTFS_PROXIES,
    ),
    BFSU(
        id = "bfsu",
        aptUri = "http://mirrors.bfsu.edu.cn/debian",
        securityUri = "http://mirrors.bfsu.edu.cn/debian-security",
        rootfsProxyPrefixes = CHINA_ROOTFS_PROXIES,
    ),
    TENCENT(
        id = "tencent",
        aptUri = "http://mirrors.cloud.tencent.com/debian",
        securityUri = "http://mirrors.cloud.tencent.com/debian-security",
        rootfsProxyPrefixes = CHINA_ROOTFS_PROXIES,
    ),
    NJU(
        id = "nju",
        aptUri = "http://mirrors.nju.edu.cn/debian",
        securityUri = "http://mirrors.nju.edu.cn/debian-security",
        rootfsProxyPrefixes = CHINA_ROOTFS_PROXIES,
    ),
    CUSTOM(
        id = "custom",
        aptUri = "",
        securityUri = "",
        rootfsProxyPrefixes = emptyList(),
    );

    companion object {
        fun fromId(raw: String?): DebianMirrorPreset = entries.firstOrNull { it.id == raw } ?: OFFICIAL
    }
}

data class DebianMirrorSelection(
    val preset: DebianMirrorPreset = DebianMirrorPreset.OFFICIAL,
    val customAptUri: String = "",
    val customSecurityUri: String = "",
    val customRootfsMirror: String = "",
) {
    companion object {
        val DEFAULT = DebianMirrorSelection()
    }
}

object DebianMirrorConfig {
    private const val SIGNED_BY_PATH = "/usr/share/keyrings/debian-archive-keyring.pgp"
    private const val APT_SOURCES_REL = "etc/apt/sources.list.d/debian.sources"
    private const val LEGACY_SOURCES_REL = "etc/apt/sources.list"
    private const val CA_CERTS_REL = "etc/ssl/certs/ca-certificates.crt"
    private const val APT_USER_AGENT = "Debian APT-HTTP/1.3 (2.9.30) non-interactive"
    private const val DEFAULT_PROBE_TIMEOUT_MS = 4_000
    private const val HTTP_OK_START = 200
    private const val HTTP_REDIRECT_END = 399
    private const val NANOS_PER_MS = 1_000_000L
    private val BUILT_IN_HTTPS_HOSTS =
        setOf(
            "deb.debian.org",
            "mirrors.tuna.tsinghua.edu.cn",
            "mirrors.ustc.edu.cn",
            "mirrors.aliyun.com",
            "mirrors.bfsu.edu.cn",
            "mirrors.cloud.tencent.com",
            "mirrors.nju.edu.cn",
        )

    fun upgradeBuiltInUriToHttps(raw: String): String {
        val trimmed = raw.trim()
        val parsed = runCatching { URI(trimmed) }.getOrNull()
        val host = parsed?.host?.lowercase()
        val upgrade = parsed?.scheme?.lowercase() == "http" && host != null && host in BUILT_IN_HTTPS_HOSTS
        return if (upgrade) "https://" + trimmed.removePrefix("http://").removePrefix("HTTP://") else trimmed
    }

    fun hasCaCertificates(rootfsDir: File): Boolean = File(rootfsDir, CA_CERTS_REL).isFile

    fun isValidHttpUrl(raw: String): Boolean {
        val trimmed = raw.trim()
        val hasBadChars =
            trimmed.isEmpty() ||
                trimmed.any { it.isWhitespace() || it.code < ' '.code || it.code == '\u007f'.code }
        return !hasBadChars &&
            runCatching {
                    val uri = URI(trimmed)
                    val scheme = uri.scheme?.lowercase()
                    (scheme == "http" || scheme == "https") && !uri.host.isNullOrBlank()
                }
                .getOrDefault(false)
    }

    fun normalizeUrl(raw: String): String = raw.trim().trimEnd('/')

    fun effectiveAptUri(selection: DebianMirrorSelection): String {
        val custom = selection.customAptUri.trim()
        return when {
            selection.preset == DebianMirrorPreset.CUSTOM && isValidHttpUrl(custom) -> normalizeUrl(custom)
            selection.preset == DebianMirrorPreset.CUSTOM -> DebianMirrorPreset.OFFICIAL.aptUri
            else -> selection.preset.aptUri
        }
    }

    fun effectiveSecurityUri(selection: DebianMirrorSelection): String {
        val customSec = selection.customSecurityUri.trim()
        return when {
            selection.preset == DebianMirrorPreset.CUSTOM && isValidHttpUrl(customSec) ->
                normalizeUrl(customSec)
            selection.preset == DebianMirrorPreset.CUSTOM -> {
                val apt = effectiveAptUri(selection)
                if (apt.endsWith("/debian")) {
                    "${apt.removeSuffix("/debian")}/debian-security"
                } else {
                    DebianMirrorPreset.OFFICIAL.securityUri
                }
            }
            else -> selection.preset.securityUri
        }
    }

    fun resolveRootfsUrls(artifact: RootfsArtifact, selection: DebianMirrorSelection): List<String> {
        val candidates = LinkedHashSet<String>()
        val customRootfs = selection.customRootfsMirror.trim()
        when {
            selection.preset == DebianMirrorPreset.CUSTOM && customRootfs.isNotEmpty() -> {
                if (isValidHttpUrl(customRootfs)) {
                    val normalized = normalizeUrl(customRootfs)
                    val resolved =
                        if (normalized.endsWith(".tar.gz")) {
                            normalized
                        } else {
                            "$normalized/${artifact.url}"
                        }
                    candidates.add(resolved)
                }
            }
            selection.preset.rootfsProxyPrefixes.isNotEmpty() -> {
                for (prefix in selection.preset.rootfsProxyPrefixes) {
                    val normalizedPrefix = prefix.trim().trimEnd('/')
                    if (normalizedPrefix.isNotEmpty()) {
                        candidates.add("$normalizedPrefix/${artifact.url}")
                    }
                }
            }
        }
        candidates.add(artifact.url)
        return candidates.toList()
    }

    fun formatDebianSources(
        selection: DebianMirrorSelection,
        useHttpsForBuiltIn: Boolean = false,
    ): String {
        val rawAptUri = effectiveAptUri(selection)
        val rawSecurityUri = effectiveSecurityUri(selection)
        val aptUri = if (useHttpsForBuiltIn) upgradeBuiltInUriToHttps(rawAptUri) else rawAptUri
        val securityUri = if (useHttpsForBuiltIn) upgradeBuiltInUriToHttps(rawSecurityUri) else rawSecurityUri
        return buildString {
            appendLine("Types: deb")
            appendLine("URIs: $aptUri")
            appendLine("Suites: trixie trixie-updates")
            appendLine("Components: main")
            appendLine("Signed-By: $SIGNED_BY_PATH")
            appendLine()
            appendLine("Types: deb")
            appendLine("URIs: $securityUri")
            appendLine("Suites: trixie-security")
            appendLine("Components: main")
            appendLine("Signed-By: $SIGNED_BY_PATH")
        }
    }

    fun applyAptSources(rootfsDir: File, selection: DebianMirrorSelection) {
        val sourcesFile = File(rootfsDir, APT_SOURCES_REL)
        val useHttps = hasCaCertificates(rootfsDir)
        SubsystemMigrator.writeTextAtomic(
            sourcesFile,
            formatDebianSources(selection, useHttpsForBuiltIn = useHttps),
        )
        val legacyFile = File(rootfsDir, LEGACY_SOURCES_REL)
        if (legacyFile.isFile && isDefaultOrCommentOnlySourcesList(legacyFile)) {
            SubsystemMigrator.writeTextAtomic(
                legacyFile,
                "# Managed by Caracal via /etc/apt/sources.list.d/debian.sources\n",
            )
        }
    }

    fun probeLatencyMs(aptUri: String, timeoutMs: Int = DEFAULT_PROBE_TIMEOUT_MS): Long? {
        if (!isValidHttpUrl(aptUri)) return null
        val normalized = upgradeBuiltInUriToHttps(normalizeUrl(aptUri))
        val url = "$normalized/dists/trixie/InRelease"
        val startNs = System.nanoTime()
        return try {
            val conn = URL(url).openConnection() as HttpURLConnection
            conn.requestMethod = "HEAD"
            conn.connectTimeout = timeoutMs
            conn.readTimeout = timeoutMs
            conn.instanceFollowRedirects = true
            conn.setRequestProperty("User-Agent", APT_USER_AGENT)
            try {
                val code = conn.responseCode
                if (code in HTTP_OK_START..HTTP_REDIRECT_END) {
                    ((System.nanoTime() - startNs) / NANOS_PER_MS).coerceAtLeast(1L)
                } else {
                    null
                }
            } finally {
                conn.disconnect()
            }
        } catch (_: IOException) {
            null
        } catch (_: SecurityException) {
            null
        }
    }

    private fun isDefaultOrCommentOnlySourcesList(file: File): Boolean {
        val lines = runCatching { file.readText(Charsets.UTF_8) }.getOrNull() ?: return false
        return lines.lineSequence().all { raw ->
            val trimmed = raw.trim()
            trimmed.isEmpty() ||
                trimmed.startsWith('#') ||
                trimmed.contains("deb.debian.org/debian") ||
                trimmed.contains("security.debian.org/debian-security")
        }
    }
}
