package dev.caracal.app

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.graphics.Color
import android.graphics.Typeface
import android.os.Bundle
import android.util.Log
import android.view.View
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import dev.caracal.backend.tracebox.RootfsProvisioner
import dev.caracal.backend.tracebox.TraceboxBackend
import dev.caracal.protocol.GuestPtyNative
import java.io.File
import java.io.IOException
import java.util.concurrent.Executors

class MainActivity : Activity() {
    private val executor = Executors.newSingleThreadExecutor()
    private lateinit var backend: TraceboxBackend
    private lateinit var logView: TextView
    private lateinit var cmdInput: EditText

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        backend = TraceboxBackend(applicationContext)
        setContentView(buildMainLayout())

        val caps = backend.probeCapabilities()
        appendLog(
            "probe: available=${caps.available} abi=${caps.abi} " +
                "pageSize=${caps.pageSizeBytes} landlockAbi=${caps.landlockAbi} note=${caps.note}",
        )
        handleAutostartIntent()
    }

    override fun onDestroy() {
        executor.shutdownNow()
        super.onDestroy()
    }

    private fun actionButton(label: String, onClick: () -> Unit): Button =
        Button(this).apply {
            text = label
            setOnClickListener { onClick() }
        }

    private fun buildMainLayout(): LinearLayout {
        val root =
            LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                setPadding(PADDING_SIDE, PADDING_TOP, PADDING_SIDE, PADDING_SIDE)
            }
        val title =
            TextView(this).apply {
                text = "Caracal (${BuildConfig.FLAVOR})"
                textSize = TITLE_TEXT_SIZE_SP
            }
        val storeBtn =
            actionButton("Open App Store") {
                startActivity(Intent(this@MainActivity, AppStoreActivity::class.java))
            }
        val showcaseBtn =
            actionButton("Run Full Core Showcase") {
                executor.execute { FullShowcaseRunner(this@MainActivity, backend, ::appendLog, ::runInPty).run() }
            }
        val compositorBtn =
            actionButton("Launch Compositor Demo") {
                executor.execute { CompositorDemoRunner(applicationContext, backend, ::appendLog).run() }
            }
        val gpuBtn =
            actionButton("Run GPU & Slots Test") {
                executor.execute { GpuIsolationDemoRunner(applicationContext, backend, ::appendLog).run() }
            }
        val bridgesBtn =
            actionButton("Run Host Bridges Test") {
                executor.execute { BridgesDemoRunner(applicationContext, backend, ::appendLog).run() }
            }
        val backendsBtn =
            actionButton("Run Backends & Security Test") {
                executor.execute { BackendsDemoRunner(applicationContext, ::appendLog).run() }
            }
        val bridgesBackendsRow =
            LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                addView(bridgesBtn, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
                addView(backendsBtn, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
            }
        logView =
            TextView(this).apply {
                textSize = LOG_TEXT_SIZE_SP
                typeface = Typeface.MONOSPACE
                setTextIsSelectable(true)
            }
        val scroll = ScrollView(this).apply { addView(logView) }

        root.addView(title)
        buildPhantomBanner()?.let { root.addView(it) }
        root.addView(storeBtn)
        root.addView(showcaseBtn)
        root.addView(buildActionRow())
        root.addView(compositorBtn)
        root.addView(gpuBtn)
        root.addView(bridgesBackendsRow)
        root.addView(buildPtyRow())
        root.addView(scroll, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f))
        return root
    }

    private fun buildPhantomBanner(): View? {
        val status = PhantomProcessDetector.check(this)
        if (!status.monitoringEnabled) return null
        val banner =
            LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                setBackgroundColor(Color.parseColor(BANNER_BG_COLOR))
                setPadding(BANNER_PAD_H, BANNER_PAD_V, BANNER_PAD_H, BANNER_PAD_V)
            }
        val label =
            TextView(this).apply {
                text = status.summary
                textSize = BANNER_TEXT_SIZE_SP
                setTextColor(Color.WHITE)
            }
        val openBtn =
            Button(this).apply {
                text = "Open Dev Options"
                setOnClickListener {
                    try {
                        startActivity(PhantomProcessDetector.devOptionsIntent())
                    } catch (e: ActivityNotFoundException) {
                        appendLog("Failed to open Developer Options: ${e.message}")
                    } catch (e: SecurityException) {
                        appendLog("Failed to open Developer Options: ${e.message}")
                    }
                }
            }
        banner.addView(label, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        banner.addView(openBtn)
        return banner
    }

    private fun buildActionRow(): LinearLayout =
        LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            addView(
                Button(this@MainActivity).apply {
                    text = "Bootstrap"
                    setOnClickListener { bootstrapDebian() }
                },
            )
            addView(
                Button(this@MainActivity).apply {
                    text = "Run Guest Self-Test"
                    setOnClickListener {
                        executor.execute {
                            SelfTestRunner(applicationContext, backend, ::appendLog, ::runInPty).run()
                        }
                    }
                },
            )
        }

    private fun buildPtyRow(): LinearLayout {
        cmdInput =
            EditText(this).apply {
                hint = "Guest command (e.g. uname -a)"
                setSingleLine(true)
            }
        val runBtn =
            Button(this).apply {
                text = "Run PTY"
                setOnClickListener {
                    val cmd = cmdInput.text.toString().trim()
                    if (cmd.isNotEmpty()) runInPty(cmd)
                }
            }
        return LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            addView(cmdInput, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
            addView(runBtn)
        }
    }

    private fun handleAutostartIntent() {
        when {
            intent?.getBooleanExtra("autostart_media_capture", false) == true ->
                executor.execute { MediaCaptureRunner(this@MainActivity, backend, ::appendLog).run(intent) }
            intent?.getBooleanExtra("autostart_showcase_test", false) == true ->
                executor.execute { FullShowcaseRunner(this@MainActivity, backend, ::appendLog, ::runInPty).run() }
            intent?.getBooleanExtra("autostart_external_display_test", false) == true ->
                executor.execute { ExternalDisplayShowcaseRunner(this@MainActivity, backend, ::appendLog).run() }
            intent?.getBooleanExtra("autostart_selftest", false) == true ->
                executor.execute { SelfTestRunner(applicationContext, backend, ::appendLog, ::runInPty).run() }
            intent?.getBooleanExtra("autostart_compositor_test", false) == true ->
                executor.execute { CompositorDemoRunner(applicationContext, backend, ::appendLog).run() }
            intent?.getBooleanExtra("autostart_gpu_test", false) == true ->
                executor.execute { GpuIsolationDemoRunner(applicationContext, backend, ::appendLog).run() }
            intent?.getBooleanExtra("autostart_bridges_test", false) == true ->
                executor.execute { BridgesDemoRunner(applicationContext, backend, ::appendLog).run() }
            intent?.getBooleanExtra("autostart_backends_test", false) == true ->
                executor.execute { BackendsDemoRunner(applicationContext, ::appendLog).run() }
        }
    }

    private fun appendLog(line: String) {
        Log.i(TAG, line)
        runOnUiThread { logView.append(line + "\n") }
    }

    private fun bootstrapDebian() {
        executor.execute {
            runCatching {
                val tar = File(filesDir, "rootfs.tar.gz")
                if (!tar.isFile) {
                    appendLog("Downloading pinned Debian 13 (${RootfsProvisioner.hostDebianArch()})...")
                    RootfsProvisioner.downloadPinnedRootfs(tar)
                }
                val rootfs = File(filesDir, "rootfs")
                val stats = RootfsProvisioner.extractTarGz(tar, rootfs)
                RootfsProvisioner.applyGuestOverlay(applicationContext, rootfs)
                appendLog(
                    "Bootstrap OK: files=${stats.files} dirs=${stats.dirs} " +
                        "symlinks=${stats.symlinks} hardlinksConverted=${stats.hardlinksConverted} " +
                        "skipped=${stats.skippedSpecial}",
                )
            }
                .onFailure { appendLog("Bootstrap FAIL: ${it.message}") }
        }
    }

    private fun runInPty(shellCmd: String): Pair<Int, String> {
        val rootfs = File(filesDir, "rootfs")
        val ipcTmp = File(filesDir, "guest-tmp").apply { mkdirs() }
        val argv =
            listOf(
                backend.traceboxFile.absolutePath,
                "-r",
                rootfs.absolutePath,
                "-l",
                backend.loaderFile.absolutePath,
                "-0",
                "--anon-exec",
                "-b",
                "${ipcTmp.absolutePath}:/tmp",
                "--",
                "/bin/sh",
                "-c",
                shellCmd,
            )
        val env = mapOf("PATH" to GUEST_PATH, "HOME" to "/root", "TERM" to "xterm-256color")
        val session =
            GuestPtyNative.spawn(argv, env, cols = PTY_COLS, rows = PTY_ROWS)
                ?: return -1 to "GuestPtyNative.spawn returned null"
        return session.use {
            val sb = StringBuilder()
            val buf = ByteArray(PTY_BUF_BYTES)
            try {
                while (true) {
                    val n = it.inputStream.read(buf)
                    if (n <= 0) break
                    sb.append(String(buf, 0, n, Charsets.UTF_8))
                }
            } catch (_: IOException) {
                // EIO on PTY master EOF is expected once slave closes.
            }
            val code = it.waitForExit()
            val out = sb.toString()
            appendLog("pty[$shellCmd] exit=$code out=${out.trim().replace("\n", " | ")}")
            code to out
        }
    }

    companion object {
        private const val TAG = "Caracal"
        const val GUEST_PATH = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
        private const val PADDING_SIDE = 36
        private const val PADDING_TOP = 48
        private const val TITLE_TEXT_SIZE_SP = 22f
        private const val LOG_TEXT_SIZE_SP = 13f
        private const val BANNER_TEXT_SIZE_SP = 12f
        private const val BANNER_PAD_H = 20
        private const val BANNER_PAD_V = 12
        private const val BANNER_BG_COLOR = "#664D03"
        private const val PTY_COLS = 80
        private const val PTY_ROWS = 24
        private const val PTY_BUF_BYTES = 4096
    }
}
