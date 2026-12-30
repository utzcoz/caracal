package dev.caracal.backend.tracebox

import android.content.Context
import android.content.res.AssetManager
import android.system.Os
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream
import java.io.RandomAccessFile
import java.nio.file.Files
import java.nio.file.LinkOption
import java.nio.file.Paths
import java.security.MessageDigest

/**
 * Manages versioned Caracal guest runtime overlays and structural rootfs migrations while keeping user data
 * and Debian APT state intact.
 */
object SubsystemMigrator {
    const val CURRENT_SCHEMA_VERSION = 18
    const val DEFAULT_USER = "caracal"
    const val DEFAULT_UID = 1000
    const val DEFAULT_HOME = "/home/caracal"
    private const val PROTO_VERSION = 1
    private val IN_PROCESS_LOCK = Any()

    data class CompositorVersionInfo(
        val component: String,
        val protoVersion: Int,
        val minProtoVersion: Int,
        val maxProtoVersion: Int,
        val abi: String,
    )

    data class MigrationStatus(
        val migrated: Boolean,
        val schemaVersion: Int,
        val apkVersionCode: Long,
        val summary: String,
    )

    fun readSchemaVersion(rootfsDir: File): Int {
        val versionFile = File(rootfsDir, "etc/caracal/schema-version")
        if (!versionFile.isFile) return 0
        return runCatching { versionFile.readText(Charsets.UTF_8).trim().toIntOrNull() }
            .getOrNull()
            ?.takeIf { it >= 0 } ?: 0
    }

    fun ensureStandardUserAndMigrateRoot(rootfsDir: File): Int = UserAccountMigrator.apply(rootfsDir)

    fun parseCompositorVersionJson(output: String): CompositorVersionInfo? =
        CompositorVersionParser.parse(output)

    fun computeBundledRuntimeDigest(context: Context): String = AssetDigestCollector.compute(context)

    fun needsMigration(
        schemaVersion: Int,
        recordedCode: Long?,
        apkVersionCode: Long,
        runtimePresent: Boolean,
        recordedDigest: String? = null,
        bundledDigest: String = "",
    ): Boolean {
        val digestStale = bundledDigest.isNotEmpty() && recordedDigest != bundledDigest
        return schemaVersion < CURRENT_SCHEMA_VERSION ||
            recordedCode != apkVersionCode ||
            !runtimePresent ||
            digestStale
    }

    fun migrateIfNeeded(
        context: Context,
        rootfsDir: File,
        apkVersionCode: Long,
        apkVersionName: String,
        expectedProtoVersion: Int = PROTO_VERSION,
        onBeforeMutate: () -> Unit = {},
        verifyPostMigration: (File) -> String? = { null },
        onStep: (String) -> Unit = {},
    ): MigrationStatus {
        if (!File(rootfsDir, "etc/debian_version").isFile) {
            return MigrationStatus(
                migrated = false,
                schemaVersion = 0,
                apkVersionCode = apkVersionCode,
                summary = "Rootfs not initialized",
            )
        }
        val bundledDigest = computeBundledRuntimeDigest(context)
        return withMigrationLock(context.filesDir) {
            val schemaVersion = readSchemaVersion(rootfsDir)
            val recordedCode = RuntimeManifestIo.readApkVersionCode(rootfsDir)
            val recordedDigest = RuntimeManifestIo.readRuntimeDigest(rootfsDir)
            val runtimePresent = RootfsProvisioner.isGuestRuntimePresent(rootfsDir)
            val required =
                needsMigration(
                    schemaVersion = schemaVersion,
                    recordedCode = recordedCode,
                    apkVersionCode = apkVersionCode,
                    runtimePresent = runtimePresent,
                    recordedDigest = recordedDigest,
                    bundledDigest = bundledDigest,
                )
            if (!required) {
                MigrationStatus(
                    migrated = false,
                    schemaVersion = schemaVersion,
                    apkVersionCode = apkVersionCode,
                    summary = "Runtime up to date",
                )
            } else {
                performMigration(
                    MigrationRequest(
                        context = context,
                        rootfsDir = rootfsDir,
                        recordedCode = recordedCode,
                        schemaVersion = schemaVersion,
                        apkVersionCode = apkVersionCode,
                        apkVersionName = apkVersionName,
                        expectedProtoVersion = expectedProtoVersion,
                        bundledDigest = bundledDigest,
                        onBeforeMutate = onBeforeMutate,
                        verifyPostMigration = verifyPostMigration,
                        onStep = onStep,
                    ),
                )
            }
        }
    }

