package dev.caracal.backend.tracebox

import android.content.Context
import android.os.Build
import android.system.Os
import java.io.BufferedInputStream
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.InputStream
import java.security.MessageDigest
import java.util.zip.GZIPInputStream

data class RootfsArtifact(
    val arch: String,
    val url: String,
    val sha256: String,
    val sizeBytes: Long,
)

/**
 * Pure-Kotlin streaming tar.gz rootfs extractor tailored for Android untrusted_app:
 * - Supports POSIX ustar, GNU longname ('L') / longlink ('K'), and PAX ('x') headers.
 * - Converts tar hardlinks (typeflag '1') to relative symlinks to avoid SELinux app_data_file link() EACCES
 *   denials.
 * - Skips device nodes ('3', '4', '6') and applies executable mode bits.
 * - Installs bundled assets/guest-overlay/ into the extracted rootfs.
 */
object RootfsProvisioner {
    private const val IO_BUF_BYTES = 64 * 1024
    private const val MODE_PERM_MASK = 0b111_111_111
    private const val MODE_OWNER_RW = 0b110_000_000

    val PINNED_DEBIAN13: Map<String, RootfsArtifact> =
        mapOf(
            "amd64" to
                RootfsArtifact(
                    arch = "amd64",
                    url =
                        "https://raw.githubusercontent.com/debuerreotype/docker-debian-artifacts/" +
                            "69faaf492e77aff83e4c7fc401017c9d25ecde24/trixie/slim/oci/blobs/rootfs.tar.gz",
                    sha256 = "6fc242d221a673263eabd14a9ad9584d3177c96e5cb504c891497338e2f912f5",
                    sizeBytes = 29_855_236L,
                ),
            "arm64" to
                RootfsArtifact(
                    arch = "arm64",
                    url =
                        "https://raw.githubusercontent.com/debuerreotype/docker-debian-artifacts/" +
                            "e36653f9967231373aeba7cff2102fd004ac4f4a/trixie/slim/oci/blobs/rootfs.tar.gz",
                    sha256 = "2b70e040f7d132c8d366ee0223462552686510fb372ea5a83822973c30f19e36",
                    sizeBytes = 30_213_496L,
                ),
        )

    fun hostDebianArch(): String {
        val abi = Build.SUPPORTED_ABIS.firstOrNull() ?: "x86_64"
        return if (abi == "arm64-v8a") "arm64" else "amd64"
    }

    fun sha256Hex(file: File): String {
        val md = MessageDigest.getInstance("SHA-256")
        val buf = ByteArray(IO_BUF_BYTES)
        FileInputStream(file).use { input ->
            while (true) {
                val n = input.read(buf)
                if (n <= 0) break
                md.update(buf, 0, n)
            }
        }
        return md.digest().joinToString("") { "%02x".format(it) }
    }

    fun downloadPinnedRootfs(
        destFile: File,
        arch: String = hostDebianArch(),
        mirrorSelection: DebianMirrorSelection = DebianMirrorSelection.DEFAULT,
        onProgress: (Long, Long) -> Unit = { _, _ -> },
    ): RootfsArtifact {
        val artifact = PINNED_DEBIAN13[arch] ?: error("Unsupported Debian architecture: $arch")
        val urls = DebianMirrorConfig.resolveRootfsUrls(artifact, mirrorSelection)
        downloadVerifiedFromUrls(
            urls = urls,
            expectedSha256 = artifact.sha256,
            expectedSizeBytes = artifact.sizeBytes,
            destFile = destFile,
            onProgress = onProgress,
        )
        return artifact
    }

