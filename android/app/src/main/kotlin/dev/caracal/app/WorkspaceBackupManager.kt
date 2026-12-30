package dev.caracal.app

import dev.caracal.backend.tracebox.RootfsSlotManager
import java.io.BufferedInputStream
import java.io.BufferedOutputStream
import java.io.File
import java.io.InputStream
import java.io.OutputStream
import java.nio.file.Files
import java.nio.file.Path
import java.time.Instant
import java.util.zip.GZIPInputStream
import java.util.zip.GZIPOutputStream

internal data class BackupManifest(
    val formatVersion: Int,
    val createdAt: String,
    val arch: String,
    val schemaVersion: Int,
    val catalogAppIds: List<String>,
)

internal data class BackupSummary(
    val fileCount: Int,
    val totalBytes: Long,
    val manifest: BackupManifest,
)

internal data class RestoreSummary(
    val restoredFiles: Int,
    val manifest: BackupManifest,
)

/**
 * Pure-Kotlin streaming `.tar.gz` backup and restore manager for `/home/caracal` plus installed catalog app
 * selections. Excludes disposable caches and strictly confines extraction paths.
 */
internal object WorkspaceBackupManager {
    const val MANIFEST_ENTRY = "caracal-workspace-manifest.json"
    const val FORMAT_VERSION = 1
    private const val MAX_MANIFEST_BYTES = 1024 * 1024
    private const val MAX_RESTORE_FILES = 200_000
    private val EXCLUDED_PREFIXES = listOf(".cache/", ".local/share/Trash/", ".wine/dosdevices/")

    fun isExcludedRelPath(relPath: String): Boolean {
        val normalized = relPath.removePrefix("./").removePrefix("/")
        return EXCLUDED_PREFIXES.any { prefix ->
            normalized == prefix.removeSuffix("/") || normalized.startsWith(prefix)
        }
    }

    fun encodeManifestJson(manifest: BackupManifest): String {
        val escape: (String) -> String = { it.replace("\\", "\\\\").replace("\"", "\\\"") }
        val appsJson = manifest.catalogAppIds.joinToString(",") { "\"${escape(it)}\"" }
        return buildString {
            append('{')
            append("\"formatVersion\":${manifest.formatVersion},")
            append("\"createdAt\":\"${escape(manifest.createdAt)}\",")
            append("\"arch\":\"${escape(manifest.arch)}\",")
            append("\"schemaVersion\":${manifest.schemaVersion},")
            append("\"catalogAppIds\":[$appsJson]")
            append('}')
        }
    }