    private fun <T> withMigrationLock(filesDir: File, block: () -> T): T =
        synchronized(IN_PROCESS_LOCK) {
            val lockFile = File(filesDir, "run/.migration.lock")
            lockFile.parentFile?.mkdirs()
            RandomAccessFile(lockFile, "rw").use { raf ->
                val lock = raf.channel.lock()
                try {
                    block()
                } finally {
                    runCatching { lock.release() }
                }
            }
        }

    private data class MigrationRequest(
        val context: Context,
        val rootfsDir: File,
        val recordedCode: Long?,
        val schemaVersion: Int,
        val apkVersionCode: Long,
        val apkVersionName: String,
        val expectedProtoVersion: Int,
        val bundledDigest: String,
        val onBeforeMutate: () -> Unit,
        val verifyPostMigration: (File) -> String?,
        val onStep: (String) -> Unit,
    )

    private fun performMigration(request: MigrationRequest): MigrationStatus {
        val backupDir = File(request.context.filesDir, "runtime-backup/${request.recordedCode ?: 0L}")
        request.onBeforeMutate()
        request.onStep("Backing up previous Caracal runtime...")
        RuntimeManifestIo.backupManagedFiles(request.rootfsDir, backupDir)
        return try {
            val defaultRootfs = File(request.context.filesDir, RootfsSlotManager.ROOTFS_LINK_NAME)
            if (request.rootfsDir.path == defaultRootfs.path) {
                request.onStep("Ensuring OS slot layout...")
                RootfsSlotManager.ensureSlotLayout(request.context.filesDir)
            }
            request.onStep("Applying Caracal guest runtime overlay...")
            RootfsProvisioner.applyGuestOverlay(request.context, request.rootfsDir)
            File(request.rootfsDir, "usr/local/lib/libcaracal_shim.so").takeIf { it.isFile }?.delete()
            ensureStandardUserAndMigrateRoot(request.rootfsDir)
            val newSchema = readSchemaVersion(request.rootfsDir)
            val manifestJson =
                RuntimeManifestIo.formatManifestJson(
                    apkVersionCode = request.apkVersionCode,
                    apkVersionName = request.apkVersionName,
                    arch = RootfsProvisioner.hostDebianArch(),
                    protoVersion = request.expectedProtoVersion,
                    schemaVersion = newSchema,
                    runtimeDigest = request.bundledDigest,
                )
            writeTextAtomic(File(request.rootfsDir, RuntimeManifestIo.MANIFEST_REL_PATH), manifestJson)
            val verifyError = request.verifyPostMigration(request.rootfsDir)
            if (verifyError != null) {
                rollback(
                    request.rootfsDir,
                    backupDir,
                    request.schemaVersion,
                    request.recordedCode,
                    verifyError,
                )
            } else {
                MigrationStatus(
                    migrated = true,
                    schemaVersion = newSchema,
                    apkVersionCode = request.apkVersionCode,
                    summary = "Migrated runtime to ${request.apkVersionName} (${request.apkVersionCode})",
                )
            }
        } catch (e: IOException) {
            rollback(request.rootfsDir, backupDir, request.schemaVersion, request.recordedCode, e.message)
        } catch (e: SecurityException) {
            rollback(request.rootfsDir, backupDir, request.schemaVersion, request.recordedCode, e.message)
        } catch (e: IllegalStateException) {
            rollback(request.rootfsDir, backupDir, request.schemaVersion, request.recordedCode, e.message)
        }
    }

