package dev.caracal.app

import android.content.Context
import android.content.Intent
import android.util.Log
import dev.caracal.backend.tracebox.RootfsProvisioner
import dev.caracal.backend.tracebox.TraceboxBackend
import dev.caracal.protocol.CaracalHostNative
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.TimeUnit

data class StoreOpResult(
    val success: Boolean,
    val exitCode: Int,
    val message: String,
)

class AppStoreManager(
    private val context: Context,
    private val backend: TraceboxBackend,
) {
    private val appContext = context.applicationContext
    private val rootfsDir = File(appContext.filesDir, "rootfs")

    fun isRootfsReady(): Boolean = File(rootfsDir, "etc/debian_version").isFile

    fun readDebianVersion(): String {
        val verFile = File(rootfsDir, "etc/debian_version")
        return if (verFile.isFile) {
            runCatching { verFile.readText(Charsets.UTF_8).trim() }.getOrDefault("13").ifEmpty { "13" }
        } else {
            "13"
        }
    }

    fun updatePackages(onOutput: (String) -> Unit = {}): StoreOpResult {
        if (!isRootfsReady()) {
            return StoreOpResult(
                success = false,
                exitCode = -1,
                message = "Debian 13 environment is not initialized yet.",
            )
        }
        onOutput("Updating APT package index...")
        val exitCode =
            StoreRuntime.runRootfsShell(
                backend,
                rootfsDir,
                "DEBIAN_FRONTEND=noninteractive /usr/bin/apt-get update",
                emptyList(),
                emptyMap(),
                onOutput,
            )
        val msg =
            if (exitCode == 0) {
                "Package index updated"
            } else {
                "apt-get update failed (exit=$exitCode)"
            }
        return StoreOpResult(success = exitCode == 0, exitCode = exitCode, message = msg)
    }

    fun detectInstalledPackages(hostArch: HostArchitecture = HostArchitecture.detect()): Set<String> =
        detectInstalledPackages(rootfsDir, hostArch)

    fun installApp(
        app: CatalogManager.CatalogApp,
        hostArch: HostArchitecture = HostArchitecture.detect(),
        onOutput: (String) -> Unit = {},
    ): StoreOpResult {
        val guard = preflightFailure(app, hostArch)
        return guard ?: runInstall(app.resolveFor(hostArch), onOutput)
    }

    fun uninstallApp(
        app: CatalogManager.CatalogApp,
        hostArch: HostArchitecture = HostArchitecture.detect(),
        onOutput: (String) -> Unit = {},
    ): StoreOpResult {
        val guard = preflightFailure(app, hostArch)
        return guard ?: runUninstall(app.resolveFor(hostArch), onOutput)
    }

    fun launchApp(
        app: CatalogManager.CatalogApp,
        hostArch: HostArchitecture = HostArchitecture.detect(),
        onOutput: (String) -> Unit = {},
    ): StoreOpResult {
        val guard = preflightFailure(app, hostArch)
        val sessionDir = CaracalHostService.sessionDir(appContext).apply { mkdirs() }
        val xdgDir = CaracalHostService.xdgDir(appContext).apply { mkdirs() }
        return when {
            guard != null -> guard
            !StoreRuntime.ensureBrokerAndCompositor(
                appContext,
                backend,
                rootfsDir,
                sessionDir,
                xdgDir,
                onOutput,
            ) -> StoreOpResult(success = false, exitCode = -1, message = "Compositor failed to connect")
            else -> {
                val spec = app.resolveFor(hostArch)
                val env =
                    mapOf(
                        "CARACAL_HOST_DIR" to GUEST_SESSION_DIR,
                        "XDG_RUNTIME_DIR" to GUEST_XDG_DIR,
                        "WAYLAND_DISPLAY" to "wayland-0",
                        "LD_LIBRARY_PATH" to "/usr/local/lib",
                        "CARACAL_QUIRK_PROFILE" to app.quirkProfile,
                    )
                val binds =
                    listOf(sessionDir.absolutePath to GUEST_SESSION_DIR, xdgDir.absolutePath to GUEST_XDG_DIR)
                onOutput("Launching ${app.name} (${hostArch.catalogArch}): ${spec.exec}")
                StoreRuntime.startDetachedShell(
                    backend,
                    rootfsDir,
                    spec.exec,
                    binds,
                    env,
                    onOutput,
                    "app_${app.id}",
                )
                StoreOpResult(success = true, exitCode = 0, message = "Launched ${app.name}")
            }
        }
    }

    private fun preflightFailure(app: CatalogManager.CatalogApp, hostArch: HostArchitecture): StoreOpResult? =
        when {
            !app.supports(hostArch) ->
                StoreOpResult(
                    success = false,
                    exitCode = -1,
                    message = "${app.name} does not support ${hostArch.displayLabel}",
                )
            !isRootfsReady() ->
                StoreOpResult(
                    success = false,
                    exitCode = -1,
                    message = "Debian 13 rootfs not ready. Return to Home and tap Bootstrap first.",
                )
            else -> null
        }

    private fun runInstall(spec: CatalogManager.ResolvedAppSpec, onOutput: (String) -> Unit): StoreOpResult =
        try {
            if (spec.debUrl != null) {
                StoreRuntime.installFromDebUrl(appContext, backend, rootfsDir, spec, onOutput)
            } else {
                StoreRuntime.installViaApt(backend, rootfsDir, spec, onOutput)
            }
        } catch (e: IOException) {
            onOutput("Install error: ${e.message}")
            StoreOpResult(success = false, exitCode = -1, message = "Install failed: ${e.message}")
        } catch (e: InterruptedException) {
            Thread.currentThread().interrupt()
            StoreOpResult(success = false, exitCode = -1, message = "Install interrupted")
        }

    private fun runUninstall(
        spec: CatalogManager.ResolvedAppSpec,
        onOutput: (String) -> Unit,
    ): StoreOpResult {
        val pkgArgs = spec.packages.joinToString(" ") { shellQuote(it) }
        val cmd = "DEBIAN_FRONTEND=noninteractive /usr/bin/apt-get remove -y -- $pkgArgs"
        onOutput("Removing ${spec.app.name} (${spec.hostArch.catalogArch})...")
        val exitCode = StoreRuntime.runRootfsShell(backend, rootfsDir, cmd, emptyList(), emptyMap(), onOutput)
        val msg = if (exitCode == 0) "Removed ${spec.app.name}" else "apt-get remove failed (exit=$exitCode)"
        return StoreOpResult(success = exitCode == 0, exitCode = exitCode, message = msg)
    }

    companion object {
        private const val TAG = "CaracalStore"
        internal const val GUEST_STAGE_DIR = "/tmp/store-install"
        internal const val GUEST_SESSION_DIR = "/run/caracal-host/session"
        internal const val GUEST_XDG_DIR = "/run/xdg"

        fun detectInstalledPackages(
            rootfs: File,
            hostArch: HostArchitecture = HostArchitecture.detect(),
        ): Set<String> {
            val statusFile = File(rootfs, "var/lib/dpkg/status")
            if (!statusFile.isFile) return emptySet()
            return try {
                parseDpkgStatus(statusFile.readText(Charsets.UTF_8), hostArch)
            } catch (e: IOException) {
                Log.w(TAG, "Unable to read dpkg status: ${e.message}")
                emptySet()
            }
        }

        fun parseDpkgStatus(statusText: String, hostArch: HostArchitecture): Set<String> {
            val installed = LinkedHashSet<String>()
            var pkg = ""
            var status = ""
            var arch = ""

            fun flush() {
                if (
                    pkg.isNotEmpty() &&
                        status == "install ok installed" &&
                        hostArch.matchesDebianPackageArch(arch)
                ) {
                    installed.add(pkg)
                }
                pkg = ""
                status = ""
                arch = ""
            }

            for (line in statusText.lineSequence()) {
                when {
                    line.isBlank() -> flush()
                    line.startsWith("Package:") -> pkg = line.substringAfter(':').trim()
                    line.startsWith("Status:") -> status = line.substringAfter(':').trim()
                    line.startsWith("Architecture:") -> arch = line.substringAfter(':').trim()
                }
            }
            flush()
            return installed
        }

        fun isInstalled(
            app: CatalogManager.CatalogApp,
            installedPackages: Set<String>,
            hostArch: HostArchitecture,
        ): Boolean {
            if (!app.supports(hostArch)) return false
            val spec = app.resolveFor(hostArch)
            return if (spec.debUrl != null) {
                spec.packages.firstOrNull()?.let { it in installedPackages } ?: false
            } else {
                spec.packages.isNotEmpty() && spec.packages.all { it in installedPackages }
            }
        }

        fun buildShortcutLaunchIntent(context: Context, appId: String): Intent =
            Intent(context, AppStoreActivity::class.java).apply {
                action = Intent.ACTION_VIEW
                putExtra(AppStoreActivity.EXTRA_LAUNCH_APP_ID, appId)
            }

        internal fun shellQuote(arg: String): String = "'${arg.replace("'", "'\"'\"'")}'"
    }
}

