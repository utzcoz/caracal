package dev.caracal.app

import android.app.Activity
import android.content.Intent
import android.graphics.Color
import android.graphics.Typeface
import android.os.Bundle
import android.util.Log
import android.view.Gravity
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import dev.caracal.backend.tracebox.TraceboxBackend
import dev.caracal.protocol.GuestPtyNative
import java.io.File
import java.io.IOException
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors

internal fun hasAutostartIntent(intent: Intent?): Boolean {
    if (intent == null) return false
    val keys =
        listOf(
            "autostart_media_capture",
            "autostart_showcase_test",
            "autostart_external_display_test",
            "autostart_selftest",
            "autostart_compositor_test",
            "autostart_gpu_test",
            "autostart_bridges_test",
            "autostart_backends_test",
        )
    return keys.any { intent.getBooleanExtra(it, false) }
}

internal fun dispatchAutostartIntent(
    activity: Activity,
    backend: TraceboxBackend,
    executor: ExecutorService,
    appendLog: (String) -> Unit,
    runInPty: (String) -> Pair<Int, String>,
) {
    val intent = activity.intent ?: return
    val ctx = activity.applicationContext
    when {
        intent.getBooleanExtra("autostart_media_capture", false) ->
            executor.execute { MediaCaptureRunner(activity, backend, appendLog).run(intent) }
        intent.getBooleanExtra("autostart_showcase_test", false) ->
            executor.execute { FullShowcaseRunner(activity, backend, appendLog, runInPty).run() }
        intent.getBooleanExtra("autostart_external_display_test", false) ->
            executor.execute { ExternalDisplayShowcaseRunner(activity, backend, appendLog).run() }
        intent.getBooleanExtra("autostart_selftest", false) ->
            executor.execute { SelfTestRunner(ctx, backend, appendLog, runInPty).run() }
        intent.getBooleanExtra("autostart_compositor_test", false) ->
            executor.execute { CompositorDemoRunner(ctx, backend, appendLog).run() }
        intent.getBooleanExtra("autostart_gpu_test", false) ->
            executor.execute { GpuIsolationDemoRunner(ctx, backend, appendLog).run() }
        intent.getBooleanExtra("autostart_bridges_test", false) ->
            executor.execute { BridgesDemoRunner(ctx, backend, appendLog).run() }
        intent.getBooleanExtra("autostart_backends_test", false) ->
            executor.execute { BackendsDemoRunner(ctx, appendLog).run() }
    }
}

