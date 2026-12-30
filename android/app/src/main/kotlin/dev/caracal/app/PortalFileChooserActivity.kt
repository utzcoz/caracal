package dev.caracal.app

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.media.projection.MediaProjectionManager
import android.net.Uri
import android.os.Bundle
import android.provider.OpenableColumns
import androidx.activity.ComponentActivity
import androidx.activity.result.contract.ActivityResultContracts
import dev.caracal.backend.tracebox.RootfsSlotManager
import java.io.File
import java.io.FileInputStream
import java.io.IOException
import java.util.concurrent.CompletableFuture
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

class PortalFileChooserActivity : ComponentActivity() {
    private var requestId: Int = -1
    private var mode: String = MODE_OPEN
    private var sourcePath: String = ""

    private val openLauncher =
        registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
            val result = if (uri != null) importDocument(uri) else errBytes("cancelled")
            complete(requestId, result)
            finish()
        }

    private val saveLauncher =
        registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { res ->
            val uri = res.data?.data
            val result =
                if (res.resultCode == Activity.RESULT_OK && uri != null) {
                    exportDocument(uri, sourcePath)
                } else {
                    errBytes("cancelled")
                }
            complete(requestId, result)
            finish()
        }

    private val screencastLauncher =
        registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { res ->
            val data = res.data
            val result =
                if (res.resultCode == Activity.RESULT_OK && data != null) {
                    ScreencastService.startWithConsent(this, res.resultCode, data)
                    OK_BYTES
                } else {
                    errBytes("cancelled")
                }
            complete(requestId, result)
            finish()
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        requestId = intent.getIntExtra(EXTRA_REQUEST_ID, -1)
        mode = intent.getStringExtra(EXTRA_MODE).orEmpty()
        val mime = intent.getStringExtra(EXTRA_MIME)?.ifBlank { "*/*" } ?: "*/*"
        sourcePath = intent.getStringExtra(EXTRA_SOURCE_PATH).orEmpty()

        when (mode) {
            MODE_OPEN -> openLauncher.launch(arrayOf(mime))
            MODE_SAVE -> {
                val suggestedName = sanitizeDisplayName(File(sourcePath).name.ifBlank { "export.bin" })
                val saveIntent =
                    Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
                        addCategory(Intent.CATEGORY_OPENABLE)
                        type = mime
                        putExtra(Intent.EXTRA_TITLE, suggestedName)
                    }
                saveLauncher.launch(saveIntent)
            }
            MODE_SCREENCAST -> {
                val mgr = getSystemService(MediaProjectionManager::class.java)
                if (mgr != null) {
                    screencastLauncher.launch(mgr.createScreenCaptureIntent())
                } else {
                    complete(requestId, errBytes("no_projection_manager"))
                    finish()
                }
            }
            else -> {
                complete(requestId, errBytes("invalid_mode"))
                finish()
            }
        }
    }

    override fun onDestroy() {
        if (requestId >= 0) {
            complete(requestId, errBytes("cancelled"))
        }
        super.onDestroy()
    }

    private fun importDocument(uri: Uri): ByteArray {
        val displayName = sanitizeDisplayName(queryDisplayName(uri) ?: "imported_file")
        val importDir = File(RootfsSlotManager.resolveUserHomeDir(filesDir), IMPORT_SUBDIR).apply { mkdirs() }
        val dst = File(importDir, displayName)
        return try {
            contentResolver.openInputStream(uri)?.use { input ->
                dst.outputStream().use { output -> input.copyTo(output) }
            } ?: return errBytes("open_stream_failed")
            "$GUEST_IMPORT_DIR/$displayName".toByteArray(Charsets.UTF_8)
        } catch (_: IOException) {
            errBytes("copy_failed")
        } catch (_: SecurityException) {
            errBytes("denied")
        }
    }

    private fun exportDocument(uri: Uri, guestSource: String): ByteArray {
        val file = resolveSafeGuestSource(filesDir, guestSource) ?: return errBytes("invalid_source")
        return copyFileToUri(file, uri)
    }

    private fun copyFileToUri(file: File, uri: Uri): ByteArray =
        try {
            FileInputStream(file).use { input ->
                val out = contentResolver.openOutputStream(uri)
                if (out != null) {
                    out.use { input.copyTo(it) }
                    OK_BYTES
                } else {
                    errBytes("open_output_failed")
                }
            }
        } catch (_: IOException) {
            errBytes("write_failed")
        } catch (_: SecurityException) {
            errBytes("denied")
        }

    private fun queryDisplayName(uri: Uri): String? =
        contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
            if (c.moveToFirst()) c.getString(0) else null
        }

    companion object {
        private const val EXTRA_REQUEST_ID = "request_id"
        private const val EXTRA_MODE = "mode"
        private const val EXTRA_MIME = "mime"
        private const val EXTRA_SOURCE_PATH = "source_path"
        private const val MODE_OPEN = "open"
        private const val MODE_SAVE = "save"
        private const val MODE_SCREENCAST = "screencast"
        private const val GUEST_HOME_PREFIX = "/home/caracal/"
        private const val GUEST_IMPORT_DIR = "/home/caracal/.caracal-portal-imports"
        private const val IMPORT_SUBDIR = ".caracal-portal-imports"
        private const val TIMEOUT_SECONDS = 120L
        private val OK_BYTES = "ok".toByteArray(Charsets.UTF_8)

        private val nextId = AtomicInteger(1)
        private val pending = ConcurrentHashMap<Int, CompletableFuture<ByteArray>>()

        fun requestOpenFile(context: Context, mime: String): ByteArray =
            launchAndAwait(context, MODE_OPEN, mime, "")

        fun requestSaveFile(context: Context, guestPath: String, mime: String): ByteArray =
            launchAndAwait(context, MODE_SAVE, mime, guestPath)

        fun requestScreencast(context: Context): ByteArray =
            launchAndAwait(context, MODE_SCREENCAST, "*/*", "")

        private fun launchAndAwait(
            context: Context,
            mode: String,
            mime: String,
            sourcePath: String,
        ): ByteArray {
            val hostActivity = ForegroundActivityTracker.get() ?: return errBytes("no_ui")
            val id = nextId.getAndIncrement()
            val future = CompletableFuture<ByteArray>()
            pending[id] = future
            val intent =
                Intent(context, PortalFileChooserActivity::class.java).apply {
                    putExtra(EXTRA_REQUEST_ID, id)
                    putExtra(EXTRA_MODE, mode)
                    putExtra(EXTRA_MIME, mime)
                    putExtra(EXTRA_SOURCE_PATH, sourcePath)
                }
            return try {
                hostActivity.startActivity(intent)
                future.get(TIMEOUT_SECONDS, TimeUnit.SECONDS)
            } catch (_: Exception) {
                pending.remove(id)
                errBytes("timeout")
            }
        }

        private fun complete(id: Int, result: ByteArray) {
            pending.remove(id)?.complete(result)
        }

        internal fun sanitizeDisplayName(raw: String): String {
            val base = raw.substringAfterLast('/').substringAfterLast('\\').trim()
            val cleaned = base.replace(Regex("""[^A-Za-z0-9._ -]"""), "_").trim('.').trim()
            return cleaned.ifEmpty { "file.bin" }
        }

        internal fun resolveSafeGuestSource(filesDir: File, guestPath: String): File? {
            if (!guestPath.startsWith(GUEST_HOME_PREFIX) || guestPath.contains('\u0000')) return null
            val homeRoot = RootfsSlotManager.resolveUserHomeDir(filesDir).canonicalFile
            val rel = guestPath.removePrefix(GUEST_HOME_PREFIX)
            val candidate = File(homeRoot, rel).canonicalFile
            val inside = candidate.path.startsWith(homeRoot.path + File.separator)
            return if (inside && candidate.isFile) candidate else null
        }

        private fun errBytes(code: String): ByteArray = "err:$code".toByteArray(Charsets.UTF_8)
    }
}
