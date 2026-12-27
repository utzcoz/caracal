package dev.caracal.app

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Environment
import android.provider.DocumentsContract
import dev.caracal.protocol.CaracalBridgesNative

data class SharedFolderMount(
    val uriString: String,
    val hostPath: String,
    val guestName: String,
    val readOnly: Boolean = true,
)

object SafMountManager {
    private const val PRIMARY_VOLUME_PREFIX = "primary:"
    private const val EXTERNAL_STORAGE_AUTHORITY = "com.android.externalstorage.documents"
    private const val PERSISTABLE_FLAGS =
        Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION

    fun createOpenTreeIntent(): Intent =
        Intent(Intent.ACTION_OPEN_DOCUMENT_TREE).apply {
            addFlags(PERSISTABLE_FLAGS or Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION)
        }

    fun persistTreePermission(context: Context, treeUri: Uri, intentFlags: Int) {
        val granted = intentFlags and PERSISTABLE_FLAGS
        if (granted != 0) {
            context.contentResolver.takePersistableUriPermission(treeUri, granted)
        }
    }

    fun resolveHostPathFromTreeUri(treeUri: Uri): String? {
        val validAuthority = treeUri.authority == EXTERNAL_STORAGE_AUTHORITY
        val docId = if (validAuthority) DocumentsContract.getTreeDocumentId(treeUri) else ""
        return if (docId.startsWith(PRIMARY_VOLUME_PREFIX)) {
            val relative = docId.removePrefix(PRIMARY_VOLUME_PREFIX).trimStart('/')
            val base = Environment.getExternalStorageDirectory().absolutePath
            if (relative.isEmpty()) base else "$base/$relative"
        } else {
            null
        }
    }

    fun sanitizeGuestFolderName(raw: String): String {
        val base = raw.trimEnd('/').substringAfterLast('/').trim()
        val cleaned = base.replace(Regex("""[^A-Za-z0-9._-]"""), "_").trim('.').trim('_')
        return cleaned.ifEmpty { "shared" }
    }

    fun sendLateBind(
        sockPath: String,
        add: Boolean,
        hostPath: String,
        guestPath: String,
        readOnly: Boolean,
    ): Int = CaracalBridgesNative.nativeSendLateBind(sockPath, add, hostPath, guestPath, readOnly)
}
