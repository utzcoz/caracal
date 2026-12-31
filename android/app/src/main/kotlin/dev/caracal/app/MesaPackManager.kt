package dev.caracal.app

import android.content.Context
import java.io.BufferedInputStream
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.nio.file.Files
import java.nio.file.Path
import java.security.DigestInputStream
import java.security.MessageDigest
import java.util.zip.GZIPInputStream

internal data class MesaPackStatus(
    val installed: Boolean,
    val version: String,
    val hasVirtioIcd: Boolean,
    val hasTurnipIcd: Boolean,
    val sizeBytes: Long,
    val bundledAvailable: Boolean = false,
    val bundledVersion: String = "",
    val installedSource: String = "",
)

internal enum class ActiveGpuDriver {
    TURNIP,
    VENUS,
    SOFTWARE,
}

internal object GpuDriverPolicy {
    const val KGSL_DEVICE_PATH = "/dev/kgsl-3d0"

    fun isTurnipAvailableInGpuSummary(gpuSummary: String): Boolean =
        gpuSummary.split(';').any { it.trim() == "turnip=available" }

    fun selectGpuDriver(
        rootfsDir: File,
        preference: GpuDriverPreference,
        turnipHardwareAvailable: Boolean,
        policyDisableTurnip: Boolean = false,
    ): ActiveGpuDriver {
        val hasTurnipIcd =
            File(rootfsDir, "${MesaPackManager.MESA_INSTALL_REL}/share/vulkan/icd.d/freedreno_icd.json")
                .isFile
        val hasVirtioIcd =
            File(rootfsDir, "${MesaPackManager.MESA_INSTALL_REL}/share/vulkan/icd.d/virtio_icd.json")
                .isFile || File(rootfsDir, "usr/share/vulkan/icd.d/virtio_icd.json").isFile
        val allowTurnip = !policyDisableTurnip && hasTurnipIcd
        val wantTurnip =
            preference == GpuDriverPreference.TURNIP ||
                (preference == GpuDriverPreference.AUTO && turnipHardwareAvailable)
        return when {
            allowTurnip && wantTurnip -> ActiveGpuDriver.TURNIP
            hasVirtioIcd -> ActiveGpuDriver.VENUS
            else -> ActiveGpuDriver.SOFTWARE
        }
    }

    fun shouldUseTurnip(
        rootfsDir: File,
        preference: GpuDriverPreference,
        gpuSummary: String,
        policyDisableTurnip: Boolean = false,
    ): Boolean =
        selectGpuDriver(
            rootfsDir = rootfsDir,
            preference = preference,
            turnipHardwareAvailable = isTurnipAvailableInGpuSummary(gpuSummary),
            policyDisableTurnip = policyDisableTurnip,
        ) == ActiveGpuDriver.TURNIP

    fun resolveUseTurnip(context: Context, rootfsDir: File, orgPolicy: EnterprisePolicy): Boolean =
        shouldUseTurnip(
            rootfsDir = rootfsDir,
            preference = BackendSelector.getGpuDriverPreference(context),
            gpuSummary = AppStoreManager.activeGpuSummary(),
            policyDisableTurnip = orgPolicy.disableTurnip,
        )

    fun resolveKgslBind(
        useTurnip: Boolean,
        kgslFile: File = File(KGSL_DEVICE_PATH),
    ): List<Pair<String, String>> =
        if (useTurnip && kgslFile.exists()) {
            listOf(KGSL_DEVICE_PATH to KGSL_DEVICE_PATH)
        } else {
            emptyList()
        }
}

/**
 * Manages optional prebuilt Mesa Zink/Venus + Turnip GPU packs installed under `/usr/local/lib/caracal/mesa`
 * without modifying Debian-managed `/usr/lib`.
 */
internal object MesaPackManager {
    const val MESA_INSTALL_REL = "usr/local/lib/caracal/mesa"
    const val MESA_MANIFEST_REL = "$MESA_INSTALL_REL/mesa-pack.json"
    private const val MESA_GUEST_PREFIX = "/usr/local/lib/caracal/mesa"
    private const val VIRTIO_ICD_REL = "share/vulkan/icd.d/virtio_icd.json"
    private const val TURNIP_ICD_REL = "share/vulkan/icd.d/freedreno_icd.json"
    private const val SYS_VIRTIO_ICD_REL = "usr/share/vulkan/icd.d/virtio_icd.json"
    private const val VENUS_PERF_FLAGS = "no_fence_feedback,no_event_feedback,no_query_feedback"

