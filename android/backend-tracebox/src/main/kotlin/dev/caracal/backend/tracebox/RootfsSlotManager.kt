package dev.caracal.backend.tracebox

import android.content.Context
import android.system.Os
import java.io.File
import java.io.IOException
import java.nio.file.Files
import java.nio.file.LinkOption
import java.nio.file.Paths

data class SlotInfo(
    val id: String,
    val debianVersion: String,
    val active: Boolean,
    val sizeBytes: Long,
)

data class RootfsSlotState(
    val activeSlot: String = "",
    val previousSlot: String? = null,
    val externalHomeEnabled: Boolean = false,
    val slots: List<SlotInfo> = emptyList(),
)

/**
 * Manages side-by-side OS rootfs slots under `files/rootfs-slots/<slotId>`, an atomic `files/rootfs` symlink
 * pointing to the active slot, and an externalized persistent `files/home/caracal` directory.
 */
object RootfsSlotManager {
    const val SLOTS_DIR_NAME = "rootfs-slots"
    const val ROOTFS_LINK_NAME = "rootfs"
    const val STATE_FILE_NAME = "rootfs-state.json"
    const val EXTERNAL_HOME_REL = "home/caracal"
    const val DEFAULT_SLOT_ID = "debian-13"
    private const val STAGING_SUFFIX = ".staging"
    private const val TEMP_LINK_NAME = ".rootfs.link.tmp"
    private val SLOT_ID_REGEX = Regex("^[a-z0-9][a-z0-9._-]{0,47}$")

    fun isValidSlotId(slotId: String): Boolean =
        SLOT_ID_REGEX.matches(slotId) && !slotId.endsWith(STAGING_SUFFIX)

    fun hasExternalHome(filesDir: File): Boolean = File(filesDir, EXTERNAL_HOME_REL).isDirectory

    fun resolveUserHomeDir(filesDir: File): File {
        val external = File(filesDir, EXTERNAL_HOME_REL)
        return if (external.isDirectory) external else File(filesDir, "$ROOTFS_LINK_NAME/home/caracal")
    }

    fun resolveUserHomeDirForRootfs(rootfsDir: File): File {
        val parent = rootfsDir.parentFile
        val external =
            if (rootfsDir.name == ROOTFS_LINK_NAME && parent != null) {
                File(parent, EXTERNAL_HOME_REL)
            } else {
                null
            }
        return if (external != null && external.isDirectory) {
            external
        } else {
            File(rootfsDir, "home/caracal")
        }
    }

    fun inspectState(filesDir: File, includeSizes: Boolean = false): RootfsSlotState {
        val persisted = SlotStateStore.read(File(filesDir, STATE_FILE_NAME))
        val linkTarget = SlotStateStore.readActiveLinkSlot(File(filesDir, ROOTFS_LINK_NAME))
        val activeSlot = linkTarget ?: persisted.activeSlot
        val slotsDir = File(filesDir, SLOTS_DIR_NAME)
        val slots =
            slotsDir
                .listFiles()
                .orEmpty()
                .filter { it.isDirectory && !it.name.endsWith(STAGING_SUFFIX) && isValidSlotId(it.name) }
                .sortedBy { it.name }
                .map { dir ->
                    SlotInfo(
                        id = dir.name,
                        debianVersion = SlotStateStore.readDebianVersion(dir),
                        active = dir.name == activeSlot,
                        sizeBytes = if (includeSizes) SlotStateStore.dirSizeBytes(dir) else 0L,
                    )
                }
        val prev =
            persisted.previousSlot?.takeIf { candidate ->
                candidate != activeSlot && slots.any { it.id == candidate }
            }
        return RootfsSlotState(
            activeSlot = activeSlot,
            previousSlot = prev,
            externalHomeEnabled = hasExternalHome(filesDir),
            slots = slots,
        )
    }

