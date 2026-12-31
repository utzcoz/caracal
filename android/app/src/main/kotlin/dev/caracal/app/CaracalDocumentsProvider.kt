package dev.caracal.app

import android.content.Context
import android.database.Cursor
import android.database.MatrixCursor
import android.os.CancellationSignal
import android.os.ParcelFileDescriptor
import android.os.StatFs
import android.os.storage.StorageManager
import android.provider.DocumentsContract.Document
import android.provider.DocumentsContract.Root
import android.provider.DocumentsProvider
import android.webkit.MimeTypeMap
import dev.caracal.backend.tracebox.RootfsSlotManager
import java.io.File
import java.io.FileNotFoundException
import java.io.IOException

class CaracalDocumentsProvider : DocumentsProvider() {
    override fun onCreate(): Boolean = true

    override fun queryRoots(projection: Array<out String>?): Cursor {
        val ctx = context ?: throw FileNotFoundException("Provider context unavailable")
        val cursor = MatrixCursor(projection ?: DEFAULT_ROOT_PROJECTION)
        addRootRow(
            ctx,
            cursor,
            ROOT_HOME,
            ctx.getString(R.string.files_root_title),
            resolveRootDir(ctx, ROOT_HOME),
        )
        return cursor
    }

    override fun queryDocument(documentId: String, projection: Array<out String>?): Cursor {
        val file = resolveFile(documentId)
        val cursor = MatrixCursor(projection ?: DEFAULT_DOCUMENT_PROJECTION)
        includeFile(cursor, documentId, file)
        return cursor
    }

    override fun queryChildDocuments(
        parentDocumentId: String,
        projection: Array<out String>?,
        sortOrder: String?,
    ): Cursor {
        val parent = resolveFile(parentDocumentId)
        val cursor = MatrixCursor(projection ?: DEFAULT_DOCUMENT_PROJECTION)
        if (parent.isDirectory) {
            val children = parent.listFiles() ?: emptyArray()
            children.forEach { child -> includeFile(cursor, "$parentDocumentId/${child.name}", child) }
        }
        return cursor
    }

    override fun openDocument(
        documentId: String,
        mode: String,
        signal: CancellationSignal?,
    ): ParcelFileDescriptor {
        val file = resolveFile(documentId)
        val accessMode = ParcelFileDescriptor.parseMode(mode)
        if (mode.contains('w')) {
            file.parentFile?.mkdirs()
        }
        return try {
            ParcelFileDescriptor.open(file, accessMode)
        } catch (e: IOException) {
            throw FileNotFoundException("Failed to open $documentId: ${e.message}").apply { initCause(e) }
        }
    }

    override fun createDocument(parentDocumentId: String, mimeType: String, displayName: String): String {
        val safeName = sanitizeChildName(displayName)
        val parent = resolveFile(parentDocumentId)
        if (!parent.exists()) {
            parent.mkdirs()
        }
        val target = ensureInsideParent(parent, safeName)
        val created =
            if (mimeType == Document.MIME_TYPE_DIR) {
                target.mkdir()
            } else {
                createNewFileSafely(target, safeName)
            }
        if (!created) {
            throw FileNotFoundException("Failed to create document '$safeName' under $parentDocumentId")
        }
        return "$parentDocumentId/$safeName"
    }

    override fun deleteDocument(documentId: String) {
        if (documentId == ROOT_HOME || documentId == ROOT_ROOT) {
            throw FileNotFoundException("Refusing to delete root document '$documentId'")
        }
        val file = resolveFile(documentId)
        val deleted = if (file.isDirectory) file.deleteRecursively() else file.delete()
        if (!deleted) {
            throw FileNotFoundException("Failed to delete document '$documentId'")
        }
    }

    override fun renameDocument(documentId: String, displayName: String): String {
        val source =
            if (documentId == ROOT_HOME || documentId == ROOT_ROOT) {
                throw FileNotFoundException("Refusing to rename root document '$documentId'")
            } else {
                resolveFile(documentId)
            }
        val safeName = sanitizeChildName(displayName)
        val parent = source.parentFile
        val renamed = parent != null && source.renameTo(ensureInsideParent(parent, safeName))
        if (!renamed) {
            throw FileNotFoundException("Failed to rename '$documentId' to '$safeName'")
        }
        val slash = documentId.lastIndexOf('/')
        val parentDocId = if (slash > 0) documentId.substring(0, slash) else documentId
        return "$parentDocId/$safeName"
    }

    private fun resolveFile(documentId: String): File {
        val ctx = context ?: throw FileNotFoundException("Provider context unavailable")
        val segments = documentId.split('/')
        val invalid =
            documentId.isEmpty() || documentId.contains('\u0000') || segments.any { it == ".." || it == "." }
        if (invalid) {
            throw FileNotFoundException("Invalid document ID '$documentId'")
        }
        val rootDir = resolveRootDir(ctx, segments.first())
        val relPath = segments.drop(1).joinToString(File.separator)
        val candidate = if (relPath.isEmpty()) rootDir else File(rootDir, relPath)
        return verifyCanonicalBound(rootDir, candidate, documentId)
    }

