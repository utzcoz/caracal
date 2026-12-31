package dev.caracal.app

import android.content.ClipData
import android.content.Context
import android.provider.DocumentsContract
import android.view.View
import dev.caracal.backend.tracebox.RootfsSlotManager
import dev.caracal.protocol.CaracalProto
import java.io.File
import java.io.IOException
import java.net.URLDecoder

internal object DragOutClipBuilder {
    private const val CLIP_LABEL = "Caracal"
    private const val DRAG_PNG_NAME = "caracal-drag-out.png"
    private const val GUEST_HOME_PREFIX = "/home/caracal/"
    private const val FILE_LOCALHOST_PREFIX = "file://localhost"
    private const val FILE_PREFIX = "file://"
    private const val MIME_URI_LIST = "text/uri-list"
    private const val MIME_IMAGE_PNG = "image/png"
    private const val MIME_TEXT_HTML = "text/html"
    private const val MIME_TEXT_PLAIN_PREFIX = "text/plain"
    private const val FLAGS_URI = View.DRAG_FLAG_GLOBAL or View.DRAG_FLAG_GLOBAL_URI_READ
    private const val FLAGS_TEXT = View.DRAG_FLAG_GLOBAL

    fun buildAndroidDragClipData(
        context: Context,
        rootfsDir: File,
        mime: String,
        data: ByteArray,
    ): Pair<ClipData, Int>? {
        if (data.isEmpty() || data.size > CaracalProto.CTRL_MAX_CLIP_BYTES) return null
        return when {
            mime.equals(MIME_URI_LIST, ignoreCase = true) -> buildUriListClip(context, rootfsDir, data)
            mime.equals(MIME_IMAGE_PNG, ignoreCase = true) -> buildPngClip(context, rootfsDir, data)
            mime.equals(MIME_TEXT_HTML, ignoreCase = true) -> buildHtmlClip(data)
            mime.startsWith(MIME_TEXT_PLAIN_PREFIX, ignoreCase = true) -> buildTextClip(data)
            else -> null
        }
    }

    private fun buildUriListClip(
        context: Context,
        rootfsDir: File,
        data: ByteArray,
    ): Pair<ClipData, Int>? {
        val homeDir = RootfsSlotManager.resolveUserHomeDirForRootfs(rootfsDir)
        val authority = "${context.packageName}.documents"
        val uris =
            String(data, Charsets.UTF_8)
                .lineSequence()
                .map { it.trim() }
                .filter { it.isNotEmpty() && !it.startsWith('#') }
                .mapNotNull { line -> resolveConfinedGuestPath(homeDir, line) }
                .map { relPath ->
                    DocumentsContract.buildDocumentUri(
                        authority,
                        "${CaracalDocumentsProvider.ROOT_HOME}/$relPath",
                    )
                }
                .toList()
        if (uris.isEmpty()) return null
        val clip = ClipData.newUri(context.contentResolver, CLIP_LABEL, uris.first())
        for (i in 1 until uris.size) {
            clip.addItem(ClipData.Item(uris[i]))
        }
        return clip to FLAGS_URI
    }

    private fun resolveConfinedGuestPath(homeDir: File, rawUri: String): String? {
        val decoded = decodeFileUriPath(rawUri)
        val rel = decoded?.removePrefix(GUEST_HOME_PREFIX).orEmpty()
        val invalid =
            decoded == null ||
                !decoded.startsWith(GUEST_HOME_PREFIX) ||
                rel.isEmpty() ||
                rel.split('/').any { it == ".." || it == "." || it.isEmpty() }
        return if (invalid) {
            null
        } else {
            runCatching {
                val homeCanon = homeDir.canonicalFile
                val target = File(homeDir, rel).canonicalFile
                val prefix = homeCanon.path + File.separator
                if (target.path.startsWith(prefix) && target.exists()) {
                    target.path.removePrefix(prefix).replace(File.separatorChar, '/')
                } else {
                    null
                }
            }
                .getOrNull()
        }
    }

    private fun decodeFileUriPath(rawUri: String): String? {
        val rawPath =
            when {
                rawUri.startsWith(FILE_LOCALHOST_PREFIX) -> rawUri.removePrefix(FILE_LOCALHOST_PREFIX)
                rawUri.startsWith(FILE_PREFIX) -> rawUri.removePrefix(FILE_PREFIX)
                else -> null
            }
        return if (rawPath == null || !rawPath.startsWith('/')) {
            null
        } else {
            try {
                URLDecoder.decode(rawPath.replace("+", "%2B"), "UTF-8").takeIf { '\u0000' !in it }
            } catch (_: IllegalArgumentException) {
                null
            }
        }
    }

    private fun buildPngClip(context: Context, rootfsDir: File, data: ByteArray): Pair<ClipData, Int>? {
        val cacheFile =
            File(RootfsSlotManager.resolveUserHomeDirForRootfs(rootfsDir), ".cache/$DRAG_PNG_NAME")
        return try {
            cacheFile.parentFile?.mkdirs()
            cacheFile.writeBytes(data)
            cacheFile.setReadable(true, false)
            val uri =
                DocumentsContract.buildDocumentUri(
                    "${context.packageName}.documents",
                    "${CaracalDocumentsProvider.ROOT_HOME}/.cache/$DRAG_PNG_NAME",
                )
            ClipData.newUri(context.contentResolver, CLIP_LABEL, uri) to FLAGS_URI
        } catch (_: IOException) {
            null
        } catch (_: SecurityException) {
            null
        }
    }

    private fun buildHtmlClip(data: ByteArray): Pair<ClipData, Int> {
        val html = String(data, Charsets.UTF_8)
        val plain = html.replace(Regex("<[^>]+>"), "")
        return ClipData.newHtmlText(CLIP_LABEL, plain, html) to FLAGS_TEXT
    }

    private fun buildTextClip(data: ByteArray): Pair<ClipData, Int> =
        ClipData.newPlainText(CLIP_LABEL, String(data, Charsets.UTF_8)) to FLAGS_TEXT
}
