package dev.caracal.protocol

import android.os.ParcelFileDescriptor
import java.io.FileInputStream
import java.io.FileOutputStream

class PtySession(
    val masterFd: Int,
    val pid: Int,
    private val pfd: ParcelFileDescriptor,
) : AutoCloseable {
    val inputStream = FileInputStream(pfd.fileDescriptor)
    val outputStream = FileOutputStream(pfd.fileDescriptor)

    fun setWindowSize(cols: Int, rows: Int): Int = GuestPtyNative.nativeSetWindowSize(masterFd, cols, rows)

    fun waitForExit(): Int = GuestPtyNative.nativeWaitExit(pid)

    override fun close() {
        runCatching { inputStream.close() }
        runCatching { outputStream.close() }
        runCatching { pfd.close() }
    }
}

object GuestPtyNative {
    init {
        System.loadLibrary("caracal_host")
    }

    @JvmStatic
    external fun nativeSpawnPty(
        argv: Array<String>,
        env: Array<String>?,
        cwd: String?,
        cols: Int,
        rows: Int,
    ): IntArray?

    @JvmStatic external fun nativeSetWindowSize(masterFd: Int, cols: Int, rows: Int): Int

    @JvmStatic external fun nativeWaitExit(pid: Int): Int

    @JvmStatic external fun nativeCloseFd(fd: Int)

    fun spawn(
        argv: List<String>,
        env: Map<String, String> = emptyMap(),
        cwd: String? = null,
        cols: Int = 80,
        rows: Int = 24,
    ): PtySession? {
        val envArr = if (env.isEmpty()) null else env.entries.map { "${it.key}=${it.value}" }.toTypedArray()
        val pair = nativeSpawnPty(argv.toTypedArray(), envArr, cwd, cols, rows) ?: return null
        val pfd = ParcelFileDescriptor.adoptFd(pair[0])
        return PtySession(masterFd = pair[0], pid = pair[1], pfd = pfd)
    }
}