    fun downloadFromSignedManifest(
        context: Context,
        destFile: File,
        arch: String = hostDebianArch(),
        mirrorSelection: DebianMirrorSelection = DebianMirrorSelection.DEFAULT,
        imageId: String = RootfsManifest.DEFAULT_BASE_IMAGE_ID,
        onProgress: (Long, Long) -> Unit = { _, _ -> },
    ): RootfsArtifact {
        RootfsStoragePreflight.ensureSpace(context, destFile.parentFile ?: destFile)
        val manifest = RootfsManifest.loadBundled(context)
        val (_, entry) = RootfsManifest.resolveBaseImageArtifact(manifest, arch, imageId)
        val expandedUrls = LinkedHashSet<String>()
        for (rawUrl in entry.urls) {
            val baseArtifact = RootfsArtifact(arch, rawUrl, entry.sha256, entry.sizeBytes)
            expandedUrls.addAll(DebianMirrorConfig.resolveRootfsUrls(baseArtifact, mirrorSelection))
        }
        downloadVerifiedFromUrls(
            urls = expandedUrls.toList(),
            expectedSha256 = entry.sha256,
            expectedSizeBytes = entry.sizeBytes,
            destFile = destFile,
            chunkSizeBytes = entry.chunkSizeBytes,
            chunkSha256 = entry.chunkSha256,
            onProgress = onProgress,
        )
        return RootfsArtifact(arch, entry.urls.first(), entry.sha256, entry.sizeBytes)
    }

    internal fun downloadVerifiedFromUrls(
        urls: List<String>,
        expectedSha256: String,
        expectedSizeBytes: Long,
        destFile: File,
        chunkSizeBytes: Long = ResumableChunkedDownloader.DEFAULT_CHUNK_SIZE_BYTES,
        chunkSha256: List<String> = emptyList(),
        onProgress: (Long, Long) -> Unit = { _, _ -> },
    ): String =
        ResumableChunkedDownloader.downloadVerified(
            spec =
                ChunkedDownloadSpec(
                    urls = urls,
                    expectedSha256 = expectedSha256,
                    expectedSizeBytes = expectedSizeBytes,
                    chunkSizeBytes = chunkSizeBytes,
                    chunkSha256 = chunkSha256,
                ),
            destFile = destFile,
            onProgress = onProgress,
        )

    data class ExtractStats(
        val files: Int,
        val dirs: Int,
        val symlinks: Int,
        val hardlinksConverted: Int,
        val skippedSpecial: Int,
    )

    private class MutableStats {
        var files = 0
        var dirs = 0
        var symlinks = 0
        var hardlinks = 0
        var skipped = 0

        fun freeze(): ExtractStats = ExtractStats(files, dirs, symlinks, hardlinks, skipped)
    }

    private data class PendingMeta(
        var gnuLongName: String? = null,
        var gnuLongLink: String? = null,
        var paxPath: String? = null,
        var paxLink: String? = null,
        var paxSize: Long? = null,
    ) {
        fun clear() {
            gnuLongName = null
            gnuLongLink = null
            paxPath = null
            paxLink = null
            paxSize = null
        }
    }

    fun extractTarGz(tarGzFile: File, rootfsDir: File): ExtractStats {
        if (rootfsDir.exists()) rootfsDir.deleteRecursively()
        rootfsDir.mkdirs()

        val rootCanonical = rootfsDir.canonicalFile
        val stats = MutableStats()
        val pending = PendingMeta()

        GZIPInputStream(BufferedInputStream(FileInputStream(tarGzFile), IO_BUF_BYTES)).use { tarIn ->
            val header = ByteArray(TarStreamUtils.BLOCK_SIZE)
            val copyBuf = ByteArray(IO_BUF_BYTES)
            while (
                TarStreamUtils.readFully(tarIn, header, TarStreamUtils.BLOCK_SIZE) ==
                    TarStreamUtils.BLOCK_SIZE
            ) {
                if (header.all { it == 0.toByte() }) break
                processTarEntry(tarIn, rootCanonical, header, copyBuf, pending, stats)
            }
        }

        for (dir in listOf("proc", "dev", "sys", "tmp", "run/caracal-host", "run/xdg/pulse")) {
            File(rootCanonical, dir).mkdirs()
        }
        return stats.freeze()
    }

    fun isGuestRuntimePresent(rootfsDir: File): Boolean =
        File(rootfsDir, "usr/local/bin/caracal-compositor").isFile

    fun applyGuestOverlay(context: Context, rootfsDir: File) {
        GuestOverlayInstaller.apply(context, rootfsDir)
        SubsystemMigrator.ensureStandardUserAndMigrateRoot(rootfsDir)
    }