    private fun rollback(
        rootfsDir: File,
        backupDir: File,
        previousSchema: Int,
        previousCode: Long?,
        reason: String?,
    ): MigrationStatus {
        runCatching { RuntimeManifestIo.restoreBackup(backupDir, rootfsDir) }
        return MigrationStatus(
            migrated = false,
            schemaVersion = previousSchema,
            apkVersionCode = previousCode ?: 0L,
            summary = "Migration failed and rolled back: ${reason ?: "unknown error"}",
        )
    }

    internal fun writeTextAtomic(dest: File, content: String) {
        dest.parentFile?.mkdirs()
        val tmp = File(dest.parentFile, "${dest.name}.caracal-tmp")
        FileOutputStream(tmp).use { out ->
            out.write(content.toByteArray(Charsets.UTF_8))
            runCatching { out.fd.sync() }
        }
        if (!tmp.renameTo(dest)) {
            runCatching { Os.rename(tmp.absolutePath, dest.absolutePath) }
                .onFailure { err ->
                    tmp.delete()
                    throw IOException(
                        "Failed to rename ${tmp.absolutePath} to ${dest.absolutePath}",
                        err,
                    )
                }
        }
    }
}

private object UserAccountMigrator {
    private const val PASSWD_ENTRY =
        "${SubsystemMigrator.DEFAULT_USER}:x:${SubsystemMigrator.DEFAULT_UID}:" +
            "${SubsystemMigrator.DEFAULT_UID}:Caracal User:${SubsystemMigrator.DEFAULT_HOME}:/bin/bash"
    private const val SHADOW_ENTRY = "${SubsystemMigrator.DEFAULT_USER}:!:19800:0:99999:7:::"
    private const val GROUP_SELF_ENTRY =
        "${SubsystemMigrator.DEFAULT_USER}:x:${SubsystemMigrator.DEFAULT_UID}:"
    private const val GROUP_FIELD_COUNT = 4
    private const val GROUP_MEMBERS_INDEX = 3
    private const val XDG_COMPAT_TARGET = "user/${SubsystemMigrator.DEFAULT_UID}"

    private val SUPPLEMENTARY_GROUPS =
        listOf("sudo" to 27, "audio" to 29, "video" to 44, "plugdev" to 46, "render" to 992)

    private val HOME_SUBDIRS =
        listOf(".config", ".local/share", ".cache", ".local/state", "Desktop", "Documents", "Downloads")

    fun apply(rootfsDir: File): Int {
        ensurePasswd(File(rootfsDir, "etc/passwd"))
        ensureGroups(File(rootfsDir, "etc/group"))
        ensureShadow(File(rootfsDir, "etc/shadow"))
        ensureDirectoriesAndXdgLink(rootfsDir)
        ensureUserKdeGlobals(rootfsDir)
        val movedCount = RootHomeContentMigrator.migrateRootEntries(rootfsDir)
        RootHomeContentMigrator.rewriteLegacyRootPaths(rootfsDir)
        SubsystemMigrator.writeTextAtomic(
            File(rootfsDir, "etc/caracal/schema-version"),
            "${SubsystemMigrator.CURRENT_SCHEMA_VERSION}\n",
        )
        return movedCount
    }

    private fun ensurePasswd(passwdFile: File) {
        val lines = readLinesOrEmpty(passwdFile)
        val exists = lines.any { line ->
            val parts = line.split(':')
            parts.size > 2 &&
                (parts[0] == SubsystemMigrator.DEFAULT_USER ||
                    parts[2] == SubsystemMigrator.DEFAULT_UID.toString())
        }
        if (!exists) {
            SubsystemMigrator.writeTextAtomic(passwdFile, (lines + PASSWD_ENTRY).joinToString("\n") + "\n")
        }
    }

