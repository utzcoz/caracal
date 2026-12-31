package dev.caracal.app

import android.content.ClipData
import android.content.ClipDescription
import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import dev.caracal.backend.tracebox.RootfsSlotManager
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.net.URLEncoder

/**
 * Safely stages Android content/file URIs into `/home/caracal/Downloads/<bucket>` for drag-and-drop and "Open
 * With" intents while rejecting path traversal and oversized streams.
 */
internal object DropStagingHelper {
    const val MAX_STAGED_BYTES = 64L * 1024L * 1024L
    private const val MAX_NAME_LEN = 128
    private const val MAX_COLLISION_ATTEMPTS = 1000
    private const val COPY_BUF_BYTES = 8192
    private const val FALLBACK_NAME = "dropped-file"
    const val GUEST_DROPPED_DIR = "/home/caracal/Downloads/Dropped"
    const val GUEST_INCOMING_DIR = "/home/caracal/Downloads/Incoming"

    fun sanitizeFileName(raw: String): String {
        val base =
            raw.substringAfterLast('/')
                .substringAfterLast('\\')
                .replace(Regex("[\\u0000-\\u001F\\u007F]"), "")
                .trim()
        val collapsed = base.trim('.').replace("..", "_").replace(Regex("\\s+"), " ").trim('.')
        val capped = if (collapsed.length > MAX_NAME_LEN) collapsed.take(MAX_NAME_LEN) else collapsed
        return capped.ifBlank { FALLBACK_NAME }
    }

    fun buildUriListPayload(guestPaths: List<String>): ByteArray {
        val body =
            guestPaths
                .filter { it.startsWith("/") && '\u0000' !in it }
                .joinToString(separator = "\r\n", postfix = "\r\n") { path ->
                    val encoded =
                        path.split('/').joinToString("/") { seg ->
                            if (seg.isEmpty()) "" else URLEncoder.encode(seg, "UTF-8").replace("+", "%20")
                        }
                    "file://$encoded"
                }
        return body.toByteArray(Charsets.UTF_8)
    }

    fun stageUri(
        context: Context,
        uri: Uri,
        hostDestDir: File,
        guestDestDir: String,
    ): String? {
        if (!hostDestDir.isDirectory && !hostDestDir.mkdirs()) {
            return null
        }
        val displayName = resolveDisplayName(context, uri)
        val safeName = sanitizeFileName(displayName)
        val outFile = pickNonCollidingFile(hostDestDir, safeName)
        val copied =
            try {
                copyStreamBounded(context, uri, outFile)
            } catch (_: IOException) {
                outFile.delete()
                false
            } catch (_: SecurityException) {
                outFile.delete()
                false
            }
        return if (copied) "$guestDestDir/${outFile.name}" else null
    }

    fun extractDropPayload(
        context: Context,
        rootfsDir: File,
        clip: ClipData,
    ): Pair<String, ByteArray>? {
        val dropDir = File(RootfsSlotManager.resolveUserHomeDirForRootfs(rootfsDir), "Downloads/Dropped")
        val stagedPaths = mutableListOf<String>()
        for (i in 0 until clip.itemCount) {
            val uri = clip.getItemAt(i).uri ?: continue
            stageUri(context, uri, dropDir, GUEST_DROPPED_DIR)?.let { stagedPaths.add(it) }
        }
        return when {
            stagedPaths.isNotEmpty() -> "text/uri-list" to buildUriListPayload(stagedPaths)
            clip.itemCount > 0 && clip.description.hasMimeType(ClipDescription.MIMETYPE_TEXT_HTML) ->
                clip.getItemAt(0).htmlText?.let { "text/html" to it.toByteArray(Charsets.UTF_8) }
            clip.itemCount > 0 ->
                clip.getItemAt(0).coerceToText(context)?.toString()?.let {
                    "text/plain;charset=utf-8" to it.toByteArray(Charsets.UTF_8)
                }
            else -> null
        }
    }

    private fun resolveDisplayName(context: Context, uri: Uri): String {
        val queried = runCatching {
            context.contentResolver
                .query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)
                ?.use { cursor ->
                    if (cursor.moveToFirst()) cursor.getString(0) else null
                }
        }
            .getOrNull()
        return queried?.takeIf { it.isNotBlank() } ?: uri.lastPathSegment ?: FALLBACK_NAME
    }

    private fun pickNonCollidingFile(dir: File, safeName: String): File {
        var candidate = File(dir, safeName)
        var counter = 1
        val dot = safeName.lastIndexOf('.')
        val stem = if (dot > 0) safeName.substring(0, dot) else safeName
        val ext = if (dot > 0) safeName.substring(dot) else ""
        while (candidate.exists() && counter < MAX_COLLISION_ATTEMPTS) {
            candidate = File(dir, "$stem-$counter$ext")
            counter++
        }
        return candidate
    }

    private fun copyStreamBounded(context: Context, uri: Uri, dest: File): Boolean {
        val input = context.contentResolver.openInputStream(uri)
        val ok =
            input?.use { src ->
                dest.outputStream().use { out -> copyWithLimit(src, out) }
            } ?: false
        if (ok) {
            dest.setReadable(true, false)
        } else {
            dest.delete()
        }
        return ok
    }

    private fun copyWithLimit(src: InputStream, out: OutputStream): Boolean {
        var total = 0L
        val buf = ByteArray(COPY_BUF_BYTES)
        var read = src.read(buf)
        while (read > 0) {
            total += read
            if (total > MAX_STAGED_BYTES) return false
            out.write(buf, 0, read)
            read = src.read(buf)
        }
        return true
    }
}