    private fun processTarEntry(
        tarIn: InputStream,
        rootCanonical: File,
        header: ByteArray,
        copyBuf: ByteArray,
        pending: PendingMeta,
        stats: MutableStats,
    ) {
        val entry = TarHeaderParser.parseHeader(header, pending.paxSize)
        if (handleMetaEntry(tarIn, entry.typeFlag, entry.size, pending)) return

        val name = TarStreamUtils.sanitizeRelPath(pending.paxPath ?: pending.gnuLongName ?: entry.baseName)
        val linkTargetRaw = pending.paxLink ?: pending.gnuLongLink ?: entry.rawLink
        pending.clear()

        if (name.isEmpty() || (name.startsWith("dev/") && entry.typeFlag != '5')) {
            TarStreamUtils.skipEntry(tarIn, entry.size)
            if (name.startsWith("dev/")) stats.skipped++
            return
        }
        dispatchTarEntry(tarIn, File(rootCanonical, name), name, entry, linkTargetRaw, copyBuf, stats)
    }

    private fun dispatchTarEntry(
        tarIn: InputStream,
        outFile: File,
        name: String,
        entry: TarHeader,
        linkTargetRaw: String,
        copyBuf: ByteArray,
        stats: MutableStats,
    ) {
        when (entry.typeFlag) {
            '5' -> {
                outFile.mkdirs()
                stats.dirs++
            }
            '0',
            '\u0000' -> {
                TarStreamUtils.extractFile(tarIn, outFile, entry.size, copyBuf)
                runCatching {
                    Os.chmod(outFile.absolutePath, (entry.mode and MODE_PERM_MASK) or MODE_OWNER_RW)
                }
                stats.files++
            }
            '2' -> {
                GuestOverlayInstaller.replaceWithSymlink(outFile, linkTargetRaw)
                stats.symlinks++
            }
            '1' -> {
                // Convert hardlink to relative symlink so SELinux app_data_file permits it.
                val targetRel = TarStreamUtils.sanitizeRelPath(linkTargetRaw)
                GuestOverlayInstaller.replaceWithSymlink(
                    outFile,
                    TarStreamUtils.computeRelativePath(name, targetRel),
                )
                stats.hardlinks++
            }
            else -> {
                TarStreamUtils.skipEntry(tarIn, entry.size)
                stats.skipped++
            }
        }
    }

    private fun handleMetaEntry(
        tarIn: InputStream,
        typeFlag: Char,
        entrySize: Long,
        pending: PendingMeta,
    ): Boolean =
        when (typeFlag) {
            'L' -> {
                pending.gnuLongName = TarStreamUtils.readStringBytes(tarIn, entrySize).trimEnd('\u0000', '\n')
                TarStreamUtils.skipPadding(tarIn, entrySize)
                true
            }
            'K' -> {
                pending.gnuLongLink = TarStreamUtils.readStringBytes(tarIn, entrySize).trimEnd('\u0000', '\n')
                TarStreamUtils.skipPadding(tarIn, entrySize)
                true
            }
            'x' -> {
                val paxData = TarStreamUtils.readStringBytes(tarIn, entrySize)
                TarStreamUtils.skipPadding(tarIn, entrySize)
                TarStreamUtils.parsePaxRecords(paxData).forEach { (k, v) ->
                    when (k) {
                        "path" -> pending.paxPath = v
                        "linkpath" -> pending.paxLink = v
                        "size" -> pending.paxSize = v.toLongOrNull()
                    }
                }
                true
            }
            'g' -> {
                TarStreamUtils.skipEntry(tarIn, entrySize)
                true
            }
            else -> false
        }
}

private object GuestOverlayInstaller {
    private const val MODE_EXEC = 0b111_101_101
    private const val MODE_FILE = 0b110_100_100
    private const val S_IFMT = 0xF000
    private const val S_IFLNK = 0xA000