    fun ensureSlotLayout(filesDir: File): RootfsSlotState {
        val rootfsFile = File(filesDir, ROOTFS_LINK_NAME)
        val slotsDir = File(filesDir, SLOTS_DIR_NAME).apply { mkdirs() }
        val rootfsPath = rootfsFile.toPath()
        var activeSlot = SlotStateStore.readActiveLinkSlot(rootfsFile)

        if (!Files.isSymbolicLink(rootfsPath) && rootfsFile.isDirectory) {
            val slotId = SlotStateStore.deriveSlotId(rootfsFile)
            val targetDir = File(slotsDir, slotId)
            val destSlotId = if (targetDir.exists()) "$slotId-legacy" else slotId
            val destDir = File(slotsDir, destSlotId)
            SlotStateStore.movePath(rootfsFile, destDir)
            swapActiveLinkAtomic(filesDir, destSlotId)
            activeSlot = destSlotId
        }

        val resolvedSlot = activeSlot ?: inspectState(filesDir).activeSlot
        if (resolvedSlot.isNotBlank() && isValidSlotId(resolvedSlot)) {
            val activeDir = File(slotsDir, resolvedSlot)
            if (activeDir.isDirectory) {
                SlotStateStore.externalizeHomeIfNeeded(filesDir, activeDir)
            }
        }
        val current = inspectState(filesDir)
        val next =
            current.copy(
                activeSlot = resolvedSlot.ifBlank { current.activeSlot },
                externalHomeEnabled = hasExternalHome(filesDir),
            )
        SlotStateStore.write(File(filesDir, STATE_FILE_NAME), next)
        return inspectState(filesDir)
    }

    fun swapActiveLinkAtomic(filesDir: File, slotId: String) {
        require(isValidSlotId(slotId)) { "Invalid slot ID: $slotId" }
        val slotDir = File(filesDir, "$SLOTS_DIR_NAME/$slotId")
        require(File(slotDir, "etc/debian_version").isFile) { "Slot '$slotId' is not a valid rootfs" }
        val rootfsLink = File(filesDir, ROOTFS_LINK_NAME)
        val rootfsPath = rootfsLink.toPath()
        val isRealDir =
            Files.exists(rootfsPath, LinkOption.NOFOLLOW_LINKS) &&
                !Files.isSymbolicLink(rootfsPath) &&
                rootfsLink.isDirectory
        if (isRealDir && !rootfsLink.listFiles().isNullOrEmpty()) {
            throw IllegalStateException("Refusing to overwrite non-empty real directory ${rootfsLink.path}")
        }
        val tmpLink = File(filesDir, TEMP_LINK_NAME)
        Files.deleteIfExists(tmpLink.toPath())
        val relTarget = "$SLOTS_DIR_NAME/$slotId"
        SlotStateStore.createSymlink(tmpLink, relTarget)
        if (!Files.isSymbolicLink(rootfsPath) && rootfsLink.isDirectory) {
            rootfsLink.delete()
        }
        SlotStateStore.movePath(tmpLink, rootfsLink)
    }