private object StoreRuntime {
    private const val OP_TIMEOUT_SECONDS = 300L
    private const val COMPOSITOR_TIMEOUT_MS = 5_000L
    private const val POLL_MS = 50L
    private const val CONNECT_TIMEOUT_MS = 20_000
    private const val READ_TIMEOUT_MS = 120_000
    private const val HTTP_OK_START = 200
    private const val HTTP_OK_END = 299

    fun installViaApt(
        backend: TraceboxBackend,
        rootfsDir: File,
        spec: CatalogManager.ResolvedAppSpec,
        onOutput: (String) -> Unit,
    ): StoreOpResult {
        val pkgArgs = spec.packages.joinToString(" ") { AppStoreManager.shellQuote(it) }
        val archOpt = AppStoreManager.shellQuote("APT::Architecture=${spec.hostArch.debianArch}")
        val cmd =
            "DEBIAN_FRONTEND=noninteractive /usr/bin/apt-get update && " +
                "DEBIAN_FRONTEND=noninteractive /usr/bin/apt-get install -y -o $archOpt -- $pkgArgs"
        val pkgs = spec.packages.joinToString(" ")
        onOutput("Installing ${spec.app.name} via APT (${spec.hostArch.debianArch}): $pkgs")
        val exitCode = runRootfsShell(backend, rootfsDir, cmd, emptyList(), emptyMap(), onOutput)
        val msg =
            if (exitCode == 0) {
                "Installed ${spec.app.name} (${spec.hostArch.catalogArch})"
            } else {
                "apt-get install failed (exit=$exitCode)"
            }
        return StoreOpResult(success = exitCode == 0, exitCode = exitCode, message = msg)
    }

