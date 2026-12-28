package dev.caracal.backend.avf

import android.os.ParcelFileDescriptor
import java.io.Closeable
import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream

data class VsockStreamPair(
    val input: InputStream,
    val output: OutputStream,
    val resource: Closeable? = null,
)

class StreamVsockTransport(
    private val openStreams: () -> VsockStreamPair?,
) : VsockTransport {
    override fun execute(payload: ByteArray): ByteArray? =
        if (payload.isEmpty() || payload.size > TcpVsockTransport.MAX_WIRE_FRAME_BYTES) {
            null
        } else {
            runExchange(payload)
        }

    private fun runExchange(payload: ByteArray): ByteArray? {
        val pair = openStreams() ?: return null
        return try {
            val out = DataOutputStream(pair.output)
            out.writeInt(payload.size)
            out.write(payload)
            out.flush()
            val input = DataInputStream(pair.input)
            val responseLen = input.readInt()
            if (responseLen !in 1..TcpVsockTransport.MAX_WIRE_FRAME_BYTES) {
                null
            } else {
                ByteArray(responseLen).also { input.readFully(it) }
            }
        } catch (_: IOException) {
            null
        } finally {
            closeQuietly(pair.input)
            closeQuietly(pair.output)
            closeQuietly(pair.resource)
        }
    }

    private fun closeQuietly(closeable: Closeable?) {
        runCatching { closeable?.close() }
    }
}

class ParcelFdVsockTransport(
    private val openFd: () -> ParcelFileDescriptor?,
) : VsockTransport {
    private val delegate = StreamVsockTransport {
        val fd = openFd() ?: return@StreamVsockTransport null
        VsockStreamPair(
            input = FileInputStream(fd.fileDescriptor),
            output = FileOutputStream(fd.fileDescriptor),
            resource = fd,
        )
    }

    override fun execute(payload: ByteArray): ByteArray? = delegate.execute(payload)
}