    fun decodeManifestJson(json: String): BackupManifest {
        val formatVersion =
            Regex(""""formatVersion"\s*:\s*(\d+)""").find(json)?.groupValues?.get(1)?.toIntOrNull()
                ?: throw IllegalArgumentException("Missing formatVersion in backup manifest")
        if (formatVersion != FORMAT_VERSION) {
            throw IllegalArgumentException("Unsupported backup formatVersion: $formatVersion")
        }
        val createdAt = Regex(""""createdAt"\s*:\s*"([^"]*)"""").find(json)?.groupValues?.get(1).orEmpty()
        val arch = Regex(""""arch"\s*:\s*"([^"]*)"""").find(json)?.groupValues?.get(1).orEmpty()
        val schemaVersion =
            Regex(""""schemaVersion"\s*:\s*(\d+)""").find(json)?.groupValues?.get(1)?.toIntOrNull() ?: 0
        val appsBlock =
            Regex(""""catalogAppIds"\s*:\s*\[([^\]]*)\]""").find(json)?.groupValues?.get(1).orEmpty()
        val appIds = Regex(""""([^"]+)"""").findAll(appsBlock).map { it.groupValues[1] }.toList()
        return BackupManifest(
            formatVersion = formatVersion,
            createdAt = createdAt,
            arch = arch,
            schemaVersion = schemaVersion,
            catalogAppIds = appIds,
        )
    }

    fun exportBackup(
        rootfsDir: File,
        outputStream: OutputStream,
        arch: String,
        schemaVersion: Int,
        catalogAppIds: List<String>,
    ): BackupSummary {
        val manifest =
            BackupManifest(
                formatVersion = FORMAT_VERSION,
                createdAt = Instant.now().toString(),
                arch = arch,
                schemaVersion = schemaVersion,
                catalogAppIds = catalogAppIds.sorted(),
            )
        var fileCount = 0
        var totalBytes = 0L
        val homeDir = RootfsSlotManager.resolveUserHomeDirForRootfs(rootfsDir)
        GZIPOutputStream(BufferedOutputStream(outputStream)).use { gz ->
            val manifestBytes = encodeManifestJson(manifest).toByteArray(Charsets.UTF_8)
            PosixTarIo.writeEntry(
                gz,
                TarHeader(
                    MANIFEST_ENTRY,
                    manifestBytes.size.toLong(),
                    PosixTarIo.MODE_FILE,
                    PosixTarIo.TYPE_FILE,
                ),
            )
            gz.write(manifestBytes)
            PosixTarIo.writePadding(gz, manifestBytes.size.toLong())
            if (homeDir.isDirectory) {
                val (count, bytes) = writeHomeTree(gz, homeDir)
                fileCount = count
                totalBytes = bytes
            }
            PosixTarIo.writeEof(gz)
        }
        return BackupSummary(fileCount, totalBytes, manifest)
    }

    fun inspectBackup(inputStream: InputStream): BackupManifest {
        var manifest: BackupManifest? = null
        GZIPInputStream(BufferedInputStream(inputStream)).use { gz ->
            var count = 0
            var hdr = PosixTarIo.readNextHeader(gz)
            while (hdr != null) {
                if (++count > MAX_RESTORE_FILES) throw SecurityException("Backup has too many entries")
                validateBackupEntry(hdr.name, hdr.typeFlag, hdr.linkName)
                if (hdr.name == MANIFEST_ENTRY && hdr.size in 1..MAX_MANIFEST_BYTES) {
                    val bytes = PosixTarIo.readExact(gz, hdr.size.toInt())
                    PosixTarIo.skipPadding(gz, hdr.size)
                    manifest = decodeManifestJson(bytes.toString(Charsets.UTF_8))
                } else {
                    PosixTarIo.skipPadded(gz, hdr.size)
                }
                hdr = PosixTarIo.readNextHeader(gz)
            }
        }
        return manifest ?: throw IllegalArgumentException("Backup missing $MANIFEST_ENTRY")
    }

    fun restoreBackup(inputStream: InputStream, rootfsDir: File): RestoreSummary {
        val homeDir = RootfsSlotManager.resolveUserHomeDirForRootfs(rootfsDir).apply { mkdirs() }
        val canonicalHome = homeDir.canonicalFile.toPath()
        var manifest: BackupManifest? = null
        var restored = 0
        GZIPInputStream(BufferedInputStream(inputStream)).use { gz ->
            var count = 0
            var hdr = PosixTarIo.readNextHeader(gz)
            while (hdr != null) {
                if (++count > MAX_RESTORE_FILES) throw SecurityException("Backup has too many entries")
                validateBackupEntry(hdr.name, hdr.typeFlag, hdr.linkName)
                when {
                    hdr.name == MANIFEST_ENTRY && hdr.size in 1..MAX_MANIFEST_BYTES -> {
                        val bytes = PosixTarIo.readExact(gz, hdr.size.toInt())
                        PosixTarIo.skipPadding(gz, hdr.size)
                        manifest = decodeManifestJson(bytes.toString(Charsets.UTF_8))
                    }
                    hdr.name.startsWith("home/") -> {
                        val rel = hdr.name.removePrefix("home/").removeSuffix("/")
                        if (rel.isEmpty()) {
                            PosixTarIo.skipPadded(gz, hdr.size)
                        } else {
                            restored += extractHomeEntry(gz, homeDir, canonicalHome, rel, hdr)
                        }
                    }
                    else -> PosixTarIo.skipPadded(gz, hdr.size)
                }
                hdr = PosixTarIo.readNextHeader(gz)
            }
        }
        val finalManifest = manifest ?: throw IllegalArgumentException("Backup missing $MANIFEST_ENTRY")
        return RestoreSummary(restored, finalManifest)
    }

    private fun writeHomeTree(gz: OutputStream, homeDir: File): Pair<Int, Long> {
        var fileCount = 0
        var totalBytes = 0L
        val basePath = homeDir.toPath()
        homeDir
            .walkTopDown()
            .onEnter { dir ->
                val rel = basePath.relativize(dir.toPath()).toString().replace('\\', '/')
                rel.isEmpty() || !isExcludedRelPath("$rel/")
            }
            .forEach { file ->
                val rel = basePath.relativize(file.toPath()).toString().replace('\\', '/')
                if (rel.isEmpty() || isExcludedRelPath(rel)) return@forEach
                val entryName = "home/$rel"
                when {
                    Files.isSymbolicLink(file.toPath()) -> {
                        val target = Files.readSymbolicLink(file.toPath()).toString()
                        PosixTarIo.writeEntry(
                            gz,
                            TarHeader(entryName, 0L, PosixTarIo.MODE_LINK, PosixTarIo.TYPE_LINK, target),
                        )
                    }
                    file.isDirectory ->
                        PosixTarIo.writeEntry(
                            gz,
                            TarHeader("$entryName/", 0L, PosixTarIo.MODE_EXEC, PosixTarIo.TYPE_DIR),
                        )
                    file.isFile -> {
                        val len = file.length()
                        val mode = if (file.canExecute()) PosixTarIo.MODE_EXEC else PosixTarIo.MODE_FILE
                        PosixTarIo.writeEntry(gz, TarHeader(entryName, len, mode, PosixTarIo.TYPE_FILE))
                        file.inputStream().use { src -> src.copyTo(gz) }
                        PosixTarIo.writePadding(gz, len)
                        fileCount++
                        totalBytes += len
                    }
                }
            }
        return fileCount to totalBytes
    }

    private fun extractHomeEntry(
        gz: InputStream,
        homeDir: File,
        canonicalHome: Path,
        rel: String,
        hdr: TarHeader,
    ): Int {
        val target = File(homeDir, rel)
        if (!target.canonicalFile.toPath().startsWith(canonicalHome)) {
            throw SecurityException("Restore path escapes /home/caracal: $rel")
        }
        return when (hdr.typeFlag) {
            PosixTarIo.TYPE_DIR -> {
                target.mkdirs()
                0
            }
            PosixTarIo.TYPE_LINK -> {
                target.parentFile?.mkdirs()
                if (target.exists() || Files.isSymbolicLink(target.toPath())) target.delete()
                Files.createSymbolicLink(target.toPath(), File(hdr.linkName).toPath())
                1
            }
            PosixTarIo.TYPE_FILE,
            '\u0000' -> {
                target.parentFile?.mkdirs()
                PosixTarIo.copyExactToFile(gz, hdr.size, target)
                PosixTarIo.skipPadding(gz, hdr.size)
                if ((hdr.mode and PosixTarIo.EXEC_OWNER_BIT) != 0) {
                    target.setExecutable(true, false)
                }
                1
            }
            else -> {
                PosixTarIo.skipPadded(gz, hdr.size)
                0
            }
        }
    }

    private fun validateBackupEntry(name: String, typeFlag: Char, linkTarget: String) {
        val invalidName = name.isEmpty() || name.startsWith("/") || '\u0000' in name
        if (invalidName || name.split('/').any { it == ".." }) {
            throw SecurityException("Unsafe backup entry path: $name")
        }
        val unsafeLink = linkTarget.startsWith("/") || linkTarget.split('/').any { it == ".." }
        if (typeFlag == PosixTarIo.TYPE_LINK && unsafeLink) {
            throw SecurityException("Unsafe backup symlink target: $linkTarget")
        }
    }
}