    fun installFromDebUrl(
        appContext: Context,
        backend: TraceboxBackend,
        rootfsDir: File,
        spec: CatalogManager.ResolvedAppSpec,
        onOutput: (String) -> Unit,
    ): StoreOpResult {
        val debUrl = requireNotNull(spec.debUrl)
        val stageDir = File(appContext.filesDir, "tmp/store-install").apply { mkdirs() }
        val debFile = File(stageDir, "${spec.app.id}-${spec.hostArch.catalogArch}.deb")
        return try {
            onOutput("Downloading ${spec.app.name} (${spec.hostArch.catalogArch})...")
            downloadDeb(debUrl, debFile)
            val guestDeb = "${AppStoreManager.GUEST_STAGE_DIR}/${debFile.name}"
            val archOpt = AppStoreManager.shellQuote("APT::Architecture=${spec.hostArch.debianArch}")
            val cmd =
                "DEBIAN_FRONTEND=noninteractive /usr/bin/apt-get update && " +
                    "DEBIAN_FRONTEND=noninteractive /usr/bin/apt-get install -y " +
                    "-o $archOpt ${AppStoreManager.shellQuote(guestDeb)}"
            val binds = listOf(stageDir.absolutePath to AppStoreManager.GUEST_STAGE_DIR)
            onOutput("Installing ${debFile.name} via apt-get...")
            val exitCode = runRootfsShell(backend, rootfsDir, cmd, binds, emptyMap(), onOutput)
            val msg =
                if (exitCode == 0) {
                    "Installed ${spec.app.name} (${spec.hostArch.catalogArch})"
                } else {
                    ".deb install failed (exit=$exitCode)"
                }
            StoreOpResult(success = exitCode == 0, exitCode = exitCode, message = msg)
        } finally {
            debFile.delete()
        }
    }

