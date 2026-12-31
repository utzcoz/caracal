package dev.caracal.app

import android.content.Context
import android.os.StatFs
import android.os.storage.StorageManager
import java.io.File

internal data class DiskSpaceCheck(
    val ok: Boolean,
    val availableBytes: Long,
    val requiredBytes: Long,
)

internal object StoragePreflight {
    const val MIN_ROOTFS_FREE_BYTES: Long = 512L * 1024L * 1024L
    const val MIN_APT_FREE_BYTES: Long = 256L * 1024L * 1024L
    const val MIN_RESTORE_FREE_BYTES: Long = 256L * 1024L * 1024L
    private const val BYTES_PER_MIB: Long = 1024L * 1024L

    fun queryAvailableBytes(context: Context, dir: File): Long {
        val target = if (dir.exists()) dir else context.filesDir
        val allocatable = runCatching {
            val sm = context.getSystemService(StorageManager::class.java)
            sm?.getAllocatableBytes(sm.getUuidForPath(target))
        }
            .getOrNull()
        return allocatable ?: runCatching { StatFs(target.path).availableBytes }.getOrDefault(-1L)
    }

    fun evaluateFreeSpace(availableBytes: Long, requiredBytes: Long): DiskSpaceCheck =
        DiskSpaceCheck(
            ok = availableBytes < 0L || availableBytes >= requiredBytes,
            availableBytes = availableBytes,
            requiredBytes = requiredBytes,
        )

    fun checkFreeSpace(context: Context, dir: File, requiredBytes: Long): DiskSpaceCheck =
        evaluateFreeSpace(queryAvailableBytes(context, dir), requiredBytes)

    fun bytesToMiB(bytes: Long): Long = (bytes.coerceAtLeast(0L)) / BYTES_PER_MIB

    fun lowStorageResult(context: Context, rootfsDir: File): StoreOpResult? {
        val check = checkFreeSpace(context, rootfsDir, MIN_APT_FREE_BYTES)
        return if (!check.ok) {
            val msg =
                context.getString(
                    R.string.store_op_low_storage,
                    bytesToMiB(check.availableBytes),
                    bytesToMiB(check.requiredBytes),
                )
            StoreOpResult(success = false, exitCode = -1, message = msg)
        } else {
            null
        }
    }
}