    private fun ensureGroups(groupFile: File) {
        val lines = readLinesOrEmpty(groupFile).toMutableList()
        var changed = false
        val hasUserGroup = lines.any { line ->
            val parts = line.split(':')
            parts.size > 2 &&
                (parts[0] == SubsystemMigrator.DEFAULT_USER ||
                    parts[2] == SubsystemMigrator.DEFAULT_UID.toString())
        }
        if (!hasUserGroup) {
            lines.add(GROUP_SELF_ENTRY)
            changed = true
        }
        for ((groupName, gid) in SUPPLEMENTARY_GROUPS) {
            if (addMemberToGroup(lines, groupName, gid)) changed = true
        }
        if (changed) {
            SubsystemMigrator.writeTextAtomic(groupFile, lines.joinToString("\n") + "\n")
        }
    }

    private fun addMemberToGroup(lines: MutableList<String>, groupName: String, gid: Int): Boolean {
        val user = SubsystemMigrator.DEFAULT_USER
        val idx = lines.indexOfFirst { it.startsWith("$groupName:") }
        var added = false
        if (idx < 0) {
            lines.add("$groupName:x:$gid:$user")
            added = true
        } else {
            val parts = lines[idx].split(':').toMutableList()
            while (parts.size < GROUP_FIELD_COUNT) parts.add("")
            val members = parts[GROUP_MEMBERS_INDEX].split(',').filter { it.isNotEmpty() }.toMutableList()
            if (user !in members) {
                members.add(user)
                parts[GROUP_MEMBERS_INDEX] = members.joinToString(",")
                lines[idx] = parts.joinToString(":")
                added = true
            }
        }
        return added
    }

    private fun ensureShadow(shadowFile: File) {
        val lines = readLinesOrEmpty(shadowFile)
        val exists = lines.any { it.startsWith("${SubsystemMigrator.DEFAULT_USER}:") }
        if (!exists) {
            SubsystemMigrator.writeTextAtomic(shadowFile, (lines + SHADOW_ENTRY).joinToString("\n") + "\n")
        }
    }

    private fun ensureDirectoriesAndXdgLink(rootfsDir: File) {
        val mountPoint = File(rootfsDir, "home/${SubsystemMigrator.DEFAULT_USER}").apply { mkdirs() }
        val homeDir = RootfsSlotManager.resolveUserHomeDirForRootfs(rootfsDir).apply { mkdirs() }
        for (sub in HOME_SUBDIRS) {
            File(homeDir, sub).mkdirs()
        }
        if (mountPoint.path != homeDir.path) {
            mountPoint.mkdirs()
        }
        File(rootfsDir, "run/user/${SubsystemMigrator.DEFAULT_UID}/pulse").mkdirs()
        ensureXdgSymlink(File(rootfsDir, "run/xdg"))
    }

    private fun ensureUserKdeGlobals(rootfsDir: File) {
        val sysKde = File(rootfsDir, "etc/xdg/kdeglobals")
        if (!sysKde.isFile) return
        val userKde = File(RootfsSlotManager.resolveUserHomeDirForRootfs(rootfsDir), ".config/kdeglobals")
        val hasColors =
            userKde.isFile &&
                runCatching { userKde.readText(Charsets.UTF_8).contains("[Colors:Window]") }
                    .getOrDefault(false)
        if (!hasColors) {
            SubsystemMigrator.writeTextAtomic(userKde, sysKde.readText(Charsets.UTF_8))
        }
    }

    private fun ensureXdgSymlink(linkFile: File) {
        linkFile.parentFile?.mkdirs()
        val linkPath = linkFile.toPath()
        if (Files.isSymbolicLink(linkPath)) {
            val current = runCatching { Files.readSymbolicLink(linkPath).toString() }.getOrNull()
            if (current == XDG_COMPAT_TARGET) return
            Files.deleteIfExists(linkPath)
        } else if (linkFile.exists()) {
            val isEmptyDir = linkFile.isDirectory && linkFile.listFiles().isNullOrEmpty()
            if (!isEmptyDir) return
            linkFile.delete()
        }
        runCatching { Files.createSymbolicLink(linkPath, Paths.get(XDG_COMPAT_TARGET)) }
            .onFailure { runCatching { Os.symlink(XDG_COMPAT_TARGET, linkFile.absolutePath) } }
    }