    private fun includeFile(cursor: MatrixCursor, docId: String, file: File) {
        val flags = computeFlags(docId, file)
        cursor
            .newRow()
            .add(Document.COLUMN_DOCUMENT_ID, docId)
            .add(Document.COLUMN_DISPLAY_NAME, file.name)
            .add(Document.COLUMN_SIZE, if (file.isFile) file.length() else 0L)
            .add(Document.COLUMN_MIME_TYPE, mimeTypeFor(file))
            .add(Document.COLUMN_LAST_MODIFIED, file.lastModified())
            .add(Document.COLUMN_FLAGS, flags)
    }

    companion object {
        const val ROOT_HOME = "home"
        const val ROOT_ROOT = "root"
        internal const val ROOT_HOME_TITLE = "Caracal Files"
        private const val ROOT_HOME_SUBDIR = "rootfs/home/caracal"
        private const val OCTET_STREAM_MIME = "application/octet-stream"

        private val DEFAULT_ROOT_PROJECTION =
            arrayOf(
                Root.COLUMN_ROOT_ID,
                Root.COLUMN_FLAGS,
                Root.COLUMN_TITLE,
                Root.COLUMN_DOCUMENT_ID,
                Root.COLUMN_ICON,
                Root.COLUMN_AVAILABLE_BYTES,
            )

        private val DEFAULT_DOCUMENT_PROJECTION =
            arrayOf(
                Document.COLUMN_DOCUMENT_ID,
                Document.COLUMN_DISPLAY_NAME,
                Document.COLUMN_SIZE,
                Document.COLUMN_MIME_TYPE,
                Document.COLUMN_LAST_MODIFIED,
                Document.COLUMN_FLAGS,
            )

        internal fun rootSubdirFor(rootId: String): String =
            when (rootId) {
                ROOT_HOME -> ROOT_HOME_SUBDIR
                else -> throw FileNotFoundException("Unknown root ID '$rootId'")
            }

        private fun resolveRootDir(context: Context, rootId: String): File {
            rootSubdirFor(rootId)
            return RootfsSlotManager.resolveUserHomeDir(context.filesDir).apply { if (!exists()) mkdirs() }
        }

        private fun addRootRow(
            context: Context,
            cursor: MatrixCursor,
            rootId: String,
            title: String,
            dir: File,
        ) {
            val flags = Root.FLAG_LOCAL_ONLY or Root.FLAG_SUPPORTS_CREATE or Root.FLAG_SUPPORTS_IS_CHILD
            val availableBytes = queryAvailableBytes(context, dir)
            cursor
                .newRow()
                .add(Root.COLUMN_ROOT_ID, rootId)
                .add(Root.COLUMN_FLAGS, flags)
                .add(Root.COLUMN_TITLE, title)
                .add(Root.COLUMN_DOCUMENT_ID, rootId)
                .add(Root.COLUMN_ICON, android.R.drawable.sym_def_app_icon)
                .add(Root.COLUMN_AVAILABLE_BYTES, availableBytes)
        }

        private fun queryAvailableBytes(context: Context, dir: File): Long {
            val allocatable = runCatching {
                val sm = context.getSystemService(StorageManager::class.java)
                sm?.getAllocatableBytes(sm.getUuidForPath(dir))
            }
                .getOrNull()
            return allocatable ?: runCatching { StatFs(dir.path).availableBytes }.getOrDefault(0L)
        }

        internal fun verifyCanonicalBound(rootDir: File, candidate: File, docId: String): File {
            val rootCanonical = rootDir.canonicalPath
            val targetCanonical = candidate.canonicalPath
            val inside =
                targetCanonical == rootCanonical || targetCanonical.startsWith(rootCanonical + File.separator)
            if (!inside) {
                throw FileNotFoundException("Resolved path escaped root for '$docId'")
            }
            return File(targetCanonical)
        }

        internal fun sanitizeChildName(displayName: String): String {
            val invalid =
                displayName.isBlank() ||
                    displayName == "." ||
                    displayName == ".." ||
                    displayName.contains('/') ||
                    displayName.contains('\\') ||
                    displayName.contains('\u0000')
            if (invalid) {
                throw FileNotFoundException("Invalid document name '$displayName'")
            }
            return displayName
        }

        private fun ensureInsideParent(parent: File, safeName: String): File {
            val target = File(parent, safeName)
            return verifyCanonicalBound(parent, target, safeName)
        }

        private fun createNewFileSafely(target: File, safeName: String): Boolean =
            try {
                target.createNewFile()
            } catch (e: IOException) {
                throw FileNotFoundException("Failed to create file '$safeName': ${e.message}").apply {
                    initCause(e)
                }
            }

        private fun computeFlags(docId: String, file: File): Int {
            var flags = 0
            if (file.isDirectory) {
                flags = flags or Document.FLAG_DIR_SUPPORTS_CREATE
            } else if (file.canWrite()) {
                flags = flags or Document.FLAG_SUPPORTS_WRITE
            }
            val isRoot = docId == ROOT_HOME || docId == ROOT_ROOT
            if (!isRoot && file.parentFile?.canWrite() == true) {
                flags = flags or Document.FLAG_SUPPORTS_DELETE or Document.FLAG_SUPPORTS_RENAME
            }
            return flags
        }

        private fun mimeTypeFor(file: File): String {
            val resolved =
                if (file.isDirectory) {
                    Document.MIME_TYPE_DIR
                } else {
                    val ext = file.extension.lowercase()
                    MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext) ?: OCTET_STREAM_MIME
                }
            return resolved
        }
    }
}