    fun ensureBrokerAndCompositor(
        appContext: Context,
        backend: TraceboxBackend,
        rootfsDir: File,
        sessionDir: File,
        xdgDir: File,
        onOutput: (String) -> Unit,
    ): Boolean {
        val ctrlSock = File(sessionDir, "ctrl.sock")
        CaracalHostService.start(appContext)
        val brokerReady =
            awaitCondition(COMPOSITOR_TIMEOUT_MS) { ctrlSock.exists() && CaracalHostService.isRunning() }
        var compBin =
            listOf("/usr/local/bin/caracal-compositor", "/usr/bin/caracal-compositor").firstOrNull {
                File(rootfsDir, it.removePrefix("/")).exists()
            }
        if (compBin == null) {
            runCatching { RootfsProvisioner.applyGuestOverlay(appContext, rootfsDir) }
            compBin =
                listOf("/usr/local/bin/caracal-compositor", "/usr/bin/caracal-compositor").firstOrNull {
                    File(rootfsDir, it.removePrefix("/")).exists()
                }
        }
        return when {
            !brokerReady -> false
            CaracalHostNative.nativeIsCtrlConnected() -> true
            compBin == null -> {
                onOutput("Missing caracal-compositor in rootfs")
                false
            }
            else -> {
                val binds =
                    listOf(
                        sessionDir.absolutePath to AppStoreManager.GUEST_SESSION_DIR,
                        xdgDir.absolutePath to AppStoreManager.GUEST_XDG_DIR,
                    )
                val env =
                    mapOf(
                        "CARACAL_HOST_DIR" to AppStoreManager.GUEST_SESSION_DIR,
                        "XDG_RUNTIME_DIR" to AppStoreManager.GUEST_XDG_DIR,
                        "WAYLAND_DISPLAY" to "wayland-0",
                        "LD_LIBRARY_PATH" to "/usr/local/lib",
                    )
                startDetachedShell(backend, rootfsDir, "exec $compBin", binds, env, onOutput, "compositor")
                awaitCondition(COMPOSITOR_TIMEOUT_MS) { CaracalHostNative.nativeIsCtrlConnected() }
            }
        }
    }

    fun runRootfsShell(
        backend: TraceboxBackend,
        rootfsDir: File,
        command: String,
        binds: List<Pair<String, String>>,
        extraEnv: Map<String, String>,
        onOutput: (String) -> Unit,
    ): Int {
        val proc = buildTraceboxProcess(backend, rootfsDir, command, binds, extraEnv).start()
        proc.inputStream.bufferedReader().useLines { lines -> lines.forEach { onOutput(it) } }
        val exited = proc.waitFor(OP_TIMEOUT_SECONDS, TimeUnit.SECONDS)
        if (!exited) proc.destroyForcibly()
        return if (exited) proc.exitValue() else -1
    }

    fun startDetachedShell(
        backend: TraceboxBackend,
        rootfsDir: File,
        command: String,
        binds: List<Pair<String, String>>,
        extraEnv: Map<String, String>,
        onOutput: (String) -> Unit,
        prefix: String,
    ): Process =
        buildTraceboxProcess(backend, rootfsDir, command, binds, extraEnv).start().also { proc ->
            Thread {
                runCatching {
                    proc.inputStream.bufferedReader().useLines { lines ->
                        lines.forEach { onOutput("$prefix: $it") }
                    }
                }
            }
                .apply {
                    isDaemon = true
                    start()
                }
        }

    private fun downloadDeb(urlString: String, target: File) {
        val conn =
            (URL(urlString).openConnection() as HttpURLConnection).apply {
                instanceFollowRedirects = true
                connectTimeout = CONNECT_TIMEOUT_MS
                readTimeout = READ_TIMEOUT_MS
            }
        try {
            val code = conn.responseCode
            if (code !in HTTP_OK_START..HTTP_OK_END) {
                throw IOException("HTTP $code downloading $urlString")
            }
            conn.inputStream.use { input ->
                FileOutputStream(target).use { output -> input.copyTo(output) }
            }
        } finally {
            conn.disconnect()
        }
    }

    private fun buildTraceboxProcess(
        backend: TraceboxBackend,
        rootfsDir: File,
        command: String,
        binds: List<Pair<String, String>>,
        extraEnv: Map<String, String>,
    ): ProcessBuilder {
        val args =
            ArrayList<String>().apply {
                add(backend.traceboxFile.absolutePath)
                add("-r")
                add(rootfsDir.absolutePath)
                add("-l")
                add(backend.loaderFile.absolutePath)
                add("-0")
                add("--anon-exec")
                for ((host, guest) in binds) {
                    add("-b")
                    add("$host:$guest")
                }
                add("--")
                add("/bin/sh")
                add("-c")
                add(command)
            }
        val pb =
            ProcessBuilder(args)
                .redirectInput(ProcessBuilder.Redirect.from(File("/dev/null")))
                .redirectErrorStream(true)
        pb.environment().putAll(mapOf("PATH" to MainActivity.GUEST_PATH, "HOME" to "/root") + extraEnv)
        return pb
    }

    private fun awaitCondition(timeoutMs: Long, predicate: () -> Boolean): Boolean {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadline) {
            if (predicate()) return true
            Thread.sleep(POLL_MS)
        }
        return predicate()
    }
}