    private fun readLinesOrEmpty(file: File): List<String> {
        if (!file.isFile) return emptyList()
        return runCatching { file.readText(Charsets.UTF_8) }
            .getOrDefault("")
            .lineSequence()
            .filter { it.isNotEmpty() }
            .toList()
    }
}

private object RootHomeContentMigrator {
    private const val README_MOVED_NAME = "README_MOVED.txt"
    private const val MIGRATED_SUBDIR = "Migrated-From-Root"
    private val ROOT_SKIP_ENTRIES = setOf(".bashrc", ".profile", ".cache", README_MOVED_NAME)
    private val REWRITE_CONFIG_PATHS =
        listOf("home/caracal/.config/gtk-3.0/bookmarks", "home/caracal/.config/user-dirs.dirs")

    fun migrateRootEntries(rootfsDir: File): Int {
        val rootDir = File(rootfsDir, "root")
        if (!rootDir.isDirectory) return 0
        val homeDir = RootfsSlotManager.resolveUserHomeDirForRootfs(rootfsDir).apply { mkdirs() }
        var moved = 0
        for (entry in rootDir.listFiles().orEmpty()) {
            if (entry.name in ROOT_SKIP_ENTRIES) continue
            moved += moveEntry(entry, entry.name, homeDir)
        }
        if (moved > 0) {
            val readme = buildString {
                appendLine("Your files have been migrated to ${SubsystemMigrator.DEFAULT_HOME}.")
                appendLine(
                    "Any filename collisions were placed in " +
                        "${SubsystemMigrator.DEFAULT_HOME}/$MIGRATED_SUBDIR.",
                )
            }
            SubsystemMigrator.writeTextAtomic(File(rootDir, README_MOVED_NAME), readme)
        }
        return moved
    }

    fun rewriteLegacyRootPaths(rootfsDir: File) {
        val homeDir = RootfsSlotManager.resolveUserHomeDirForRootfs(rootfsDir)
        for (rel in REWRITE_CONFIG_PATHS) {
            val file = File(homeDir, rel.removePrefix("home/caracal/"))
            val text = if (file.isFile) runCatching { file.readText(Charsets.UTF_8) }.getOrNull() else null
            if (text != null) {
                val updated = text.replace("/root/", "${SubsystemMigrator.DEFAULT_HOME}/")
                if (updated != text) {
                    SubsystemMigrator.writeTextAtomic(file, updated)
                }
            }
        }
    }

    private fun moveEntry(entry: File, relPath: String, homeDir: File): Int {
        val directTarget = File(homeDir, relPath)
        val targetPath = directTarget.toPath()
        val bothRealDirs =
            entry.isDirectory &&
                !Files.isSymbolicLink(entry.toPath()) &&
                directTarget.isDirectory &&
                !Files.isSymbolicLink(targetPath)
        return if (bothRealDirs) {
            val moved = entry.listFiles().orEmpty().sumOf { moveEntry(it, "$relPath/${it.name}", homeDir) }
            if (entry.listFiles().isNullOrEmpty()) entry.delete()
            moved
        } else {
            val destination =
                if (Files.exists(targetPath, LinkOption.NOFOLLOW_LINKS)) {
                    File(homeDir, "$MIGRATED_SUBDIR/$relPath")
                } else {
                    directTarget
                }
            if (Files.exists(destination.toPath(), LinkOption.NOFOLLOW_LINKS)) {
                0
            } else if (moveSingle(entry, destination)) {
                1
            } else {
                0
            }
        }
    }

    private fun moveSingle(source: File, destination: File): Boolean {
        destination.parentFile?.mkdirs()
        if (source.renameTo(destination)) return true
        return runCatching {
                source.copyRecursively(destination, overwrite = false)
                source.deleteRecursively()
                true
            }
            .getOrDefault(false)
    }
}