    fun inspect(rootfsDir: File): MesaPackStatus {
        val mesaDir = File(rootfsDir, MESA_INSTALL_REL)
        val hasVirtio = File(mesaDir, VIRTIO_ICD_REL).isFile || File(rootfsDir, SYS_VIRTIO_ICD_REL).isFile
        val hasTurnip = File(mesaDir, TURNIP_ICD_REL).isFile
        val installed = hasVirtio || hasTurnip
        val manifestFile = File(rootfsDir, MESA_MANIFEST_REL)
        val manifestText =
            if (manifestFile.isFile) {
                runCatching { manifestFile.readText(Charsets.UTF_8) }.getOrDefault("")
            } else {
                ""
            }
        val version = parseJsonStringField(manifestText, "version")
        val source = parseJsonStringField(manifestText, "source")
        val sizeBytes = if (mesaDir.isDirectory) directorySizeBytes(mesaDir) else 0L
        return MesaPackStatus(
            installed = installed,
            version = version,
            hasVirtioIcd = hasVirtio,
            hasTurnipIcd = hasTurnip,
            sizeBytes = sizeBytes,
            installedSource = source,
        )
    }

    fun hasHardwareVulkanIcd(rootfsDir: File, turnipEnabled: Boolean = false): Boolean {
        val mesaDir = File(rootfsDir, MESA_INSTALL_REL)
        val sysVirtio = File(rootfsDir, SYS_VIRTIO_ICD_REL).isFile
        val packVirtio = File(mesaDir, VIRTIO_ICD_REL).isFile
        val packTurnip = turnipEnabled && File(mesaDir, TURNIP_ICD_REL).isFile
        return sysVirtio || packVirtio || packTurnip
    }

    fun resolveMesaGpuEnv(
        rootfsDir: File,
        turnipEnabled: Boolean,
        venusSocketPresent: Boolean = false,
    ): Map<String, String> = buildMap {
        val mesaDir = File(rootfsDir, MESA_INSTALL_REL)
        val turnipIcd = File(mesaDir, TURNIP_ICD_REL)
        val virtioIcd = File(mesaDir, VIRTIO_ICD_REL)
        val useTurnip = turnipEnabled && turnipIcd.isFile
        val chosenIcd =
            when {
                useTurnip -> "$MESA_GUEST_PREFIX/$TURNIP_ICD_REL"
                virtioIcd.isFile -> "$MESA_GUEST_PREFIX/$VIRTIO_ICD_REL"
                else -> null
            }
        if (chosenIcd != null) {
            put("VK_ICD_FILENAMES", chosenIcd)
            put("LIBGL_DRIVERS_PATH", "$MESA_GUEST_PREFIX/lib/dri")
            put("__EGL_VENDOR_LIBRARY_DIRS", "$MESA_GUEST_PREFIX/share/glvnd/egl_vendor.d")
            put("GALLIUM_DRIVER", "zink")
            put("MESA_LOADER_DRIVER_OVERRIDE", "zink")
            put("CARACAL_MESA_LIB_DIR", "$MESA_GUEST_PREFIX/lib")
            if (!useTurnip && venusSocketPresent) {
                put("VN_DEBUG", "vtest")
                put("VN_PERF", VENUS_PERF_FLAGS)
                put("VTEST_SOCKET_NAME", "${AppStoreManager.GUEST_CAPS_DIR}/venus.sock")
            }
        } else if (File(rootfsDir, SYS_VIRTIO_ICD_REL).isFile && venusSocketPresent) {
            put("GALLIUM_DRIVER", "zink")
            put("MESA_LOADER_DRIVER_OVERRIDE", "zink")
            put("VN_DEBUG", "vtest")
            put("VN_PERF", VENUS_PERF_FLAGS)
            put("VTEST_SOCKET_NAME", "${AppStoreManager.GUEST_CAPS_DIR}/venus.sock")
        }
    }

