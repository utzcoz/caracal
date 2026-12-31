package dev.caracal.app

import android.app.Activity
import android.app.AlertDialog
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.util.Log
import android.widget.Toast
import dev.caracal.backend.tracebox.RootfsSlotManager
import dev.caracal.backend.tracebox.TraceboxBackend
import java.io.File
import java.util.concurrent.Executors

internal object OpenWithMatcher {
    private val OFFICE_MIMES =
        setOf(
            "application/pdf",
            "application/msword",
            "application/vnd.oasis.opendocument.text",
            "application/vnd.oasis.opendocument.spreadsheet",
            "application/vnd.oasis.opendocument.presentation",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        )

    fun rankAppsForMime(
        mime: String?,
        installedApps: List<CatalogManager.CatalogApp>,
    ): List<CatalogManager.CatalogApp> {
        val lower = mime?.lowercase().orEmpty()
        val preferredIds = preferredIdsForMime(lower)
        val (matched, rest) = installedApps.partition { it.id in preferredIds }
        val ordered = matched.sortedBy { app ->
            val idx = preferredIds.indexOf(app.id)
            if (idx >= 0) idx else Int.MAX_VALUE
        }
        return ordered + rest.sortedBy { it.name.lowercase() }
    }

    private fun preferredIdsForMime(lower: String): List<String> =
        when {
            lower == "application/pdf" -> listOf("okular", "qpdfview", "libreoffice", "krita")
            lower in OFFICE_MIMES || lower.contains("opendocument") || lower.contains("officedocument") ->
                listOf("libreoffice", "calligra-words", "okular")
            lower.startsWith("image/") -> listOf("gwenview", "krita", "kolourpaint", "digikam", "karbon")
            lower.startsWith("video/") -> listOf("vlc", "mpv", "kdenlive", "shotcut")
            lower.startsWith("audio/") -> listOf("vlc", "mpv", "ardour", "mixxx")
            lower.startsWith("text/") || lower.contains("json") || lower.contains("xml") ->
                listOf("kate", "kwrite", "vscode", "featherpad", "neovim", "vim")
            else -> emptyList()
        }
}

class OpenWithLinuxActivity : Activity() {
    private val executor = Executors.newSingleThreadExecutor()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val uri = extractIncomingUri(intent)
        val mime = intent?.type ?: uri?.let { contentResolver.getType(it) }
        if (uri == null) {
            Toast.makeText(this, getString(R.string.open_with_no_file), Toast.LENGTH_SHORT).show()
            finish()
            return
        }

        val rootfs = File(filesDir, "rootfs")
        val hostArch = HostArchitecture.detect()
        val apps = loadInstalledApps(rootfs, hostArch)
        if (apps.isEmpty()) {
            Toast.makeText(this, getString(R.string.open_with_no_apps), Toast.LENGTH_SHORT).show()
            finish()
            return
        }

        val ranked = OpenWithMatcher.rankAppsForMime(mime, apps)
        val labels = ranked.map { it.name }.toTypedArray()
        AlertDialog.Builder(this)
            .setTitle(R.string.open_with_title)
            .setItems(labels) { _, which ->
                stageAndLaunch(ranked[which], uri, rootfs, hostArch)
            }
            .setNegativeButton(R.string.action_cancel) { _, _ -> finish() }
            .setOnCancelListener { finish() }
            .show()
    }

    override fun onDestroy() {
        executor.shutdownNow()
        super.onDestroy()
    }

    private fun extractIncomingUri(incoming: Intent?): Uri? =
        when (incoming?.action) {
            Intent.ACTION_VIEW -> incoming.data
            Intent.ACTION_SEND -> incoming.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
            else -> null
        }

    private fun loadInstalledApps(
        rootfs: File,
        hostArch: HostArchitecture,
    ): List<CatalogManager.CatalogApp> {
        val catalog =
            runCatching { CatalogManager.loadVerifiedCatalog(this) }
                .onFailure { Log.w(TAG, "Catalog load failed in OpenWith: ${it.message}") }
                .getOrNull() ?: return emptyList()
        val installed = AppStoreManager.detectInstalledPackages(rootfs, hostArch)
        return catalog.apps.filter { app ->
            AppStoreManager.isInstalled(app, installed, hostArch)
        }
    }

    private fun stageAndLaunch(
        app: CatalogManager.CatalogApp,
        uri: Uri,
        rootfs: File,
        hostArch: HostArchitecture,
    ) {
        Toast.makeText(this, getString(R.string.open_with_launching, app.name), Toast.LENGTH_SHORT).show()
        executor.execute {
            val destDir = File(RootfsSlotManager.resolveUserHomeDirForRootfs(rootfs), "Downloads/Incoming")
            val guestPath =
                DropStagingHelper.stageUri(this, uri, destDir, DropStagingHelper.GUEST_INCOMING_DIR)
            if (guestPath == null) {
                runOnUiThread {
                    Toast.makeText(this, getString(R.string.open_with_stage_failed), Toast.LENGTH_SHORT)
                        .show()
                    finish()
                }
                return@execute
            }
            val manager = AppStoreManager(applicationContext, TraceboxBackend(applicationContext))
            manager.launchApp(
                app = app,
                hostArch = hostArch,
                extraArgs = listOf(guestPath),
            )
            runOnUiThread { finish() }
        }
    }

    companion object {
        private const val TAG = "CaracalOpenWith"
    }
}