internal object RuntimeManifestIo {
    const val MANIFEST_REL_PATH = "etc/caracal/runtime-manifest.json"
    private val APK_VERSION_CODE_REGEX = Regex(""""apkVersionCode"\s*:\s*(-?\d+)""")
    private val RUNTIME_DIGEST_REGEX = Regex(""""runtimeDigest"\s*:\s*"([^"]*)"""")

    fun readApkVersionCode(rootfsDir: File): Long? {
        val file = File(rootfsDir, MANIFEST_REL_PATH)
        val text = if (file.isFile) runCatching { file.readText(Charsets.UTF_8) }.getOrNull() else null
        return text?.let(::parseApkVersionCode)
    }

    fun parseApkVersionCode(jsonText: String): Long? =
        APK_VERSION_CODE_REGEX.find(jsonText)?.groupValues?.getOrNull(1)?.toLongOrNull()

    fun readRuntimeDigest(rootfsDir: File): String? {
        val file = File(rootfsDir, MANIFEST_REL_PATH)
        val text = if (file.isFile) runCatching { file.readText(Charsets.UTF_8) }.getOrNull() else null
        return text?.let(::parseRuntimeDigest)
    }

    fun parseRuntimeDigest(jsonText: String): String? =
        RUNTIME_DIGEST_REGEX.find(jsonText)?.groupValues?.getOrNull(1)?.takeIf { it.isNotEmpty() }

    fun formatManifestJson(
        apkVersionCode: Long,
        apkVersionName: String,
        arch: String,
        protoVersion: Int,
        schemaVersion: Int,
        runtimeDigest: String = "",
    ): String = buildString {
        appendLine("{")
        appendLine("""  "apkVersionCode": $apkVersionCode,""")
        appendLine("""  "apkVersionName": "${escapeJson(apkVersionName)}",""")
        appendLine("""  "arch": "${escapeJson(arch)}",""")
        appendLine("""  "protoVersion": $protoVersion,""")
        appendLine("""  "schemaVersion": $schemaVersion,""")
        appendLine("""  "runtimeDigest": "${escapeJson(runtimeDigest)}"""")
        appendLine("}")
    }

    fun backupManagedFiles(rootfsDir: File, backupDir: File) {
        if (backupDir.exists()) backupDir.deleteRecursively()
        for (rel in collectManagedRelativePaths(rootfsDir)) {
            val src = File(rootfsDir, rel)
            if (!src.isFile) continue
            val dst = File(backupDir, rel)
            dst.parentFile?.mkdirs()
            src.copyTo(dst, overwrite = true)
        }
    }

    fun restoreBackup(backupDir: File, rootfsDir: File) {
        if (!backupDir.isDirectory) return
        val base = backupDir.canonicalFile
        base
            .walkTopDown()
            .filter { it.isFile }
            .forEach { file ->
                val rel = file.canonicalFile.toRelativeString(base)
                val dest = File(rootfsDir, rel)
                dest.parentFile?.mkdirs()
                file.copyTo(dest, overwrite = true)
            }
    }

    private fun collectManagedRelativePaths(rootfsDir: File): List<String> {
        val paths = ArrayList<String>()
        val binDir = File(rootfsDir, "usr/local/bin")
        binDir
            .listFiles()
            .orEmpty()
            .filter { it.isFile && it.name.startsWith("caracal-") }
            .forEach { paths.add("usr/local/bin/${it.name}") }
        val aptConfDir = File(rootfsDir, "etc/apt/apt.conf.d")
        aptConfDir
            .listFiles()
            .orEmpty()
            .filter { it.isFile && it.name.startsWith("99caracal-") }
            .forEach { paths.add("etc/apt/apt.conf.d/${it.name}") }
        if (File(rootfsDir, MANIFEST_REL_PATH).isFile) paths.add(MANIFEST_REL_PATH)
        val schemaRel = "etc/caracal/schema-version"
        if (File(rootfsDir, schemaRel).isFile) paths.add(schemaRel)
        return paths
    }

    private fun escapeJson(value: String): String =
        buildString(value.length) {
            for (ch in value) {
                when (ch) {
                    '\\' -> append("\\\\")
                    '"' -> append("\\\"")
                    '\n' -> append("\\n")
                    '\r' -> append("\\r")
                    '\t' -> append("\\t")
                    else -> append(ch)
                }
            }
        }
}

private object CompositorVersionParser {
    private val COMPONENT_REGEX = Regex(""""component"\s*:\s*"([^"]+)"""")
    private val PROTO_REGEX = Regex(""""protoVersion"\s*:\s*(\d+)""")
    private val MIN_PROTO_REGEX = Regex(""""minProtoVersion"\s*:\s*(\d+)""")
    private val MAX_PROTO_REGEX = Regex(""""maxProtoVersion"\s*:\s*(\d+)""")
    private val ABI_REGEX = Regex(""""abi"\s*:\s*"([^"]+)"""")

    fun parse(output: String): SubsystemMigrator.CompositorVersionInfo? {
        val line =
            output
                .lineSequence()
                .map { it.trim() }
                .firstOrNull { it.startsWith('{') && it.endsWith('}') && it.contains("\"component\"") }
                ?: return null
        val component = COMPONENT_REGEX.find(line)?.groupValues?.getOrNull(1)
        val abi = ABI_REGEX.find(line)?.groupValues?.getOrNull(1)
        val proto = PROTO_REGEX.find(line)?.groupValues?.getOrNull(1)?.toIntOrNull()
        val minProto = MIN_PROTO_REGEX.find(line)?.groupValues?.getOrNull(1)?.toIntOrNull()
        val maxProto = MAX_PROTO_REGEX.find(line)?.groupValues?.getOrNull(1)?.toIntOrNull()
        val versions =
            if (proto != null && minProto != null && maxProto != null) {
                Triple(proto, minProto, maxProto)
            } else {
                null
            }
        return if (component != null && abi != null && versions != null) {
            SubsystemMigrator.CompositorVersionInfo(
                component = component,
                protoVersion = versions.first,
                minProtoVersion = versions.second,
                maxProtoVersion = versions.third,
                abi = abi,
            )
        } else {
            null
        }
    }
}

private object AssetDigestCollector {
    private const val HASH_BUF_BYTES = 16 * 1024

    fun compute(context: Context): String {
        val assets = runCatching { context.assets }.getOrNull() ?: return ""
        val paths = ArrayList<String>()
        val roots = listOf("guest-overlay", "guest-bins/${RootfsProvisioner.hostDebianArch()}")
        for (root in roots) {
            runCatching { collectRoot(assets, root, paths) }
        }
        return if (paths.isEmpty()) {
            ""
        } else {
            paths.sort()
            hashAssetPaths(assets, paths)
        }
    }

    private fun hashAssetPaths(assets: AssetManager, paths: List<String>): String {
        val digest = MessageDigest.getInstance("SHA-256")
        val buf = ByteArray(HASH_BUF_BYTES)
        var hashedCount = 0
        for (path in paths) {
            val hashed = runCatching {
                assets.open(path).use { input ->
                    digest.update(path.toByteArray(Charsets.UTF_8))
                    digest.update(0)
                    hashStream(digest, input, buf)
                    digest.update(0)
                }
                true
            }
                .getOrDefault(false)
            if (hashed) hashedCount++
        }
        return if (hashedCount > 0) {
            digest.digest().joinToString("") { "%02x".format(it) }
        } else {
            ""
        }
    }

    private fun hashStream(digest: MessageDigest, input: InputStream, buf: ByteArray) {
        while (true) {
            val n = input.read(buf)
            if (n <= 0) break
            digest.update(buf, 0, n)
        }
    }

    private fun collectRoot(assets: AssetManager, root: String, out: MutableList<String>) {
        for (child in assets.list(root).orEmpty()) {
            collectPaths(assets, "$root/$child", out)
        }
    }

    private fun collectPaths(assets: AssetManager, path: String, out: MutableList<String>) {
        val children = assets.list(path).orEmpty()
        if (children.isEmpty()) {
            out.add(path)
        } else {
            for (child in children) {
                collectPaths(assets, "$path/$child", out)
            }
        }
    }
}