    fun installFromTarGz(
        inputStream: InputStream,
        rootfsDir: File,
        expectedSha256: String? = null,
        version: String = "custom",
        source: String = "custom",
    ): Result<MesaPackStatus> = runCatching {
        val targetDir = File(rootfsDir, MESA_INSTALL_REL)
        val stagingDir = File(rootfsDir, "$MESA_INSTALL_REL.staging")
        stagingDir.deleteRecursively()
        if (!stagingDir.mkdirs()) {
            throw IOException("Cannot create Mesa staging directory")
        }
        var committed = false
        try {
            val md = MessageDigest.getInstance("SHA-256")
            val digestStream = DigestInputStream(BufferedInputStream(inputStream), md)
            extractTarGzSafely(digestStream, stagingDir)
            val actualSha = md.digest().joinToString("") { "%02x".format(it) }
            if (!expectedSha256.isNullOrBlank() && !actualSha.equals(expectedSha256.trim(), true)) {
                throw SecurityException("Mesa pack SHA-256 mismatch: $actualSha")
            }
            val safeVer = version.replace("\\", "\\\\").replace("\"", "\\\"")
            val safeSrc = source.replace("\\", "\\\\").replace("\"", "\\\"")
            val manifest =
                """{"version":"$safeVer","sha256":"$actualSha","source":"$safeSrc",""" +
                    """"installPrefix":"$MESA_GUEST_PREFIX"}"""
            File(stagingDir, "mesa-pack.json").writeText(manifest, Charsets.UTF_8)
            targetDir.deleteRecursively()
            if (!stagingDir.renameTo(targetDir)) {
                throw IOException("Failed to commit Mesa pack into ${targetDir.absolutePath}")
            }
            committed = true
        } finally {
            if (!committed) stagingDir.deleteRecursively()
        }
        inspect(rootfsDir)
    }

    fun remove(rootfsDir: File): Boolean {
        val targetDir = File(rootfsDir, MESA_INSTALL_REL)
        return !targetDir.exists() || targetDir.deleteRecursively()
    }

    private fun extractTarGzSafely(rawStream: InputStream, destRoot: File) {
        val canonicalRoot = destRoot.canonicalFile.toPath()
        GZIPInputStream(rawStream).use { gz ->
            var hdr = PosixTarIo.readNextHeader(gz)
            while (hdr != null) {
                val name = hdr.name.removePrefix("./")
                if (name.isEmpty()) {
                    PosixTarIo.skipPadded(gz, hdr.size)
                } else {
                    val outFile = validateConfinedPath(destRoot, canonicalRoot, name)
                    extractEntry(gz, hdr, outFile)
                }
                hdr = PosixTarIo.readNextHeader(gz)
            }
        }
    }

    private fun extractEntry(gz: InputStream, hdr: TarHeader, outFile: File) {
        when (hdr.typeFlag) {
            PosixTarIo.TYPE_DIR -> outFile.mkdirs()
            PosixTarIo.TYPE_LINK -> {
                if (hdr.linkName.startsWith("/") || ".." in hdr.linkName.split('/')) {
                    throw SecurityException("Unsafe symlink target in Mesa pack: ${hdr.linkName}")
                }
                outFile.parentFile?.mkdirs()
                if (outFile.exists() || Files.isSymbolicLink(outFile.toPath())) {
                    outFile.delete()
                }
                Files.createSymbolicLink(outFile.toPath(), File(hdr.linkName).toPath())
            }
            PosixTarIo.TYPE_FILE,
            '\u0000' -> {
                outFile.parentFile?.mkdirs()
                PosixTarIo.copyExactToFile(gz, hdr.size, outFile)
                PosixTarIo.skipPadding(gz, hdr.size)
                if ((hdr.mode and PosixTarIo.EXEC_OWNER_BIT) != 0) {
                    outFile.setExecutable(true, false)
                }
            }
            else -> PosixTarIo.skipPadded(gz, hdr.size)
        }
    }

    private fun validateConfinedPath(destRoot: File, canonicalRoot: Path, entry: String): File {
        if (entry.startsWith("/") || '\u0000' in entry || entry.split('/').any { it == ".." }) {
            throw SecurityException("Unsafe tar path in Mesa pack: $entry")
        }
        val candidate = File(destRoot, entry)
        val normalized = candidate.canonicalFile.toPath()
        if (!normalized.startsWith(canonicalRoot)) {
            throw SecurityException("Tar entry escapes Mesa staging root: $entry")
        }
        return candidate
    }

    private fun directorySizeBytes(root: File): Long =
        root.walkTopDown().filter { it.isFile }.sumOf { it.length() }

    internal fun parseJsonStringField(json: String, key: String): String =
        Regex(""""$key"\s*:\s*"([^"]*)"""").find(json)?.groupValues?.getOrNull(1).orEmpty()
}