    fun apply(context: Context, rootfsDir: File) {
        copyTree(context, rootfsDir, "guest-overlay", "")
        copyTree(context, rootfsDir, "guest-bins/${RootfsProvisioner.hostDebianArch()}", "")
        val binDir = File(rootfsDir, "usr/local/bin")
        if (File(binDir, "caracal-apt").isFile) {
            for (tool in listOf("apt", "apt-get", "dpkg", "apt-cache")) {
                replaceWithSymlink(File(binDir, tool), "caracal-apt")
            }
        }
        if (File(binDir, "caracal-sudo").isFile) {
            replaceWithSymlink(File(binDir, "sudo"), "caracal-sudo")
        }
    }

    fun replaceWithSymlink(outFile: File, target: String) {
        outFile.parentFile?.mkdirs()
        if (outFile.exists() || isSymlink(outFile)) outFile.delete()
        Os.symlink(target, outFile.absolutePath)
    }

    private fun copyTree(context: Context, rootfsDir: File, assetPath: String, relOut: String) {
        val am = context.assets
        val entries = am.list(assetPath) ?: return
        if (entries.isEmpty()) {
            val dest = File(rootfsDir, relOut)
            dest.parentFile?.mkdirs()
            val tmp = File(dest.parentFile, "${dest.name}.caracal-tmp")
            am.open(assetPath).use { input ->
                FileOutputStream(tmp).use { output ->
                    input.copyTo(output)
                    runCatching { output.fd.sync() }
                }
            }
            val isExec =
                relOut.startsWith("usr/local/bin/") ||
                    relOut.startsWith("usr/local/libexec/") ||
                    relOut.startsWith("usr/sbin/") ||
                    (relOut.startsWith("usr/local/lib/") && relOut.endsWith(".so"))
            runCatching { Os.chmod(tmp.absolutePath, if (isExec) MODE_EXEC else MODE_FILE) }
            runCatching { Os.rename(tmp.absolutePath, dest.absolutePath) }
                .onFailure {
                    tmp.delete()
                    throw it
                }
            return
        }
        for (child in entries) {
            val nextRel = if (relOut.isEmpty()) child else "$relOut/$child"
            copyTree(context, rootfsDir, "$assetPath/$child", nextRel)
        }
    }

    private fun isSymlink(file: File): Boolean = runCatching {
        val st = Os.lstat(file.absolutePath)
        (st.st_mode and S_IFMT) == S_IFLNK
    }
        .getOrDefault(false)
}

internal data class TarHeader(
    val baseName: String,
    val mode: Int,
    val size: Long,
    val typeFlag: Char,
    val rawLink: String,
)

internal object TarHeaderParser {
    private const val NAME_OFF = 0
    private const val NAME_LEN = 100
    private const val MODE_OFF = 100
    private const val MODE_LEN = 8
    private const val SIZE_OFF = 124
    private const val SIZE_LEN = 12
    private const val TYPE_OFF = 156
    private const val LINK_OFF = 157
    private const val LINK_LEN = 100
    private const val PREFIX_OFF = 345
    private const val PREFIX_LEN = 155
    private const val BYTE_MASK = 0xFF
    private const val HIGH_BIT_MASK = 0x80
    private const val BITS_PER_BYTE = 8
    private const val OCTAL_SHIFT = 3

    fun parseHeader(header: ByteArray, paxSize: Long?): TarHeader {
        val rawName = readTarString(header, NAME_OFF, NAME_LEN)
        val prefix = readTarString(header, PREFIX_OFF, PREFIX_LEN)
        val baseName = if (prefix.isNotEmpty()) "$prefix/$rawName" else rawName
        return TarHeader(
            baseName = baseName,
            mode = parseOctal(header, MODE_OFF, MODE_LEN).toInt(),
            size = paxSize ?: parseSize(header, SIZE_OFF, SIZE_LEN),
            typeFlag = header[TYPE_OFF].toInt().toChar(),
            rawLink = readTarString(header, LINK_OFF, LINK_LEN),
        )
    }

    private fun readTarString(header: ByteArray, off: Int, len: Int): String {
        var end = off
        val max = off + len
        while (end < max && header[end] != 0.toByte()) end++
        return String(header, off, end - off, Charsets.UTF_8)
    }