    fun stageAndActivateSlot(
        context: Context,
        filesDir: File,
        slotId: String,
        tarGzFile: File,
        mirrorSelection: DebianMirrorSelection,
        apkVersionCode: Long,
        apkVersionName: String,
        onStep: (String) -> Unit = {},
    ): RootfsSlotState {
        require(isValidSlotId(slotId)) { "Invalid slot ID: $slotId" }
        RootfsStoragePreflight.ensureSpace(context, filesDir)
        val prior = inspectState(filesDir)
        val prevSlot = prior.activeSlot.takeIf { it.isNotBlank() && it != slotId }
        val slotsDir = File(filesDir, SLOTS_DIR_NAME).apply { mkdirs() }
        val stagingDir = File(slotsDir, "$slotId$STAGING_SUFFIX")
        if (stagingDir.exists()) stagingDir.deleteRecursively()
        try {
            onStep("extract")
            RootfsProvisioner.extractTarGz(tarGzFile, stagingDir)
            onStep("overlay")
            RootfsProvisioner.applyGuestOverlay(context, stagingDir)
            DebianMirrorConfig.applyAptSources(stagingDir, mirrorSelection)
            SlotStateStore.externalizeHomeIfNeeded(filesDir, stagingDir)
            onStep("migrate")
            SubsystemMigrator.migrateIfNeeded(context, stagingDir, apkVersionCode, apkVersionName)
            val finalDir = File(slotsDir, slotId)
            val replaceSameActive = prior.activeSlot == slotId && finalDir.exists()
            val backupDir = if (replaceSameActive) File(slotsDir, "$slotId.prev-replace") else null
            if (backupDir != null) {
                if (backupDir.exists()) backupDir.deleteRecursively()
                SlotStateStore.movePath(finalDir, backupDir)
            } else if (finalDir.exists()) {
                finalDir.deleteRecursively()
            }
            try {
                SlotStateStore.movePath(stagingDir, finalDir)
                swapActiveLinkAtomic(filesDir, slotId)
                backupDir?.deleteRecursively()
            } catch (e: IOException) {
                if (backupDir != null && backupDir.exists() && !finalDir.exists()) {
                    SlotStateStore.movePath(backupDir, finalDir)
                }
                throw e
            }
            val updated =
                RootfsSlotState(
                    activeSlot = slotId,
                    previousSlot = prevSlot,
                    externalHomeEnabled = hasExternalHome(filesDir),
                )
            SlotStateStore.write(File(filesDir, STATE_FILE_NAME), updated)
            return inspectState(filesDir)
        } finally {
            if (stagingDir.exists()) stagingDir.deleteRecursively()
        }
    }

    fun rollbackToPreviousSlot(filesDir: File): RootfsSlotState {
        val current = inspectState(filesDir)
        val prev = current.previousSlot ?: error("No previous OS slot available for rollback")
        val oldActive = current.activeSlot.takeIf { it.isNotBlank() && it != prev }
        swapActiveLinkAtomic(filesDir, prev)
        val updated =
            RootfsSlotState(
                activeSlot = prev,
                previousSlot = oldActive,
                externalHomeEnabled = hasExternalHome(filesDir),
            )
        SlotStateStore.write(File(filesDir, STATE_FILE_NAME), updated)
        return inspectState(filesDir)
    }

    fun deleteInactiveSlot(filesDir: File, slotId: String): RootfsSlotState {
        require(isValidSlotId(slotId)) { "Invalid slot ID: $slotId" }
        val current = inspectState(filesDir)
        require(slotId != current.activeSlot) { "Cannot delete active OS slot '$slotId'" }
        val dir = File(filesDir, "$SLOTS_DIR_NAME/$slotId")
        if (dir.exists()) {
            check(dir.deleteRecursively()) { "Failed to delete slot '$slotId'" }
        }
        val nextPrev = current.previousSlot?.takeIf { it != slotId }
        val updated = current.copy(previousSlot = nextPrev)
        SlotStateStore.write(File(filesDir, STATE_FILE_NAME), updated)
        return inspectState(filesDir)
    }

    fun resetAll(filesDir: File) {
        val rootfs = File(filesDir, ROOTFS_LINK_NAME)
        val rootfsPath = rootfs.toPath()
        when {
            Files.isSymbolicLink(rootfsPath) -> Files.deleteIfExists(rootfsPath)
            rootfs.exists() -> rootfs.deleteRecursively()
        }
        File(filesDir, SLOTS_DIR_NAME).deleteRecursively()
        File(filesDir, STATE_FILE_NAME).delete()
        File(filesDir, "home").deleteRecursively()
        File(filesDir, "rootfs.tar.gz").delete()
    }
}

