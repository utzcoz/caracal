package dev.caracal.backend.tracebox

import android.content.Context
import android.os.StatFs
import android.os.storage.StorageManager
import java.io.File
import java.io.IOException

/** Disk-space preflight check before rootfs downloads or side-by-side OS slot extraction. */
object RootfsStoragePreflight {
    const val MIN_ROOTFS_FREE_BYTES: Long = 512L * 1024L * 1024L
    private const val BYTES_PER_MIB: Long = 1024L * 1024L

    fun availableBytes(context: Context, dir: File): Long {
        val target = if (dir.exists()) dir else context.filesDir
        val allocatable = runCatching {
            val sm = context.getSystemService(StorageManager::class.java)
            sm?.getAllocatableBytes(sm.getUuidForPath(target))
        }
            .getOrNull()
        return allocatable ?: runCatching { StatFs(target.path).availableBytes }.getOrDefault(-1L)
    }

    fun isEnoughSpace(availableBytes: Long, requiredBytes: Long = MIN_ROOTFS_FREE_BYTES): Boolean =
        availableBytes < 0L || availableBytes >= requiredBytes

    @Throws(IOException::class)
    fun ensureSpace(
        context: Context,
        dir: File,
        requiredBytes: Long = MIN_ROOTFS_FREE_BYTES,
    ) {
        val free = availableBytes(context, dir)
        if (!isEnoughSpace(free, requiredBytes)) {
            val freeMb = free / BYTES_PER_MIB
            val reqMb = requiredBytes / BYTES_PER_MIB
            throw IOException("Insufficient storage: ${freeMb} MB free, ${reqMb} MB required")
        }
    }
}