    private fun parseOctal(header: ByteArray, off: Int, len: Int): Long {
        var v = 0L
        for (i in off until off + len) {
            val b = header[i].toInt() and BYTE_MASK
            if ((b == 0 || b == ' '.code) && v > 0L) break
            if (b in '0'.code..'7'.code) {
                v = (v shl OCTAL_SHIFT) or (b - '0'.code).toLong()
            }
        }
        return v
    }

    private fun parseSize(header: ByteArray, off: Int, len: Int): Long {
        val first = header[off].toInt() and BYTE_MASK
        if ((first and HIGH_BIT_MASK) != 0) {
            var v = 0L
            for (i in off + 1 until off + len) {
                v = (v shl BITS_PER_BYTE) or (header[i].toLong() and BYTE_MASK.toLong())
            }
            return v
        }
        return parseOctal(header, off, len)
    }
}

internal object TarStreamUtils {
    const val BLOCK_SIZE = 512
    private const val TRASH_BUF_BYTES = 8192

    fun extractFile(tarIn: InputStream, outFile: File, size: Long, copyBuf: ByteArray) {
        outFile.parentFile?.mkdirs()
        if (outFile.exists()) outFile.delete()
        FileOutputStream(outFile).use { fos ->
            var remaining = size
            while (remaining > 0) {
                val want = minOf(remaining, copyBuf.size.toLong()).toInt()
                val n = tarIn.read(copyBuf, 0, want)
                if (n <= 0) break
                fos.write(copyBuf, 0, n)
                remaining -= n
            }
        }
        skipPadding(tarIn, size)
    }

    fun sanitizeRelPath(raw: String): String {
        val out = ArrayList<String>()
        for (segment in raw.replace('\\', '/').split('/')) {
            when (segment) {
                "",
                "." -> Unit
                ".." -> if (out.isNotEmpty()) out.removeAt(out.size - 1)
                else -> out.add(segment)
            }
        }
        return out.joinToString("/")
    }

    fun computeRelativePath(fromFileRel: String, toFileRel: String): String {
        val fromParts = fromFileRel.split('/').dropLast(1)
        val toParts = toFileRel.split('/')
        var common = 0
        while (common < fromParts.size && common < toParts.size && fromParts[common] == toParts[common]) {
            common++
        }
        val ups = List(fromParts.size - common) { ".." }
        val downs = toParts.subList(common, toParts.size)
        return (ups + downs).joinToString("/").ifEmpty { "." }
    }

    fun readFully(input: InputStream, buf: ByteArray, len: Int): Int {
        var total = 0
        while (total < len) {
            val n = input.read(buf, total, len - total)
            if (n < 0) break
            total += n
        }
        return total
    }

    fun skipEntry(input: InputStream, size: Long) {
        skipFully(input, size)
        skipPadding(input, size)
    }

    fun skipPadding(input: InputStream, size: Long) {
        val rem = (BLOCK_SIZE.toLong() - (size % BLOCK_SIZE.toLong())) % BLOCK_SIZE.toLong()
        if (rem > 0) skipFully(input, rem)
    }

    fun readStringBytes(input: InputStream, size: Long): String {
        val buf = ByteArray(size.toInt())
        val n = readFully(input, buf, buf.size)
        return String(buf, 0, n, Charsets.UTF_8)
    }

    fun parsePaxRecords(data: String): List<Pair<String, String>> =
        data
            .lineSequence()
            .mapNotNull { line ->
                val sp = line.indexOf(' ')
                if (sp <= 0) {
                    null
                } else {
                    val kv = line.substring(sp + 1)
                    val eq = kv.indexOf('=')
                    if (eq <= 0) null else kv.substring(0, eq) to kv.substring(eq + 1)
                }
            }
            .toList()

    private fun skipFully(input: InputStream, bytes: Long) {
        var rem = bytes
        val trash = ByteArray(TRASH_BUF_BYTES)
        while (rem > 0) {
            val n = input.read(trash, 0, minOf(rem, trash.size.toLong()).toInt())
            if (n <= 0) break
            rem -= n
        }
    }
}