private object SlotStateStore {
    private val ACTIVE_SLOT_REGEX = Regex(""""activeSlot"\s*:\s*"([^"]*)"""")
    private val PREV_SLOT_REGEX = Regex(""""previousSlot"\s*:\s*"([^"]*)"""")
    private val EXT_HOME_REGEX = Regex(""""externalHomeEnabled"\s*:\s*(true|false)""")
    private val MAJOR_VER_REGEX = Regex("""^(\d+)""")

    fun read(file: File): RootfsSlotState {
        if (!file.isFile) return RootfsSlotState()
        val text = runCatching { file.readText(Charsets.UTF_8) }.getOrDefault("")
        val active = ACTIVE_SLOT_REGEX.find(text)?.groupValues?.get(1).orEmpty()
        val prev = PREV_SLOT_REGEX.find(text)?.groupValues?.get(1)?.takeIf { it.isNotEmpty() }
        val extHome = EXT_HOME_REGEX.find(text)?.groupValues?.get(1)?.toBooleanStrictOrNull() ?: false
        return RootfsSlotState(activeSlot = active, previousSlot = prev, externalHomeEnabled = extHome)
    }

    fun write(file: File, state: RootfsSlotState) {
        val prevJson = state.previousSlot?.let { "\"${escapeJson(it)}\"" } ?: "null"
        val json = buildString {
            appendLine("{")
            appendLine("""  "activeSlot": "${escapeJson(state.activeSlot)}",""")
            appendLine("""  "previousSlot": $prevJson,""")
            appendLine("""  "externalHomeEnabled": ${state.externalHomeEnabled}""")
            appendLine("}")
        }
        SubsystemMigrator.writeTextAtomic(file, json)
    }

    fun readActiveLinkSlot(rootfsFile: File): String? {
        val path = rootfsFile.toPath()
        val target =
            if (Files.isSymbolicLink(path)) {
                runCatching { Files.readSymbolicLink(path).toString() }.getOrNull()
            } else {
                null
            }
        val prefix = "${RootfsSlotManager.SLOTS_DIR_NAME}/"
        val name =
            when {
                target == null -> null
                target.startsWith(prefix) -> target.removePrefix(prefix).trimEnd('/')
                target.contains("/$prefix") -> target.substringAfter("/$prefix").trimEnd('/')
                else -> null
            }
        return name?.takeIf { RootfsSlotManager.isValidSlotId(it) }
    }

    fun deriveSlotId(rootfsDir: File): String {
        val raw = readDebianVersion(rootfsDir)
        val major = MAJOR_VER_REGEX.find(raw)?.groupValues?.get(1)
        return if (!major.isNullOrEmpty()) "debian-$major" else RootfsSlotManager.DEFAULT_SLOT_ID
    }

    fun readDebianVersion(slotDir: File): String {
        val verFile = File(slotDir, "etc/debian_version")
        return if (verFile.isFile) {
            runCatching { verFile.readText(Charsets.UTF_8).trim() }.getOrDefault("13").ifEmpty { "13" }
        } else {
            ""
        }
    }

    fun externalizeHomeIfNeeded(filesDir: File, slotDir: File) {
        val slotHome = File(slotDir, "home/caracal")
        val externalHome = File(filesDir, RootfsSlotManager.EXTERNAL_HOME_REL)
        if (!externalHome.exists() && slotHome.isDirectory) {
            externalHome.parentFile?.mkdirs()
            movePath(slotHome, externalHome)
        }
        slotHome.mkdirs()
    }

    fun createSymlink(linkFile: File, target: String) {
        linkFile.parentFile?.mkdirs()
        runCatching { Files.createSymbolicLink(linkFile.toPath(), Paths.get(target)) }
            .onFailure { Os.symlink(target, linkFile.absolutePath) }
    }

    fun movePath(src: File, dst: File) {
        dst.parentFile?.mkdirs()
        if (!src.renameTo(dst)) {
            runCatching { Os.rename(src.absolutePath, dst.absolutePath) }
                .onFailure { err ->
                    throw IOException("Failed to move ${src.absolutePath} to ${dst.absolutePath}", err)
                }
        }
    }

    fun dirSizeBytes(dir: File): Long {
        if (!dir.isDirectory) return 0L
        var total = 0L
        dir.walkTopDown()
            .onEnter { d -> !Files.isSymbolicLink(d.toPath()) }
            .forEach { entry ->
                if (!Files.isSymbolicLink(entry.toPath()) && entry.isFile) {
                    total += entry.length()
                }
            }
        return total
    }

    private fun escapeJson(value: String): String = value.replace("\\", "\\\\").replace("\"", "\\\"")
}