internal fun runGuestPtyCommand(
    activity: Activity,
    backend: TraceboxBackend,
    shellCmd: String,
    appendLog: (String) -> Unit,
): Pair<Int, String> {
    val rootfs = File(activity.filesDir, "rootfs")
    val ipcTmp = File(activity.filesDir, "guest-tmp").apply { mkdirs() }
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
    val env = mapOf("PATH" to MainActivity.GUEST_PATH, "HOME" to "/root", "TERM" to "xterm-256color")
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

private const val PTY_COLS = 80
private const val PTY_ROWS = 24
private const val PTY_BUF_BYTES = 4096

class DiagnosticsActivity : Activity() {
    private val executor = Executors.newSingleThreadExecutor()
    private lateinit var backend: TraceboxBackend
    private lateinit var logView: TextView
    private lateinit var cmdInput: EditText

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        backend = TraceboxBackend(applicationContext)
        val root = buildLayout()
        CaracalUiTokens.applySystemBarInsets(root)
        setContentView(root)

        val caps = backend.probeCapabilities()
        appendLog(
            "probe: available=${caps.available} abi=${caps.abi} " +
                "pageSize=${caps.pageSizeBytes} landlockAbi=${caps.landlockAbi} note=${caps.note}",
        )
    }

    override fun onDestroy() {
        executor.shutdownNow()
        super.onDestroy()
    }

    private fun buildLayout(): LinearLayout {
        val header =
            LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                addView(
                    TextView(this@DiagnosticsActivity).apply {
                        text = "Developer Diagnostics"
                        textSize = TITLE_SP
                        setTypeface(null, Typeface.BOLD)
                        setTextColor(Color.parseColor(CaracalUiTokens.COLOR_TEXT_PRIMARY))
                    },
                    LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f),
                )
                addView(
                    CaracalUiTokens.chip(this@DiagnosticsActivity, "Back", CaracalUiTokens.COLOR_SURFACE)
                        .apply { setOnClickListener { finish() } },
                )
            }
        logView = AppStoreViews.buildLogPanel(this)
        val root =
            LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                setBackgroundColor(Color.parseColor(CaracalUiTokens.COLOR_BG))
                setPadding(PAD_H, PAD_TOP, PAD_H, PAD_BOTTOM)
                addView(header)
                addView(buildActionButtons(), matchWrapTop(GAP_MD))
                addView(buildPtyRow(), matchWrapTop(GAP_MD))
                addView(
                    ScrollView(this@DiagnosticsActivity).apply { addView(logView) },
                    LinearLayout.LayoutParams(-1, 0, 1f).apply { topMargin = GAP_MD },
                )
            }
        return root
    }

    private fun buildActionButtons(): LinearLayout {
        val ctx = applicationContext
        val ptyFn: (String) -> Pair<Int, String> = { cmd ->
            runGuestPtyCommand(this, backend, cmd, ::appendLog)
        }
        return LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            addView(
                CaracalUiTokens.primaryButton(this@DiagnosticsActivity, "Run Full Core Showcase") {
                    executor.execute {
                        FullShowcaseRunner(this@DiagnosticsActivity, backend, ::appendLog, ptyFn).run()
                    }
                },
            )
            addView(
                CaracalUiTokens.secondaryButton(this@DiagnosticsActivity, "Run Guest Self-Test") {
                    executor.execute { SelfTestRunner(ctx, backend, ::appendLog, ptyFn).run() }
                },
                matchWrapTop(GAP_SM),
            )
            addView(
                CaracalUiTokens.secondaryButton(this@DiagnosticsActivity, "Launch Compositor Demo") {
                    executor.execute { CompositorDemoRunner(ctx, backend, ::appendLog).run() }
                },
                matchWrapTop(GAP_SM),
            )
            addView(
                CaracalUiTokens.secondaryButton(this@DiagnosticsActivity, "Run GPU & Slots Test") {
                    executor.execute { GpuIsolationDemoRunner(ctx, backend, ::appendLog).run() }
                },
                matchWrapTop(GAP_SM),
            )
            addView(
                CaracalUiTokens.secondaryButton(this@DiagnosticsActivity, "Run Host Bridges Test") {
                    executor.execute { BridgesDemoRunner(ctx, backend, ::appendLog).run() }
                },
                matchWrapTop(GAP_SM),
            )
            addView(
                CaracalUiTokens.secondaryButton(this@DiagnosticsActivity, "Run Backends & Security Test") {
                    executor.execute { BackendsDemoRunner(ctx, ::appendLog).run() }
                },
                matchWrapTop(GAP_SM),
            )
        }
    }

    private fun buildPtyRow(): LinearLayout {
        cmdInput =
            EditText(this).apply {
                hint = "Guest command (e.g. uname -a)"
                setSingleLine(true)
                setTextColor(Color.parseColor(CaracalUiTokens.COLOR_TEXT_PRIMARY))
                setHintTextColor(Color.parseColor(CaracalUiTokens.COLOR_TEXT_MUTED))
                background =
                    CaracalUiTokens.roundedBg(CaracalUiTokens.COLOR_CARD, CaracalUiTokens.RADIUS_INPUT)
                setPadding(PAD_INPUT_H, PAD_INPUT_V, PAD_INPUT_H, PAD_INPUT_V)
            }
        val runBtn =
            CaracalUiTokens.primaryButton(this, "Run PTY") {
                val cmd = cmdInput.text.toString().trim()
                if (cmd.isNotEmpty()) {
                    executor.execute { runGuestPtyCommand(this, backend, cmd, ::appendLog) }
                }
            }
        return LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            addView(cmdInput, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
            addView(
                runBtn,
                LinearLayout.LayoutParams(
                        LinearLayout.LayoutParams.WRAP_CONTENT,
                        LinearLayout.LayoutParams.WRAP_CONTENT,
                    )
                    .apply { leftMargin = GAP_SM },
            )
        }
    }

    private fun appendLog(line: String) {
        Log.i(TAG, line)
        runOnUiThread { logView.append("$line\n") }
    }

    companion object {
        private const val TAG = "CaracalDiag"
        private const val TITLE_SP = 20f
        private const val PAD_H = 32
        private const val PAD_TOP = 28
        private const val PAD_BOTTOM = 28
        private const val PAD_INPUT_H = 22
        private const val PAD_INPUT_V = 16
        private const val GAP_SM = 12
        private const val GAP_MD = 16

        private fun matchWrapTop(topMarginPx: Int): LinearLayout.LayoutParams =
            LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.MATCH_PARENT,
                    LinearLayout.LayoutParams.WRAP_CONTENT,
                )
                .apply { topMargin = topMarginPx }
    }
}
