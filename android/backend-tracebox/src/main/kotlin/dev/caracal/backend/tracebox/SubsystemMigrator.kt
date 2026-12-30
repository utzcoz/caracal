package dev.caracal.backend.tracebox

import android.content.Context
import android.system.Os
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.nio.file.Files
import java.nio.file.LinkOption
import java.nio.file.Paths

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

    fun migrateIfNeeded(
        context: Context,
        rootfsDir: File,
        apkVersionCode: Long,
        apkVersionName: String,
        onStep: (String) -> Unit = {},
    ): MigrationStatus {
        val schemaVersion = readSchemaVersion(rootfsDir)
        val recordedCode = RuntimeManifestIo.readApkVersionCode(rootfsDir)
        val runtimePresent = RootfsProvisioner.isGuestRuntimePresent(rootfsDir)
        return when {
            !File(rootfsDir, "etc/debian_version").isFile ->
                MigrationStatus(
                    migrated = false,
                    schemaVersion = 0,
                    apkVersionCode = apkVersionCode,
                    summary = "Rootfs not initialized",
                )
            schemaVersion >= CURRENT_SCHEMA_VERSION && recordedCode == apkVersionCode && runtimePresent ->
                MigrationStatus(
                    migrated = false,
                    schemaVersion = schemaVersion,
                    apkVersionCode = apkVersionCode,
                    summary = "Runtime up to date",
                )
            else ->
                performMigration(
                    MigrationRequest(
                        context = context,
                        rootfsDir = rootfsDir,
                        recordedCode = recordedCode,
                        schemaVersion = schemaVersion,
                        apkVersionCode = apkVersionCode,
                        apkVersionName = apkVersionName,
                        onStep = onStep,
                    ),
                )
        }
    }

    private data class MigrationRequest(
        val context: Context,
        val rootfsDir: File,
        val recordedCode: Long?,
        val schemaVersion: Int,
        val apkVersionCode: Long,
        val apkVersionName: String,
        val onStep: (String) -> Unit,
    )

    private fun performMigration(request: MigrationRequest): MigrationStatus {
        val backupDir = File(request.context.filesDir, "runtime-backup/${request.recordedCode ?: 0L}")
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
                    protoVersion = PROTO_VERSION,
                    schemaVersion = newSchema,
                )
            writeTextAtomic(File(request.rootfsDir, RuntimeManifestIo.MANIFEST_REL_PATH), manifestJson)
            MigrationStatus(
                migrated = true,
                schemaVersion = newSchema,
                apkVersionCode = request.apkVersionCode,
                summary = "Migrated runtime to ${request.apkVersionName} (${request.apkVersionCode})",
            )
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

    fun readApkVersionCode(rootfsDir: File): Long? {
        val file = File(rootfsDir, MANIFEST_REL_PATH)
        val text = if (file.isFile) runCatching { file.readText(Charsets.UTF_8) }.getOrNull() else null
        return text?.let(::parseApkVersionCode)
    }

    fun parseApkVersionCode(jsonText: String): Long? =
        APK_VERSION_CODE_REGEX.find(jsonText)?.groupValues?.getOrNull(1)?.toLongOrNull()

    fun formatManifestJson(
        apkVersionCode: Long,
        apkVersionName: String,
        arch: String,
        protoVersion: Int,
        schemaVersion: Int,
    ): String = buildString {
        appendLine("{")
        appendLine("""  "apkVersionCode": $apkVersionCode,""")
        appendLine("""  "apkVersionName": "${escapeJson(apkVersionName)}",""")
        appendLine("""  "arch": "${escapeJson(arch)}",""")
        appendLine("""  "protoVersion": $protoVersion,""")
        appendLine("""  "schemaVersion": $schemaVersion""")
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
