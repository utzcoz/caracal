package dev.caracal.app

import android.R as AndroidR
import android.app.Activity
import android.app.AlertDialog
import android.net.Uri
import android.os.Bundle
import android.provider.OpenableColumns
import android.util.Log
import android.widget.Toast
import dev.caracal.backend.tracebox.TraceboxBackend
import java.io.File
import java.io.IOException
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

class DebInstallerActivity : Activity() {
    private val executor = Executors.newSingleThreadExecutor()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val uri = intent?.data
        if (uri == null) {
            finish()
            return
        }
        val displayName = resolveDisplayName(uri)
        showConfirmationDialog(uri, displayName)
    }

    override fun onDestroy() {
        executor.shutdownNow()
        super.onDestroy()
    }

    private fun showConfirmationDialog(uri: Uri, displayName: String) {
        val dialogTheme =
            if (isDarkThemeActive(this)) {
                AndroidR.style.Theme_Material_Dialog_Alert
            } else {
                AndroidR.style.Theme_Material_Light_Dialog_Alert
            }
        AlertDialog.Builder(this, dialogTheme)
            .setTitle(R.string.deb_title)
            .setMessage(getString(R.string.deb_message, displayName))
            .setPositiveButton(R.string.action_install) { _, _ -> startInstall(uri, displayName) }
            .setNegativeButton(R.string.action_cancel) { _, _ -> finish() }
            .setOnCancelListener { finish() }
            .show()
    }

    private fun startInstall(uri: Uri, displayName: String) {
        executor.execute {
            val message =
                try {
                    val staged = stageDebFile(uri, displayName)
                    val exitCode = runDpkg(staged)
                    staged.delete()
                    if (exitCode == 0) {
                        getString(R.string.deb_installed, displayName)
                    } else {
                        getString(R.string.deb_failed_code, exitCode)
                    }
                } catch (e: IOException) {
                    Log.w(TAG, "DEB install IO failure: ${e.message}")
                    getString(R.string.deb_failed_io, e.message.orEmpty())
                } catch (e: SecurityException) {
                    Log.w(TAG, "DEB install permission denied: ${e.message}")
                    getString(R.string.deb_failed_denied, e.message.orEmpty())
                } catch (e: InterruptedException) {
                    Thread.currentThread().interrupt()
                    getString(R.string.deb_interrupted)
                }
            runOnUiThread {
                Toast.makeText(this, message, Toast.LENGTH_LONG).show()
                finish()
            }
        }
    }

    private fun stageDebFile(uri: Uri, displayName: String): File {
        val safeName = displayName.replace(SAFE_NAME_REGEX, "_").ifBlank { DEFAULT_DEB_NAME }
        val finalName = if (safeName.endsWith(".deb")) safeName else "$safeName.deb"
        val stageDir = File(filesDir, "tmp/caracal-install").apply { mkdirs() }
        val target = File(stageDir, finalName)
        val stream = contentResolver.openInputStream(uri) ?: throw IOException("Cannot open $uri")
        stream.use { input -> target.outputStream().use { output -> input.copyTo(output) } }
        return target
    }

    private fun runDpkg(stagedDeb: File): Int {
        val backend = TraceboxBackend(applicationContext)
        val rootfs = File(filesDir, "rootfs")
        val stageDir = stagedDeb.parentFile ?: throw IOException("Missing staging directory")
        val args =
            listOf(
                backend.traceboxFile.absolutePath,
                "-r",
                rootfs.absolutePath,
                "-l",
                backend.loaderFile.absolutePath,
                "-0",
                "--anon-exec",
                "-b",
                "${stageDir.absolutePath}:$GUEST_INSTALL_DIR",
                "--",
                "/usr/bin/dpkg",
                "-i",
                "$GUEST_INSTALL_DIR/${stagedDeb.name}",
            )
        val pb = ProcessBuilder(args).redirectErrorStream(true)
        pb.environment().putAll(mapOf("PATH" to MainActivity.GUEST_PATH, "HOME" to "/root"))
        val proc = pb.start()
        val output = proc.inputStream.bufferedReader().readText()
        val exited = proc.waitFor(INSTALL_TIMEOUT_SECONDS, TimeUnit.SECONDS)
        if (!exited) proc.destroyForcibly()
        Log.i(TAG, "dpkg exit=${if (exited) proc.exitValue() else -1} out=$output")
        return if (exited) proc.exitValue() else -1
    }

    private fun resolveDisplayName(uri: Uri): String {
        val queried =
            try {
                contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
                    cursor ->
                    if (cursor.moveToFirst()) cursor.getString(0) else null
                }
            } catch (e: SecurityException) {
                Log.w(TAG, "Unable to query display name: ${e.message}")
                null
            }
        return queried ?: uri.lastPathSegment ?: DEFAULT_DEB_NAME
    }

    companion object {
        private const val TAG = "CaracalDebInstall"
        private const val DEFAULT_DEB_NAME = "package.deb"
        private const val GUEST_INSTALL_DIR = "/tmp/caracal-install"
        private const val INSTALL_TIMEOUT_SECONDS = 120L
        private val SAFE_NAME_REGEX = Regex("[^A-Za-z0-9._-]")
    }
}
