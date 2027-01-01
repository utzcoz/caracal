package dev.caracal.app

import android.R as AndroidR
import android.app.Activity
import android.app.AlertDialog
import android.net.Uri
import android.os.Bundle
import android.provider.OpenableColumns
import android.system.Os
import android.system.OsConstants
import android.util.Log
import android.widget.Toast
import dev.caracal.backend.tracebox.TraceboxBackend
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

class DebInstallerActivity : Activity() {
    private val executor = Executors.newSingleThreadExecutor()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val uri = intent?.data
        val blocked = uri != null && isBlockedByOrgPolicy(EnterprisePolicyManager.readPolicy(this))
        if (uri == null || blocked) {
            if (blocked) {
                Toast.makeText(this, R.string.store_op_external_deb_blocked, Toast.LENGTH_LONG).show()
            }
            finish()
            return
        }
        if (uri.scheme == "file") {
            showConfirmationDialog(uri, uri.lastPathSegment ?: DEFAULT_DEB_NAME)
        } else {
            executor.execute {
                val displayName = resolveDisplayName(uri)
                runOnUiThread {
                    if (!isFinishing && !isDestroyed) {
                        showConfirmationDialog(uri, displayName)
                    }
                }
            }
        }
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
        if (isBlockedByOrgPolicy(EnterprisePolicyManager.readPolicy(this))) {
            Toast.makeText(this, R.string.store_op_external_deb_blocked, Toast.LENGTH_LONG).show()
            finish()
            return
        }
        executor.execute {
            val rootfs = File(filesDir, "rootfs")
            val lowStorage = StoragePreflight.lowStorageResult(this, rootfs)
            val preflightError =
                when {
                    !File(rootfs, "usr/bin/dpkg").isFile -> getString(R.string.store_op_not_ready)
                    lowStorage != null -> lowStorage.message
                    else -> null
                }
            val message = preflightError ?: executeStagedInstall(uri, displayName)
            runOnUiThread {
                Toast.makeText(this, message, Toast.LENGTH_LONG).show()
                finish()
            }
        }
    }

    private fun executeStagedInstall(uri: Uri, displayName: String): String {
        var staged: File? = null
        return try {
            staged = stageDebFile(uri, displayName)
            val exitCode = runDpkg(staged)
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
        } finally {
            staged?.delete()
        }
    }

    private fun stageDebFile(uri: Uri, displayName: String): File {
        val safeName = displayName.replace(SAFE_NAME_REGEX, "_").ifBlank { DEFAULT_DEB_NAME }
        val finalName = if (safeName.endsWith(".deb")) safeName else "$safeName.deb"
        val stageDir = File(filesDir, "tmp/caracal-install").apply { mkdirs() }
        runCatching { Os.chmod(stageDir.absolutePath, OWNER_DIR_MODE) }
        val target = File(stageDir, finalName)
        val stream = contentResolver.openInputStream(uri) ?: throw IOException("Cannot open $uri")
        stream.use { input -> copyStreamBounded(input, target) }
        return target
    }

    private fun runDpkg(stagedDeb: File): Int {
        val backend = TraceboxBackend(applicationContext)
        val rootfs = File(filesDir, "rootfs")
        val stageDir = stagedDeb.parentFile ?: throw IOException("Missing staging directory")
        val args =
            buildDebInstallArgs(
                traceboxPath = backend.traceboxFile.absolutePath,
                rootfsPath = rootfs.absolutePath,
                loaderPath = backend.loaderFile.absolutePath,
                stageDirPath = stageDir.absolutePath,
                debFileName = stagedDeb.name,
            )
        val pb = ProcessBuilder(args).redirectErrorStream(true)
        pb.environment()
            .putAll(
                mapOf(
                    "PATH" to MainActivity.GUEST_PATH,
                    "HOME" to "/root",
                    "DEBIAN_FRONTEND" to "noninteractive",
                ),
            )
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
        internal const val GUEST_INSTALL_DIR = "/tmp/caracal-install"
        private const val INSTALL_TIMEOUT_SECONDS = 120L
        private const val COPY_BUF_BYTES = 16 * 1024
        private val OWNER_DIR_MODE = OsConstants.S_IRWXU
        private val OWNER_FILE_MODE = OsConstants.S_IRUSR or OsConstants.S_IWUSR
        private val SAFE_NAME_REGEX = Regex("[^A-Za-z0-9._-]")

        internal fun isBlockedByOrgPolicy(policy: EnterprisePolicy): Boolean = policy.disableExternalDeb

        internal fun buildDebInstallArgs(
            traceboxPath: String,
            rootfsPath: String,
            loaderPath: String,
            stageDirPath: String,
            debFileName: String,
        ): List<String> =
            listOf(
                traceboxPath,
                "-r",
                rootfsPath,
                "-l",
                loaderPath,
                "-0",
                "--anon-exec",
                "--landlock-profile",
                "admin",
                "-b",
                "$stageDirPath:$GUEST_INSTALL_DIR",
                "--",
                "/bin/sh",
                "-c",
                "/usr/bin/dpkg -i \"$1\" || /usr/bin/apt-get -y -f install",
                "_",
                "$GUEST_INSTALL_DIR/$debFileName",
            )

        internal fun copyStreamBounded(
            input: InputStream,
            target: File,
            maxBytes: Long = DebUrlResolver.MAX_DEB_BYTES,
        ) {
            val buf = ByteArray(COPY_BUF_BYTES)
            var total = 0L
            try {
                target.outputStream().use { output ->
                    while (true) {
                        val n = input.read(buf)
                        if (n <= 0) break
                        total += n
                        if (total > maxBytes) {
                            throw IOException("DEB exceeds maximum allowed size ($maxBytes bytes)")
                        }
                        output.write(buf, 0, n)
                    }
                }
                runCatching { Os.chmod(target.absolutePath, OWNER_FILE_MODE) }
            } catch (e: IOException) {
                target.delete()
                throw e
            }
        }
    }
}
