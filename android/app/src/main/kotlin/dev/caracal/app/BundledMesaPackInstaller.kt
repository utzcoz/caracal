package dev.caracal.app

import android.content.Context
import java.io.File
import java.io.InputStream
import java.util.Locale

internal data class BundledMesaMeta(
    val version: String,
    val sha256: String?,
)

/**
 * Inspects and installs optional MIT-only Mesa GPU packs bundled under `assets/mesa/<arch>/` for offline
 * first-run provisioning and APK upgrades.
 */
internal object BundledMesaPackInstaller {
    const val ASSET_DIR = "mesa"
    const val ARCHIVE_NAME = "mesa-pack.tgz"
    const val MANIFEST_NAME = "mesa-manifest.json"
    const val SOURCE_BUNDLED = "bundled"
    private val SHA256_REGEX = Regex("^[0-9a-fA-F]{64}$")

    fun archiveAssetPath(arch: HostArchitecture): String = "$ASSET_DIR/${arch.debianArch}/$ARCHIVE_NAME"

    fun manifestAssetPath(arch: HostArchitecture): String = "$ASSET_DIR/${arch.debianArch}/$MANIFEST_NAME"

    fun isBundled(context: Context, arch: HostArchitecture = HostArchitecture.detect()): Boolean =
        runCatching {
            context.assets.list("$ASSET_DIR/${arch.debianArch}")?.contains(ARCHIVE_NAME) == true
        }
        .getOrDefault(false)

    fun readBundledMeta(
        context: Context,
        arch: HostArchitecture = HostArchitecture.detect(),
    ): BundledMesaMeta? {
        if (!isBundled(context, arch)) return null
        val json = runCatching {
            context.assets.open(manifestAssetPath(arch)).use { it.readBytes().toString(Charsets.UTF_8) }
        }
            .getOrDefault("")
        val version = MesaPackManager.parseJsonStringField(json, "version").ifBlank { SOURCE_BUNDLED }
        val rawSha = MesaPackManager.parseJsonStringField(json, "sha256").trim()
        val sha256 = rawSha.takeIf { SHA256_REGEX.matches(it) }?.lowercase(Locale.ROOT)
        return BundledMesaMeta(version = version, sha256 = sha256)
    }

    fun inspectWithBundled(
        context: Context,
        rootfsDir: File,
        arch: HostArchitecture = HostArchitecture.detect(),
    ): MesaPackStatus {
        val meta = readBundledMeta(context, arch)
        return MesaPackManager.inspect(rootfsDir)
            .copy(
                bundledAvailable = meta != null,
                bundledVersion = meta?.version.orEmpty(),
            )
    }

    fun installFromApk(
        context: Context,
        rootfsDir: File,
        arch: HostArchitecture = HostArchitecture.detect(),
    ): Result<MesaPackStatus> = runCatching {
        val meta = readBundledMeta(context, arch) ?: error("No bundled Mesa pack for ${arch.debianArch}")
        context.assets.open(archiveAssetPath(arch)).use { stream ->
            MesaPackManager.installFromTarGz(
                    inputStream = stream,
                    rootfsDir = rootfsDir,
                    expectedSha256 = meta.sha256,
                    version = meta.version,
                    source = SOURCE_BUNDLED,
                )
                .getOrThrow()
                .copy(bundledAvailable = true, bundledVersion = meta.version)
        }
    }

    fun syncIfApplicable(
        context: Context,
        rootfsDir: File,
        arch: HostArchitecture = HostArchitecture.detect(),
    ): MesaPackStatus {
        val meta = readBundledMeta(context, arch)
        return syncFromStreams(rootfsDir, meta) { context.assets.open(archiveAssetPath(arch)) }
    }

    internal fun syncFromStreams(
        rootfsDir: File,
        meta: BundledMesaMeta?,
        openArchive: () -> InputStream,
    ): MesaPackStatus {
        val current = MesaPackManager.inspect(rootfsDir)
        if (meta == null) return current
        val withBundled = current.copy(bundledAvailable = true, bundledVersion = meta.version)
        val installedSha = readInstalledSha256(rootfsDir)
        val shouldInstall =
            File(rootfsDir, "etc/debian_version").isFile &&
                (!current.installed ||
                    (current.installedSource == SOURCE_BUNDLED &&
                        meta.sha256 != null &&
                        installedSha != meta.sha256))
        return if (!shouldInstall) {
            withBundled
        } else {
            runCatching {
                    openArchive().use { stream ->
                        MesaPackManager.installFromTarGz(
                                inputStream = stream,
                                rootfsDir = rootfsDir,
                                expectedSha256 = meta.sha256,
                                version = meta.version,
                                source = SOURCE_BUNDLED,
                            )
                            .getOrThrow()
                            .copy(bundledAvailable = true, bundledVersion = meta.version)
                    }
                }
                .getOrDefault(withBundled)
        }
    }

    private fun readInstalledSha256(rootfsDir: File): String {
        val manifestFile = File(rootfsDir, MesaPackManager.MESA_MANIFEST_REL)
        if (!manifestFile.isFile) return ""
        val text = runCatching { manifestFile.readText(Charsets.UTF_8) }.getOrDefault("")
        return MesaPackManager.parseJsonStringField(text, "sha256").lowercase(Locale.ROOT)
    }
}
