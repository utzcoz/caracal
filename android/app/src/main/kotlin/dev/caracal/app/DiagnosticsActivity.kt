package dev.caracal.app

import android.app.Activity
import android.content.Intent
import android.os.Bundle
import android.util.Log
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.automirrored.rounded.Send
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Terminal
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.caracal.backend.api.BackendTier
import dev.caracal.backend.api.SpawnSpec
import dev.caracal.backend.tracebox.TraceboxBackend
import dev.caracal.protocol.GuestPtyNative
import java.io.File
import java.io.IOException
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors

internal fun hasAutostartIntent(
    intent: Intent?,
    debugBuild: Boolean = BuildConfig.DEBUG,
): Boolean {
    if (!debugBuild || intent == null) return false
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
    debugBuild: Boolean = BuildConfig.DEBUG,
) {
    if (!debugBuild) return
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
        intent.getBooleanExtra("autostart_gpu_test", false) -> {
            val bench =
                GpuBenchConfig(
                    frames = intent.getIntExtra("bench_frames", 0),
                    width = intent.getIntExtra("bench_width", GpuIsolationDemoRunner.DEFAULT_BENCH_WIDTH),
                    height = intent.getIntExtra("bench_height", GpuIsolationDemoRunner.DEFAULT_BENCH_HEIGHT),
                )
            executor.execute { GpuIsolationDemoRunner(ctx, backend, appendLog).run(bench) }
        }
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

class DiagnosticsActivity : ComponentActivity() {
    private val executor = Executors.newSingleThreadExecutor()
    private lateinit var backend: TraceboxBackend
    private val logLines = mutableStateListOf<String>()
    private var themeMode by mutableStateOf(AppThemeMode.SYSTEM)
    private var dynamicColor by mutableStateOf(false)

    private val exportBundleLauncher =
        registerForActivityResult(ActivityResultContracts.CreateDocument("application/gzip")) { uri ->
            if (uri != null) {
                DiagnosticsBundleExporter.exportAsync(
                    this,
                    backend,
                    executor,
                    uri,
                    logLines.toList(),
                    ::appendLog,
                )
            }
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        backend = TraceboxBackend(applicationContext)

        val caps = backend.probeCapabilities()
        appendLog(
            "probe: available=${caps.available} abi=${caps.abi} " +
                "pageSize=${caps.pageSizeBytes} landlockAbi=${caps.landlockAbi} note=${caps.note}",
        )

        themeMode = CaracalPreferences.getThemeMode(this)
        dynamicColor = CaracalPreferences.isDynamicColorEnabled(this)
        setContent {
            val darkTheme = resolveDarkTheme(themeMode, isSystemInDarkTheme())
            SyncSystemBars(this, darkTheme)
            CaracalExpressiveTheme(darkTheme = darkTheme, dynamicColor = dynamicColor) {
                val adaptiveState = rememberCaracalAdaptiveState()
                DiagnosticsScreen(
                    adaptiveState = adaptiveState,
                    logLines = logLines,
                    onBack = ::finish,
                    onClearLog = { logLines.clear() },
                    onExportBundle = {
                        runCatching {
                            exportBundleLauncher.launch(DiagnosticsBundleExporter.BUNDLE_FILE_NAME)
                        }
                    },
                    onRunShowcase = { runShowcase() },
                    onRunSelfTest = { runSelfTest() },
                    onRunCompositor = { runCompositorDemo() },
                    onRunGpu = { runGpuTest() },
                    onRunBridges = { runBridgesTest() },
                    onRunBackends = { runBackendsTest() },
                    onRunPty = { cmd ->
                        executor.execute {
                            val preferred = CapabilityPreferences.getPreferredBackendTier(applicationContext)
                            val selected = BackendSelector(applicationContext).selectBest(preferred)
                            if (selected.tier == BackendTier.AVF || selected.tier == BackendTier.ROOT_NS) {
                                val rootfs = File(filesDir, "rootfs").absolutePath
                                val spec =
                                    SpawnSpec(
                                        rootfsPath = rootfs,
                                        command = listOf("/bin/sh", "-c", cmd),
                                        fakeRoot = true,
                                    )
                                val res = selected.runCommand(spec)
                                appendLog("[backend=${selected.tier.name}] exit=${res.exitCode}")
                                if (res.output.isNotBlank()) appendLog(res.output.trimEnd())
                            } else {
                                runGuestPtyCommand(this, backend, cmd, ::appendLog)
                            }
                        }
                    },
                )
            }
        }
    }

    override fun onResume() {
        super.onResume()
        themeMode = CaracalPreferences.getThemeMode(this)
        dynamicColor = CaracalPreferences.isDynamicColorEnabled(this)
    }

    override fun onDestroy() {
        executor.shutdownNow()
        super.onDestroy()
    }

    private fun runShowcase() {
        val ptyFn: (String) -> Pair<Int, String> = { cmd ->
            runGuestPtyCommand(this, backend, cmd, ::appendLog)
        }
        executor.execute { FullShowcaseRunner(this, backend, ::appendLog, ptyFn).run() }
    }

    private fun runSelfTest() {
        val ctx = applicationContext
        val ptyFn: (String) -> Pair<Int, String> = { cmd ->
            runGuestPtyCommand(this, backend, cmd, ::appendLog)
        }
        executor.execute { SelfTestRunner(ctx, backend, ::appendLog, ptyFn).run() }
    }

    private fun runCompositorDemo() {
        val ctx = applicationContext
        executor.execute { CompositorDemoRunner(ctx, backend, ::appendLog).run() }
    }

    private fun runGpuTest() {
        val ctx = applicationContext
        executor.execute { GpuIsolationDemoRunner(ctx, backend, ::appendLog).run() }
    }

    private fun runBridgesTest() {
        val ctx = applicationContext
        executor.execute { BridgesDemoRunner(ctx, backend, ::appendLog).run() }
    }

    private fun runBackendsTest() {
        val ctx = applicationContext
        executor.execute { BackendsDemoRunner(ctx, ::appendLog).run() }
    }

    private fun appendLog(line: String) {
        Log.i(TAG, line)
        runOnUiThread { logLines.add(line) }
    }

    companion object {
        private const val TAG = "CaracalDiag"
    }
}

@Composable
private fun DiagnosticsScreen(
    adaptiveState: CaracalAdaptiveState,
    logLines: List<String>,
    onBack: () -> Unit,
    onClearLog: () -> Unit,
    onExportBundle: () -> Unit,
    onRunShowcase: () -> Unit,
    onRunSelfTest: () -> Unit,
    onRunCompositor: () -> Unit,
    onRunGpu: () -> Unit,
    onRunBridges: () -> Unit,
    onRunBackends: () -> Unit,
    onRunPty: (String) -> Unit,
) {
    var commandText by remember { mutableStateOf("") }
    val logScrollState = rememberScrollState()
    val useTwoPane = adaptiveState.widthClass == AdaptiveWidthClass.EXPANDED

    LaunchedEffect(logLines.size) {
        logScrollState.animateScrollTo(logScrollState.maxValue)
    }

    val controlsCard: @Composable (Modifier) -> Unit = { mod ->
        Surface(
            modifier = mod.fillMaxWidth(),
            shape = RoundedCornerShape(24.dp),
            color = MaterialTheme.colorScheme.surfaceContainer,
        ) {
            Column(
                modifier = Modifier.padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Text(
                    text = stringResource(R.string.diag_checks_header),
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.primary,
                )
                Button(
                    onClick = onRunShowcase,
                    modifier = Modifier.fillMaxWidth(),
                    shape = CircleShape,
                ) {
                    Icon(
                        imageVector = Icons.Rounded.PlayArrow,
                        contentDescription = null,
                        modifier = Modifier.size(18.dp),
                    )
                    Spacer(modifier = Modifier.width(6.dp))
                    Text(
                        text = stringResource(R.string.diag_btn_full),
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    FilledTonalButton(onClick = onRunSelfTest, shape = CircleShape) {
                        Text(
                            text = stringResource(R.string.diag_btn_selftest),
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    FilledTonalButton(onClick = onRunCompositor, shape = CircleShape) {
                        Text(
                            text = stringResource(R.string.diag_btn_compositor),
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    FilledTonalButton(onClick = onRunGpu, shape = CircleShape) {
                        Text(
                            text = stringResource(R.string.diag_btn_gpu),
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    FilledTonalButton(onClick = onRunBridges, shape = CircleShape) {
                        Text(
                            text = stringResource(R.string.diag_btn_bridges),
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    FilledTonalButton(onClick = onRunBackends, shape = CircleShape) {
                        Text(
                            text = stringResource(R.string.diag_btn_backends),
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
        }
    }

    val commandBar: @Composable () -> Unit = {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            OutlinedTextField(
                value = commandText,
                onValueChange = { commandText = it },
                modifier = Modifier.weight(1f),
                singleLine = true,
                shape = CircleShape,
                placeholder = {
                    Text(
                        text = stringResource(R.string.diag_cmd_placeholder),
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                },
                leadingIcon = {
                    Icon(imageVector = Icons.Rounded.Terminal, contentDescription = null)
                },
            )
            Button(
                onClick = {
                    val trimmed = commandText.trim()
                    if (trimmed.isNotEmpty()) onRunPty(trimmed)
                },
                shape = CircleShape,
            ) {
                Icon(
                    imageVector = Icons.AutoMirrored.Rounded.Send,
                    contentDescription = null,
                    modifier = Modifier.size(18.dp),
                )
                Spacer(modifier = Modifier.width(6.dp))
                Text(
                    text = stringResource(R.string.action_run),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }

    val consolePane: @Composable (Modifier) -> Unit = { mod ->
        Surface(
            modifier = mod.fillMaxWidth(),
            shape = RoundedCornerShape(20.dp),
            color = MaterialTheme.colorScheme.surfaceContainerLowest,
        ) {
            SelectionContainer {
                Text(
                    text =
                        if (logLines.isEmpty()) {
                            stringResource(R.string.diag_log_empty)
                        } else {
                            logLines.joinToString("\n")
                        },
                    style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.verticalScroll(logScrollState).padding(16.dp),
                )
            }
        }
    }

    Scaffold(
        containerColor = MaterialTheme.colorScheme.background,
        contentWindowInsets = WindowInsets.safeDrawing,
    ) { innerPadding ->
        Column(
            modifier =
                Modifier.fillMaxSize()
                    .padding(innerPadding)
                    .consumeWindowInsets(innerPadding)
                    .padding(horizontal = 20.dp, vertical = 16.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                IconButton(onClick = onBack) {
                    Icon(
                        imageVector = Icons.AutoMirrored.Rounded.ArrowBack,
                        contentDescription = stringResource(R.string.licenses_back_cd),
                    )
                }
                Text(
                    text = stringResource(R.string.diag_title),
                    style = MaterialTheme.typography.titleLarge,
                    color = MaterialTheme.colorScheme.onBackground,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                FilledTonalIconButton(onClick = onExportBundle) {
                    Icon(
                        imageVector = Icons.Rounded.Download,
                        contentDescription = stringResource(R.string.diag_export_cd),
                    )
                }
                FilledTonalIconButton(onClick = onClearLog) {
                    Icon(
                        imageVector = Icons.Rounded.Delete,
                        contentDescription = stringResource(R.string.diag_clear_cd),
                    )
                }
            }

            if (useTwoPane) {
                Row(
                    modifier =
                        Modifier.fillMaxSize().widthIn(max = 1240.dp).align(Alignment.CenterHorizontally),
                    horizontalArrangement = Arrangement.spacedBy(16.dp),
                ) {
                    controlsCard(
                        Modifier.weight(0.42f).fillMaxHeight().verticalScroll(rememberScrollState()),
                    )
                    Column(
                        modifier = Modifier.weight(0.58f).fillMaxHeight(),
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        commandBar()
                        consolePane(Modifier.weight(1f))
                    }
                }
            } else {
                controlsCard(Modifier)
                commandBar()
                consolePane(Modifier.weight(1f))
            }
        }
    }
}
