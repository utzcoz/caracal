package dev.caracal.app

import android.content.Context
import android.content.Intent
import android.system.ErrnoException
import android.system.Os
import android.system.OsConstants
import android.util.Log
import dev.caracal.backend.tracebox.HostDnsResolver
import dev.caracal.backend.tracebox.RootfsProvisioner
import dev.caracal.backend.tracebox.RootfsSlotManager
import dev.caracal.backend.tracebox.SubsystemMigrator
import dev.caracal.backend.tracebox.TraceboxBackend
import dev.caracal.protocol.CaracalHostNative
import java.io.File
import java.io.IOException
import java.util.concurrent.TimeUnit

data class StoreOpResult(
    val success: Boolean,
    val exitCode: Int,
    val message: String,
)

data class SystemUpdateInfo(
    val upgradableCount: Int,
    val packageNames: List<String>,
    val summary: String,
    val availableAppUpdate: AppUpdateManifest? = null,
)

class AppStoreManager(
    private val context: Context,
    private val backend: TraceboxBackend,
) {
    private val appContext = context.applicationContext
    private val rootfsDir = File(appContext.filesDir, "rootfs")
    private val env = StoreEnvironment(appContext, backend, rootfsDir)

    fun isRootfsReady(): Boolean = File(rootfsDir, "etc/debian_version").isFile

    fun readDebianVersion(): String {
        val verFile = File(rootfsDir, "etc/debian_version")
        return if (verFile.isFile) {
            runCatching { verFile.readText(Charsets.UTF_8).trim() }.getOrDefault("13").ifEmpty { "13" }
        } else {
            "13"
        }
    }

    fun readSchemaVersion(): Int = SubsystemMigrator.readSchemaVersion(rootfsDir)

    fun updatePackages(onOutput: (String) -> Unit = {}): StoreOpResult =
        if (!isRootfsReady()) {
            StoreRuntime.notReadyResult(env)
        } else {
            StorePackages.updateIndex(env, onOutput)
        }

    fun checkSystemUpdates(onOutput: (String) -> Unit = {}): SystemUpdateInfo =
        if (!isRootfsReady()) {
            SystemUpdateInfo(0, emptyList(), appContext.getString(R.string.store_op_not_ready))
        } else {
            StorePackages.checkSystemUpdates(env, onOutput)
        }

    fun upgradeSystemPackages(onOutput: (String) -> Unit = {}): StoreOpResult =
        if (!isRootfsReady()) {
            StoreRuntime.notReadyResult(env)
        } else {
            StorePackages.upgradeSystemPackages(env, onOutput)
        }

    fun repairPackages(onOutput: (String) -> Unit = {}): StoreOpResult =
        if (!isRootfsReady()) {
            StoreRuntime.notReadyResult(env)
        } else {
            SubsystemRepairHelper.runRepairPackages(env.appContext) { cmd ->
                StoreRuntime.runRootfsShell(env, ShellLaunchSpec(cmd), onOutput)
            }
        }

    fun detectInstalledPackages(hostArch: HostArchitecture = HostArchitecture.detect()): Set<String> =
        detectInstalledPackages(rootfsDir, hostArch)

    fun installApp(
        app: CatalogManager.CatalogApp,
        hostArch: HostArchitecture = HostArchitecture.detect(),
        onOutput: (String) -> Unit = {},
    ): StoreOpResult =
        StoreRuntime.preflightFailure(env, isRootfsReady(), app, hostArch)
            ?: StorePackages.runInstall(env, app.resolveFor(hostArch), onOutput)

    fun uninstallApp(
        app: CatalogManager.CatalogApp,
        hostArch: HostArchitecture = HostArchitecture.detect(),
        onOutput: (String) -> Unit = {},
    ): StoreOpResult =
        StoreRuntime.preflightFailure(env, isRootfsReady(), app, hostArch)
            ?: StorePackages.runUninstall(env, app.resolveFor(hostArch), onOutput)

    fun launchApp(
        app: CatalogManager.CatalogApp,
        hostArch: HostArchitecture = HostArchitecture.detect(),
        onOutput: (String) -> Unit = {},
        launchDisplayId: Int? = null,
        extraArgs: List<String> = emptyList(),
    ): StoreOpResult {
        val guard = StoreRuntime.preflightFailure(env, isRootfsReady(), app, hostArch)
        val sessionDir = CaracalHostService.sessionDir(appContext).apply { mkdirs() }
        val xdgDir = CaracalHostService.xdgDir(appContext).apply { mkdirs() }
        if (launchDisplayId != null) {
            CaracalHostService.setTargetDisplayId(launchDisplayId)
        }
        return when {
            guard != null -> guard
            !StoreRuntime.ensureBrokerAndCompositor(env, sessionDir, xdgDir, onOutput) ->
                StoreOpResult(
                    success = false,
                    exitCode = -1,
                    message = appContext.getString(R.string.store_op_compositor_failed),
                )
            else -> {
                syncHostDisplayMetrics(resolveLaunchDisplayId(launchDisplayId))
                StoreRuntime.launchDesktopApp(env, xdgDir, app, hostArch, onOutput, extraArgs)
            }
        }
    }

    companion object {
        private const val TAG = "CaracalStore"
        internal const val NPM_PKG_PREFIX = "npm:"
        internal const val ARCHIVE_PKG_PREFIX = "archive:"
        internal const val GUEST_STAGE_DIR = "/tmp/store-install"
        internal const val GUEST_SESSION_DIR = "/run/caracal-host/session"
        internal const val GUEST_CAPS_DIR = "/run/caracal-host/caps"
        internal const val GUEST_XDG_DIR = "/run/user/1000"

        internal fun normalizeNpmPackageName(pkgSpec: String): String {
            val trimmed = pkgSpec.trim()
            val versionIdx =
                if (trimmed.startsWith("@")) {
                    val slashIdx = trimmed.indexOf('/')
                    if (slashIdx >= 0) trimmed.indexOf('@', startIndex = slashIdx + 1) else -1
                } else {
                    trimmed.indexOf('@')
                }
            return if (versionIdx > 0) trimmed.substring(0, versionIdx) else trimmed
        }

        internal fun detectInstalledNpmPackages(rootfs: File): Set<String> {
            val nodeModulesDir = File(rootfs, "usr/local/lib/node_modules")
            val entries = nodeModulesDir.listFiles() ?: return emptySet()
            val installed = LinkedHashSet<String>()
            for (entry in entries.filter { it.isDirectory && !it.name.startsWith(".") }) {
                if (entry.name.startsWith("@")) {
                    entry
                        .listFiles()
                        .orEmpty()
                        .filter { it.isDirectory && File(it, "package.json").isFile }
                        .forEach { sub -> installed.add("$NPM_PKG_PREFIX${entry.name}/${sub.name}") }
                } else if (File(entry, "package.json").isFile) {
                    installed.add("$NPM_PKG_PREFIX${entry.name}")
                }
            }
            return installed
        }

        internal fun detectInstalledArchiveApps(rootfs: File): Set<String> {
            val optDir = File(rootfs, StoreArchivePackages.OPT_CARACAL_REL)
            val entries = optDir.listFiles() ?: return emptySet()
            return entries
                .filter { it.isDirectory && File(it, StoreArchivePackages.INSTALLED_MARKER).isFile }
                .map { "$ARCHIVE_PKG_PREFIX${it.name}" }
                .toCollection(LinkedHashSet())
        }

        fun detectInstalledPackages(
            rootfs: File,
            hostArch: HostArchitecture = HostArchitecture.detect(),
        ): Set<String> {
            val statusFile = File(rootfs, "var/lib/dpkg/status")
            val dpkgPackages =
                if (statusFile.isFile) {
                    try {
                        parseDpkgStatus(statusFile.readText(Charsets.UTF_8), hostArch)
                    } catch (e: IOException) {
                        Log.w(TAG, "Unable to read dpkg status: ${e.message}")
                        emptySet()
                    }
                } else {
                    emptySet()
                }
            val extraPackages = detectInstalledNpmPackages(rootfs) + detectInstalledArchiveApps(rootfs)
            return if (extraPackages.isEmpty()) dpkgPackages else dpkgPackages + extraPackages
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

        internal fun parseUpgradablePackages(simulationOutput: String): List<String> =
            simulationOutput
                .lineSequence()
                .filter { it.startsWith("Inst ") }
                .map { it.removePrefix("Inst ").substringBefore(' ').trim() }
                .filter { it.isNotEmpty() }
                .distinct()
                .toList()

        fun isInstalled(
            app: CatalogManager.CatalogApp,
            installedPackages: Set<String>,
            hostArch: HostArchitecture,
        ): Boolean {
            if (!app.supports(hostArch)) return false
            val spec = app.resolveFor(hostArch)
            return when {
                spec.archiveUrl != null -> "$ARCHIVE_PKG_PREFIX${app.id}" in installedPackages
                spec.npmPackage != null ->
                    "$NPM_PKG_PREFIX${normalizeNpmPackageName(spec.npmPackage)}" in installedPackages
                spec.debUrl != null -> spec.packages.firstOrNull()?.let { it in installedPackages } ?: false
                else -> spec.packages.isNotEmpty() && spec.packages.all { it in installedPackages }
            }
        }

        fun buildShortcutLaunchIntent(context: Context, appId: String): Intent =
            Intent(context, AppStoreActivity::class.java).apply {
                action = Intent.ACTION_VIEW
                putExtra(AppStoreActivity.EXTRA_LAUNCH_APP_ID, appId)
            }

        fun stopCompositor(context: Context) {
            CompositorLifecycle.stop(
                CaracalHostService.sessionDir(context),
                CaracalHostService.xdgDir(context),
            )
        }

        internal fun activeGpuSummary(): String = runCatching {
            CompositorLifecycle.gpuBridge?.getSummary().orEmpty()
        }
            .getOrDefault("")

        internal fun shellQuote(arg: String): String = "'${arg.replace("'", "'\"'\"'")}'"
    }
}

internal enum class TraceboxPersona {
    ADMIN,
    COMPOSITOR,
    USER,
}

internal data class StoreEnvironment(
    val appContext: Context,
    val backend: TraceboxBackend,
    val rootfsDir: File,
)

internal data class ShellLaunchSpec(
    val command: String,
    val binds: List<Pair<String, String>> = emptyList(),
    val extraEnv: Map<String, String> = emptyMap(),
    val persona: TraceboxPersona = TraceboxPersona.ADMIN,
)

internal object CompositorLifecycle {
    const val PID_FILE = "compositor.pid"
    private const val TERM_WAIT_MS = 300L
    private const val POLL_MS = 50L
    private val SYSV_IPC_PREFIXES =
        listOf("caracal_semkey_", "caracal_semid_", "caracal_shmkey_", "caracal_shmid_")
    val lock = Any()
    @Volatile var process: Process? = null
    @Volatile var gpuBridge: CaracalGpuBridge? = null
    @Volatile var slotManager: SlotManager? = null

    fun pruneStaleSysvIpcFiles(rootfsDir: File) {
        val shmDir = File(rootfsDir, "dev/shm")
        shmDir.listFiles()?.forEach { file ->
            if (file.isFile && SYSV_IPC_PREFIXES.any { file.name.startsWith(it) }) {
                file.delete()
            }
        }
    }

    fun stop(sessionDir: File, xdgDir: File) {
        synchronized(lock) {
            slotManager?.unbindAll()
            gpuBridge?.unbind()
            gpuBridge = null
            process?.destroyForcibly()
            process = null
            val pidFile = File(sessionDir, PID_FILE)
            val savedPid = runCatching {
                pidFile.takeIf { it.isFile }?.readText(Charsets.UTF_8)?.trim()?.toIntOrNull()
            }
                .getOrNull()
            if (savedPid != null && savedPid > 0 && savedPid != Os.getpid()) {
                terminatePid(savedPid)
            }
            stopOrphans()
            pidFile.delete()
            File(sessionDir, "x11-ime.sock").delete()
            File(xdgDir, "wayland-0").delete()
            File(xdgDir, "wayland-0.lock").delete()
        }
    }

    private fun stopOrphans() {
        val selfPid = Os.getpid()
        val entries = File("/proc").listFiles() ?: return
        entries.forEach { entry ->
            val pid = entry.name.toIntOrNull()
            if (pid != null && pid > 0 && pid != selfPid) {
                val cmdline = readCmdline(entry)
                if (ORPHAN_CMDLINE_MARKERS.any { cmdline.contains(it) }) {
                    terminatePid(pid)
                }
            }
        }
    }

    private val ORPHAN_CMDLINE_MARKERS =
        listOf(
            "caracal-compositor",
            "caracal-audio-fwd",
            "caracal-xdg-portal",
            "caracal.pa",
            "unix:path=/run/user/1000/bus",
        )

    private fun readCmdline(procEntry: File): String =
        try {
            File(procEntry, "cmdline").takeIf { it.canRead() }?.readText(Charsets.UTF_8).orEmpty()
        } catch (_: IOException) {
            ""
        } catch (_: SecurityException) {
            ""
        }

    private fun terminatePid(pid: Int) {
        try {
            Os.kill(pid, OsConstants.SIGTERM)
        } catch (_: ErrnoException) {
            return
        }
        val deadline = System.currentTimeMillis() + TERM_WAIT_MS
        while (System.currentTimeMillis() < deadline && isPidAlive(pid)) {
            Thread.sleep(POLL_MS)
        }
        if (isPidAlive(pid)) {
            try {
                Os.kill(pid, OsConstants.SIGKILL)
            } catch (_: ErrnoException) {
                // Process already exited before SIGKILL arrived.
            }
        }
    }

    private fun isPidAlive(pid: Int): Boolean =
        try {
            Os.kill(pid, 0)
            true
        } catch (_: ErrnoException) {
            false
        }
}

private const val GUEST_PULSE_SERVER_VALUE = "unix:/run/user/1000/pulse/native"

private fun launchSpecInSlotOrFallback(
    env: StoreEnvironment,
    spec: ShellLaunchSpec,
    app: CatalogManager.CatalogApp,
    onOutput: (String) -> Unit,
) {
    val manager =
        synchronized(CompositorLifecycle.lock) {
            CompositorLifecycle.slotManager
                ?: SlotManager(env.appContext.applicationContext).also {
                    CompositorLifecycle.slotManager = it
                }
        }
    val slotId = manager.allocateSlot()
    val pb = StoreProcessBuilder.build(env, spec)
    val launchedInSlot =
        manager.launchInSlot(
            slotId = slotId,
            argv = pb.command(),
            env = pb.environment(),
            workDir = pb.directory() ?: env.appContext.filesDir,
            logPrefix = "app_${app.id}",
        )
    if (launchedInSlot) {
        onOutput("Launched ${app.name} in :slot_$slotId (pid=${manager.getSlotPid(slotId)})")
    } else {
        StoreRuntime.startDetachedShell(env, spec, onOutput, "app_${app.id}")
    }
}

private fun buildDesktopBaseEnv(quirkProfile: String): Map<String, String> =
    mapOf(
        "XDG_RUNTIME_DIR" to AppStoreManager.GUEST_XDG_DIR,
        "WAYLAND_DISPLAY" to "wayland-0",
        "CARACAL_CAPS_DIR" to AppStoreManager.GUEST_CAPS_DIR,
        "GDK_BACKEND" to "wayland",
        "QT_QPA_PLATFORM" to "wayland",
        "QT_QPA_PLATFORMTHEME" to "kde",
        "QT_STYLE_OVERRIDE" to "breeze",
        "XDG_CURRENT_DESKTOP" to "KDE",
        "XDG_SESSION_DESKTOP" to "KDE",
        "XDG_SESSION_TYPE" to "wayland",
        "KDE_SESSION_VERSION" to "6",
        "SDL_VIDEODRIVER" to "wayland",
        "SAL_USE_VCLPLUGIN" to "qt6",
        "XDG_CONFIG_HOME" to "${SubsystemMigrator.DEFAULT_HOME}/.config",
        "XDG_CACHE_HOME" to "${SubsystemMigrator.DEFAULT_HOME}/.cache",
        "XDG_DATA_HOME" to "${SubsystemMigrator.DEFAULT_HOME}/.local/share",
        "PULSE_SERVER" to GUEST_PULSE_SERVER_VALUE,
        "CARACAL_QUIRK_PROFILE" to quirkProfile,
    )

private fun writeGuestThemeFile(context: Context, xdgDir: File) {
    val value = if (isDarkThemeActive(context)) "dark\n" else "light\n"
    runCatching {
        xdgDir.mkdirs()
        val target = File(xdgDir, "caracal-theme")
        val tmp = File(xdgDir, "caracal-theme.tmp")
        tmp.writeText(value, Charsets.UTF_8)
        tmp.setReadable(true, true)
        if (!tmp.renameTo(target)) {
            target.writeText(value, Charsets.UTF_8)
            target.setReadable(true, true)
            tmp.delete()
        }
    }
}

internal object StoreRuntime {
    private const val OP_TIMEOUT_SECONDS = 1800L
    private const val FAILURE_TAIL_LINES = 12
    private const val COMPOSITOR_TIMEOUT_MS = 5_000L
    private const val XWAYLAND_TIMEOUT_MS = 2_500L
    private const val POLL_MS = 50L
    private const val GUEST_PULSE_SERVER = "unix:/run/user/1000/pulse/native"

    fun notReadyResult(env: StoreEnvironment): StoreOpResult =
        StoreOpResult(
            success = false,
            exitCode = -1,
            message = env.appContext.getString(R.string.store_op_not_ready),
        )

    fun preflightFailure(
        env: StoreEnvironment,
        rootfsReady: Boolean,
        app: CatalogManager.CatalogApp,
        hostArch: HostArchitecture,
    ): StoreOpResult? =
        when {
            !app.supports(hostArch) ->
                StoreOpResult(
                    success = false,
                    exitCode = -1,
                    message =
                        env.appContext.getString(
                            R.string.store_op_not_supported,
                            app.name,
                            hostArch.displayLabel,
                        ),
                )
            !rootfsReady -> notReadyResult(env)
            else -> null
        }

    fun ensureBrokerAndCompositor(
        env: StoreEnvironment,
        sessionDir: File,
        xdgDir: File,
        onOutput: (String) -> Unit,
    ): Boolean {
        val ctrlSock = File(sessionDir, "ctrl.sock")
        CaracalHostService.start(env.appContext)
        val brokerReady =
            awaitCondition(COMPOSITOR_TIMEOUT_MS) { ctrlSock.exists() && CaracalHostService.isRunning() }
        val compBin = findOrRestoreCompositor(env)
        return synchronized(CompositorLifecycle.lock) {
            when {
                !brokerReady -> false
                CaracalHostNative.nativeIsCtrlConnected() -> true
                compBin == null -> {
                    onOutput("Missing caracal-compositor in rootfs")
                    false
                }
                else -> launchCompositorProcess(env, sessionDir, xdgDir, compBin, onOutput)
            }
        }
    }

    private fun launchCompositorProcess(
        env: StoreEnvironment,
        sessionDir: File,
        xdgDir: File,
        compBin: String,
        onOutput: (String) -> Unit,
    ): Boolean {
        ensureGuestRuntimeDirs(env.rootfsDir)
        CompositorLifecycle.stop(sessionDir, xdgDir)
        CompositorLifecycle.pruneStaleSysvIpcFiles(env.rootfsDir)
        ensureGpuBridge(env, onOutput)
        val xwaylandPresent = File(env.rootfsDir, "usr/bin/Xwayland").isFile
        val audioBridgeAvailable = isAudioBridgeAvailable(env.rootfsDir)
        val sharedDbusAvailable = File(env.rootfsDir, "usr/bin/dbus-daemon").isFile
        val portalDaemonAvailable =
            sharedDbusAvailable && File(env.rootfsDir, "usr/local/bin/caracal-xdg-portal").isFile
        val capsDir = File(env.appContext.filesDir, "run/caps").apply { mkdirs() }
        writeGuestThemeFile(env.appContext, xdgDir)
        val venusSocketPresent = File(capsDir, "venus.sock").exists()
        val orgPolicy = EnterprisePolicyManager.readPolicy(env.appContext)
        val useTurnip = GpuDriverPolicy.resolveUseTurnip(env.appContext, env.rootfsDir, orgPolicy)
        val binds = buildList {
            add(sessionDir.absolutePath to AppStoreManager.GUEST_SESSION_DIR)
            add(xdgDir.absolutePath to AppStoreManager.GUEST_XDG_DIR)
            for (name in listOf("portal.sock", "venus.sock")) {
                val sock = File(capsDir, name)
                if (sock.exists()) add(sock.absolutePath to "${AppStoreManager.GUEST_CAPS_DIR}/$name")
            }
            addAll(GpuDriverPolicy.resolveKgslBind(useTurnip))
        }
        val pidPath = "${AppStoreManager.GUEST_SESSION_DIR}/${CompositorLifecycle.PID_FILE}"
        val hasVulkanIcd = MesaPackManager.hasHardwareVulkanIcd(env.rootfsDir, useTurnip)
        val compositorEnv = buildMap {
            put("CARACAL_HOST_DIR", AppStoreManager.GUEST_SESSION_DIR)
            put("XDG_RUNTIME_DIR", AppStoreManager.GUEST_XDG_DIR)
            put("CARACAL_CAPS_DIR", AppStoreManager.GUEST_CAPS_DIR)
            put("WAYLAND_DISPLAY", "wayland-0")
            put("PULSE_SERVER", GUEST_PULSE_SERVER)
            put("CARACAL_PRESENT_SWAPCHAIN", "1")
            resolveCompositorXkbLayout(env.appContext)?.let { put("CARACAL_XKB_LAYOUT", it) }
            putAll(MesaPackManager.resolveMesaGpuEnv(env.rootfsDir, useTurnip, venusSocketPresent))
            if (xwaylandPresent) {
                put("CARACAL_XWAYLAND", "1")
                if (hasVulkanIcd) put("CARACAL_XWAYLAND_GLAMOR", "1")
            }
        }
        val command =
            buildCompositorLaunchCommand(
                pidPath,
                compBin,
                audioBridgeAvailable,
                sharedDbusAvailable,
                portalDaemonAvailable,
            )
        val spec = ShellLaunchSpec(command, binds, compositorEnv, persona = TraceboxPersona.COMPOSITOR)
        CompositorLifecycle.process = startDetachedShell(env, spec, onOutput, "compositor")
        val connected = awaitCondition(COMPOSITOR_TIMEOUT_MS) { CaracalHostNative.nativeIsCtrlConnected() }
        if (connected && xwaylandPresent) {
            awaitCondition(XWAYLAND_TIMEOUT_MS) { File(env.rootfsDir, "tmp/.X11-unix/X1").exists() }
        }
        return connected
    }

    fun launchDesktopApp(
        env: StoreEnvironment,
        xdgDir: File,
        app: CatalogManager.CatalogApp,
        hostArch: HostArchitecture,
        onOutput: (String) -> Unit,
        extraArgs: List<String> = emptyList(),
    ): StoreOpResult {
        ensureGuestRuntimeDirs(env.rootfsDir)
        writeGuestThemeFile(env.appContext, xdgDir)
        val capsDir = File(env.appContext.filesDir, "run/caps").apply { mkdirs() }
        val resolved = app.resolveFor(hostArch)
        val orgPolicy = EnterprisePolicyManager.readPolicy(env.appContext)
        val useTurnip = GpuDriverPolicy.resolveUseTurnip(env.appContext, env.rootfsDir, orgPolicy)
        val hasVulkanIcd = MesaPackManager.hasHardwareVulkanIcd(env.rootfsDir, useTurnip)
        val xwaylandPresent = File(env.rootfsDir, "usr/bin/Xwayland").isFile
        val venusSocketPresent = File(capsDir, "venus.sock").exists()
        val mesaEnv = MesaPackManager.resolveMesaGpuEnv(env.rootfsDir, useTurnip, venusSocketPresent)
        val effectiveExec =
            resolveEffectiveLaunchExec(
                resolved.exec,
                app.quirkProfile,
                hasVulkanIcd,
                extraArgs,
                hasXwayland = xwaylandPresent,
            )
        val capBinds = resolveOrgCapabilityBinds(env.appContext, capsDir, orgPolicy)
        val binds =
            listOf(xdgDir.absolutePath to AppStoreManager.GUEST_XDG_DIR) +
                capBinds +
                GpuDriverPolicy.resolveKgslBind(useTurnip) +
                resolveSharedFolderBinds(CapabilityPreferences.getSharedFolders(env.appContext))
        val spec =
            ShellLaunchSpec(
                command =
                    buildGuestLaunchCommand(
                        exec = effectiveExec,
                        mesaLibDir = mesaEnv["CARACAL_MESA_LIB_DIR"],
                    ),
                binds = binds,
                extraEnv =
                    buildDesktopBaseEnv(app.quirkProfile) +
                        resolveGuestLocaleEnv(env.appContext) +
                        resolveQuirkLaunchEnv(
                            app.quirkProfile,
                            env.rootfsDir,
                            useTurnip,
                            exec = resolved.exec,
                            venusSocketPresent = venusSocketPresent,
                        ),
                persona = TraceboxPersona.USER,
            )
        onOutput("Launching ${app.name} (${hostArch.catalogArch}): $effectiveExec")
        launchSpecInSlotOrFallback(env, spec, app, onOutput)
        return StoreOpResult(
            success = true,
            exitCode = 0,
            message = env.appContext.getString(R.string.store_op_launched, app.name),
        )
    }

    fun runRootfsShell(env: StoreEnvironment, spec: ShellLaunchSpec, onOutput: (String) -> Unit): Int {
        val proc = StoreProcessBuilder.build(env, spec).start()
        val tail = ArrayDeque<String>(FAILURE_TAIL_LINES)
        proc.inputStream.bufferedReader().useLines { lines ->
            lines.forEach { line ->
                if (tail.size >= FAILURE_TAIL_LINES) tail.removeFirst()
                tail.addLast(line)
                onOutput(line)
            }
        }
        val exited = proc.waitFor(OP_TIMEOUT_SECONDS, TimeUnit.SECONDS)
        if (!exited) proc.destroyForcibly()
        val exitCode = if (exited) proc.exitValue() else -1
        if (exitCode != 0 && tail.isNotEmpty()) {
            Log.w(TAG_STORE, "Shell command failed (exit=$exitCode):\n${tail.joinToString("\n")}")
        }
        return exitCode
    }

    private const val TAG_STORE = "CaracalStore"

    fun startDetachedShell(
        env: StoreEnvironment,
        spec: ShellLaunchSpec,
        onOutput: (String) -> Unit,
        prefix: String,
    ): Process =
        StoreProcessBuilder.build(env, spec).start().also { proc ->
            Thread {
                runCatching {
                    proc.inputStream.bufferedReader().useLines { lines ->
                        lines.forEach { line ->
                            val formatted = "$prefix: $line"
                            Log.i(TAG_STORE, formatted)
                            onOutput(formatted)
                        }
                    }
                }
            }
                .apply {
                    isDaemon = true
                    start()
                }
        }

    private fun findOrRestoreCompositor(env: StoreEnvironment): String? {
        val candidates = listOf("/usr/local/bin/caracal-compositor", "/usr/bin/caracal-compositor")
        val existing = candidates.firstOrNull { File(env.rootfsDir, it.removePrefix("/")).exists() }
        if (existing != null) return existing
        runCatching { RootfsProvisioner.applyGuestOverlay(env.appContext, env.rootfsDir) }
        return candidates.firstOrNull { File(env.rootfsDir, it.removePrefix("/")).exists() }
    }

    private fun ensureGpuBridge(env: StoreEnvironment, onOutput: (String) -> Unit) {
        File(env.appContext.filesDir, "run/caps").mkdirs()
        if (CompositorLifecycle.gpuBridge == null) {
            val bridge = CaracalGpuBridge(env.appContext) { onOutput(it) }
            if (bridge.bind()) {
                CompositorLifecycle.gpuBridge = bridge
                bridge.awaitConnected(COMPOSITOR_TIMEOUT_MS)
            }
        }
    }

    private fun ensureGuestRuntimeDirs(rootfsDir: File) {
        File(rootfsDir, SubsystemMigrator.DEFAULT_HOME.removePrefix("/")).mkdirs()
        File(rootfsDir, "tmp/.X11-unix").mkdirs()
        File(rootfsDir, "dev/shm").mkdirs()
        if (File(rootfsDir, "var/lib").isDirectory) {
            File(rootfsDir, "var/lib/xkb").mkdirs()
        }
        File(rootfsDir, "usr/local/share/fonts/android").mkdirs()
        File(rootfsDir, "run/caracal-host/caps").mkdirs()
        File(rootfsDir, "run/caracal-host/proc").mkdirs()
        File(rootfsDir, "mnt/android").mkdirs()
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

internal fun buildGuestLaunchCommand(
    exec: String,
    workDir: String = SubsystemMigrator.DEFAULT_HOME,
    mesaLibDir: String? = null,
): String {
    val qDir = AppStoreManager.shellQuote(workDir)
    val qExec = AppStoreManager.shellQuote(exec)
    val libPath = if (mesaLibDir.isNullOrBlank()) "/usr/local/lib" else "$mesaLibDir:/usr/local/lib"
    val ldVars = "LD_LIBRARY_PATH=$libPath"
    return "cd $qDir 2>/dev/null || cd /; export PWD=\$(pwd) $ldVars; " +
        "[ -f /etc/profile.d/caracal-locale.sh ] && . /etc/profile.d/caracal-locale.sh; " +
        "if [ -z \"\${DBUS_SESSION_BUS_ADDRESS:-}\" ] && [ -S /run/user/1000/bus ]; then " +
        "export DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus; fi; " +
        "if [ -z \"\${DBUS_SESSION_BUS_ADDRESS:-}\" ] && " +
        "command -v dbus-run-session >/dev/null 2>&1; then " +
        "exec dbus-run-session -- /bin/sh -c $qExec; fi; $exec"
}

internal fun resolveCapabilityBinds(
    capsDir: File,
    cameraEnabled: Boolean,
    usbEnabled: Boolean,
    elevateEnabled: Boolean = false,
): List<Pair<String, String>> = buildList {
    val allowed = buildList {
        add("gpu.sock")
        add("venus.sock")
        add("portal.sock")
        if (cameraEnabled) add("camera.sock")
        if (usbEnabled) add("usb.sock")
        if (elevateEnabled) add("elevate.sock")
    }
    for (name in allowed) {
        val sock = File(capsDir, name)
        if (sock.exists()) {
            add(sock.absolutePath to "${AppStoreManager.GUEST_CAPS_DIR}/$name")
        }
    }
}

internal fun resolveSharedFolderBinds(mounts: List<SharedFolderMount>): List<Pair<String, String>> =
    mounts.mapNotNull { mount ->
        val host = File(mount.hostPath)
        if (host.exists()) {
            val suffix = if (mount.readOnly) ":ro" else ""
            val safeName = SafMountManager.sanitizeGuestFolderName(mount.guestName)
            host.absolutePath to "/mnt/android/$safeName$suffix"
        } else {
            null
        }
    }

internal fun isAudioBridgeAvailable(rootfsDir: File): Boolean =
    File(rootfsDir, "usr/bin/pulseaudio").isFile &&
        File(rootfsDir, "etc/pulse/caracal.pa").isFile &&
        File(rootfsDir, "usr/local/bin/caracal-audio-fwd").isFile

internal fun buildCompositorLaunchCommand(
    pidPath: String,
    compBin: String,
    audioBridgeAvailable: Boolean,
    sharedDbusAvailable: Boolean = false,
    portalDaemonAvailable: Boolean = false,
): String {
    val dbusSetup =
        if (sharedDbusAvailable) {
            "mkdir -p /run/user/1000; rm -f /run/user/1000/bus; " +
                "dbus-daemon --session --address=unix:path=/run/user/1000/bus --nofork " +
                ">/dev/null 2>&1 & "
        } else {
            ""
        }
    val portalSetup =
        if (portalDaemonAvailable) {
            "DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus " +
                "CARACAL_CAPS_DIR=/run/caracal-host/caps XDG_RUNTIME_DIR=/run/user/1000 " +
                "/usr/local/bin/caracal-xdg-portal >/dev/null 2>&1 & "
        } else {
            ""
        }
    val audioSetup =
        if (audioBridgeAvailable) {
            "mkdir -p /run/user/1000/pulse; " +
                "pulseaudio --exit-idle-time=-1 --disable-shm=yes --disallow-module-loading=yes " +
                "-n -F /etc/pulse/caracal.pa >/dev/null 2>&1 & " +
                "CARACAL_PULSE_DIR=/run/user/1000/pulse /usr/local/bin/caracal-audio-fwd " +
                ">/dev/null 2>&1 & "
        } else {
            ""
        }
    return "echo $$ > $pidPath; export LD_LIBRARY_PATH=/usr/local/lib; " +
        "$dbusSetup$portalSetup${audioSetup}exec $compBin"
}

internal fun syntheticProcFileSpecs(
    kernel: String,
    cpuCount: Int,
    bootEpochSec: Long,
): List<Triple<String, String, () -> String>> =
    listOf(
        Triple("proc-version", "/proc/version") {
            "Linux version $kernel-caracal (caracal@android) #1 SMP PREEMPT\n"
        },
        Triple("proc-stat", "/proc/stat") { buildSyntheticProcStat(cpuCount, bootEpochSec) },
        Triple("proc-loadavg", "/proc/loadavg") { "0.10 0.05 0.01 1/64 1\n" },
        Triple("proc-uptime", "/proc/uptime") { "100.00 100.00\n" },
        Triple("proc-inotify-max-watches", "/proc/sys/fs/inotify/max_user_watches") { "65536\n" },
    )

internal fun buildSyntheticProcStat(cpuCount: Int, bootEpochSec: Long): String {
    val count = cpuCount.coerceAtLeast(1)
    return buildString {
        append("cpu  100 0 50 10000 0 0 0 0 0 0\n")
        for (idx in 0 until count) {
            append("cpu$idx 100 0 50 10000 0 0 0 0 0 0\n")
        }
        append("intr 0\n")
        append("ctxt 0\n")
        append("btime $bootEpochSec\n")
        append("processes 1\n")
        append("procs_running 1\n")
        append("procs_blocked 0\n")
        append("softirq 0 0 0 0 0 0 0 0 0 0 0\n")
    }
}

private object StoreProcessBuilder {
    private const val USER_GROUPS = "1000,27,29,44,46"

    fun build(env: StoreEnvironment, spec: ShellLaunchSpec): ProcessBuilder {
        val allBinds =
            spec.binds +
                resolveExternalHomeBinds(env, spec.persona) +
                resolveDnsBinds(env) +
                resolveHostFontBinds() +
                resolveProcBinds(env) +
                resolveSysPciBinds(env)
        val args =
            ArrayList<String>().apply {
                add(env.backend.traceboxFile.absolutePath)
                add("-r")
                add(env.rootfsDir.absolutePath)
                add("-l")
                add(env.backend.loaderFile.absolutePath)
                addAll(personaFlags(spec.persona))
                if (
                    spec.persona == TraceboxPersona.USER &&
                        !CapabilityPreferences.isGuestNetworkEnabled(env.appContext)
                ) {
                    add("--no-net")
                }
                add("--anon-exec")
                for ((host, guest) in allBinds) {
                    add("-b")
                    add("$host:$guest")
                }
                add("--")
                add("/bin/sh")
                add("-c")
                add(spec.command)
            }
        val pb =
            ProcessBuilder(args)
                .redirectInput(ProcessBuilder.Redirect.from(File("/dev/null")))
                .redirectErrorStream(true)
        pb.environment().clear()
        pb.environment().putAll(personaBaseEnv(spec.persona) + spec.extraEnv)
        return pb
    }

    private fun resolveExternalHomeBinds(
        env: StoreEnvironment,
        persona: TraceboxPersona,
    ): List<Pair<String, String>> {
        if (!RootfsSlotManager.hasExternalHome(env.appContext.filesDir)) return emptyList()
        val extHome = RootfsSlotManager.resolveUserHomeDir(env.appContext.filesDir)
        val suffix = if (persona == TraceboxPersona.COMPOSITOR) ":ro" else ""
        return listOf(extHome.absolutePath to "${SubsystemMigrator.DEFAULT_HOME}$suffix")
    }

    private fun resolveDnsBinds(env: StoreEnvironment): List<Pair<String, String>> {
        if (!HostDnsResolver.shouldBindDynamicResolv(env.rootfsDir)) return emptyList()
        val hostResolv = File(env.appContext.filesDir, "run/resolv.conf")
        val resolvFile = HostDnsResolver.syncResolvConf(env.appContext, hostResolv)
        return listOf(resolvFile.absolutePath to "/etc/resolv.conf:ro")
    }

    private fun resolveHostFontBinds(): List<Pair<String, String>> {
        val hostFonts = File("/system/fonts")
        return if (hostFonts.isDirectory) {
            listOf(hostFonts.absolutePath to "/usr/local/share/fonts/android:ro")
        } else {
            emptyList()
        }
    }

    private fun resolveProcBinds(env: StoreEnvironment): List<Pair<String, String>> {
        val procDir = File(env.appContext.filesDir, "run/proc")
        procDir.mkdirs()
        val kernel = System.getProperty("os.version") ?: "6.1.0"
        val cpuCount = Runtime.getRuntime().availableProcessors().coerceAtLeast(1)
        val bootEpochSec = (System.currentTimeMillis() / MS_PER_SEC).coerceAtLeast(1L)
        val procFiles = syntheticProcFileSpecs(kernel, cpuCount, bootEpochSec)
        val fileBinds = procFiles.map { (name, guestPath, content) ->
            val file = File(procDir, name)
            if (!file.isFile || file.length() == 0L) {
                file.writeText(content())
                // Synthetic /proc files live inside the 0700 app dir and appear root-owned to guests.
                val mode =
                    OsConstants.S_IRUSR or OsConstants.S_IWUSR or OsConstants.S_IRGRP or OsConstants.S_IROTH
                runCatching { Os.chmod(file.absolutePath, mode) }
            }
            file.absolutePath to "$guestPath:ro"
        }
        return listOf(procDir.absolutePath to "/run/caracal-host/proc:ro") + fileBinds
    }

    private fun resolveSysPciBinds(env: StoreEnvironment): List<Pair<String, String>> {
        val sysPciDir = File(env.appContext.filesDir, "run/sys-pci")
        File(sysPciDir, "devices").mkdirs()
        return listOf(sysPciDir.absolutePath to "/sys/bus/pci:ro")
    }

    private const val MS_PER_SEC = 1000L

    private fun personaFlags(persona: TraceboxPersona): List<String> =
        when (persona) {
            TraceboxPersona.ADMIN -> listOf("-0", "--landlock-profile", "admin")
            TraceboxPersona.COMPOSITOR ->
                listOf(
                    "--uid",
                    SubsystemMigrator.DEFAULT_UID.toString(),
                    "--gid",
                    SubsystemMigrator.DEFAULT_UID.toString(),
                    "--landlock-profile",
                    "compositor",
                )
            TraceboxPersona.USER ->
                listOf(
                    "--uid",
                    SubsystemMigrator.DEFAULT_UID.toString(),
                    "--gid",
                    SubsystemMigrator.DEFAULT_UID.toString(),
                    "--groups",
                    USER_GROUPS,
                    "--landlock-profile",
                    "user",
                )
        }

    private fun personaBaseEnv(persona: TraceboxPersona): Map<String, String> =
        when (persona) {
            TraceboxPersona.ADMIN ->
                mapOf(
                    "PATH" to MainActivity.GUEST_PATH,
                    "HOME" to "/root",
                    "TMPDIR" to "/tmp",
                    "TEMP" to "/tmp",
                    "TMP" to "/tmp",
                    "XZ_OPT" to "-T1",
                    "ZSTD_NBTHREADS" to "1",
                )
            TraceboxPersona.COMPOSITOR,
            TraceboxPersona.USER ->
                mapOf(
                    "PATH" to MainActivity.GUEST_PATH,
                    "USER" to SubsystemMigrator.DEFAULT_USER,
                    "LOGNAME" to SubsystemMigrator.DEFAULT_USER,
                    "HOME" to SubsystemMigrator.DEFAULT_HOME,
                    "TMPDIR" to "/tmp",
                    "TEMP" to "/tmp",
                    "TMP" to "/tmp",
                )
        }
}

private object StoreNpmPackages {
    private val NPM_PKG_REGEX = Regex("^(@[a-z0-9._-]+/)?[a-z0-9._-]+(@[a-zA-Z0-9._-]+)?$")

    fun install(
        env: StoreEnvironment,
        spec: CatalogManager.ResolvedAppSpec,
        onOutput: (String) -> Unit,
    ): StoreOpResult {
        val npmPkg = requireNotNull(spec.npmPackage).trim()
        val policy = EnterprisePolicyManager.readPolicy(env.appContext)
        return when {
            policy.disableExternalDeb ->
                StoreOpResult(
                    success = false,
                    exitCode = -1,
                    message = env.appContext.getString(R.string.store_op_external_deb_blocked),
                )
            !NPM_PKG_REGEX.matches(npmPkg) ->
                StoreOpResult(
                    success = false,
                    exitCode = -1,
                    message =
                        env.appContext.getString(R.string.store_op_install_failed, "Invalid npm package"),
                )
            else -> runNpmInstallCommand(env, spec, npmPkg, onOutput)
        }
    }

    fun uninstallPackage(
        env: StoreEnvironment,
        spec: CatalogManager.ResolvedAppSpec,
        onOutput: (String) -> Unit,
    ): StoreOpResult {
        val cmd =
            if (spec.npmPackage != null) {
                val pkgName = AppStoreManager.normalizeNpmPackageName(spec.npmPackage)
                "/usr/bin/npm uninstall -g --prefix /usr/local -- ${AppStoreManager.shellQuote(pkgName)}"
            } else {
                val pkgArgs = spec.packages.joinToString(" ") { AppStoreManager.shellQuote(it) }
                "DEBIAN_FRONTEND=noninteractive /usr/bin/apt-get remove -y -- $pkgArgs"
            }
        onOutput("Removing ${spec.app.name} (${spec.hostArch.catalogArch})...")
        val exitCode = StoreRuntime.runRootfsShell(env, ShellLaunchSpec(cmd), onOutput)
        val msg =
            if (exitCode == 0) {
                env.appContext.getString(R.string.store_op_removed, spec.app.name)
            } else {
                env.appContext.getString(R.string.store_op_remove_failed, exitCode)
            }
        return StoreOpResult(success = exitCode == 0, exitCode = exitCode, message = msg)
    }

    private fun runNpmInstallCommand(
        env: StoreEnvironment,
        spec: CatalogManager.ResolvedAppSpec,
        npmPkg: String,
        onOutput: (String) -> Unit,
    ): StoreOpResult {
        val prereqs =
            (spec.packages + listOf("nodejs", "npm", "ca-certificates") + resolveExtraRuntimePackages(spec))
                .distinct()
        val pkgArgs = prereqs.joinToString(" ") { AppStoreManager.shellQuote(it) }
        val archOpt = AppStoreManager.shellQuote("APT::Architecture=${spec.hostArch.debianArch}")
        val qNpm = AppStoreManager.shellQuote(npmPkg)
        val cmd =
            "DEBIAN_FRONTEND=noninteractive /usr/bin/apt-get update && " +
                "DEBIAN_FRONTEND=noninteractive /usr/bin/apt-get install -y " +
                "--no-install-recommends -o $archOpt -- $pkgArgs && " +
                "mkdir -p /usr/local/lib/node_modules /usr/local/bin && " +
                "npm_config_cache=/tmp/caracal-npm-cache " +
                "/usr/bin/npm install -g --prefix /usr/local --no-audit --no-fund --foreground-scripts -- " +
                "$qNpm && " +
                "rm -rf /tmp/caracal-npm-cache"
        onOutput("Installing ${spec.app.name} via npm ($npmPkg)...")
        val exitCode = StoreRuntime.runRootfsShell(env, ShellLaunchSpec(cmd), onOutput)
        val msg =
            if (exitCode == 0) {
                env.appContext.getString(
                    R.string.store_op_installed,
                    spec.app.name,
                    spec.hostArch.catalogArch,
                )
            } else {
                env.appContext.getString(R.string.store_op_install_exit_failed, exitCode)
            }
        return StoreOpResult(success = exitCode == 0, exitCode = exitCode, message = msg)
    }
}

private object StorePackages {
    private const val CONNECT_TIMEOUT_MS = 20_000
    private const val READ_TIMEOUT_MS = 120_000

    fun updateIndex(env: StoreEnvironment, onOutput: (String) -> Unit): StoreOpResult {
        onOutput("Updating APT package index...")
        val cmd = "DEBIAN_FRONTEND=noninteractive /usr/bin/apt-get update"
        val exitCode = StoreRuntime.runRootfsShell(env, ShellLaunchSpec(cmd), onOutput)
        val msg =
            if (exitCode == 0) {
                env.appContext.getString(R.string.store_op_pkg_index_updated)
            } else {
                env.appContext.getString(R.string.store_op_apt_update_failed, exitCode)
            }
        return StoreOpResult(success = exitCode == 0, exitCode = exitCode, message = msg)
    }

    fun checkSystemUpdates(env: StoreEnvironment, onOutput: (String) -> Unit): SystemUpdateInfo {
        onOutput("Refreshing package lists...")
        val updateExit =
            StoreRuntime.runRootfsShell(
                env,
                ShellLaunchSpec("DEBIAN_FRONTEND=noninteractive /usr/bin/apt-get update"),
                onOutput,
            )
        val info =
            if (updateExit != 0) {
                SystemUpdateInfo(
                    0,
                    emptyList(),
                    env.appContext.getString(R.string.store_op_apt_update_failed, updateExit),
                )
            } else {
                val lines = ArrayList<String>()
                val simCmd = "/usr/bin/apt-get -s -o Debug::NoLocking=true upgrade"
                val simExit = StoreRuntime.runRootfsShell(env, ShellLaunchSpec(simCmd)) { lines.add(it) }
                if (simExit != 0) {
                    SystemUpdateInfo(
                        0,
                        emptyList(),
                        env.appContext.getString(R.string.store_op_update_check_failed, simExit),
                    )
                } else {
                    val packages = AppStoreManager.parseUpgradablePackages(lines.joinToString("\n"))
                    val summary =
                        when (packages.size) {
                            0 -> env.appContext.getString(R.string.store_op_sys_up_to_date)
                            else ->
                                env.appContext.resources.getQuantityString(
                                    R.plurals.store_op_pkg_update,
                                    packages.size,
                                    packages.size,
                                )
                        }
                    onOutput(summary)
                    SystemUpdateInfo(packages.size, packages, summary)
                }
            }
        return info
    }

    private fun needsDpkgRecovery(rootfsDir: File): Boolean {
        val hasUpdates = File(rootfsDir, "var/lib/dpkg/updates").listFiles().orEmpty().isNotEmpty()
        val statusFile = File(rootfsDir, "var/lib/dpkg/status")
        return when {
            hasUpdates -> true
            !statusFile.isFile -> false
            else -> {
                val statusText = runCatching { statusFile.readText(Charsets.UTF_8) }.getOrDefault("")
                statusText.contains("Status: install ok unpacked") ||
                    statusText.contains("Status: install ok half-configured") ||
                    statusText.contains("Status: install ok half-installed") ||
                    statusText.contains("reinstreq")
            }
        }
    }

    private fun recoverInterruptedDpkg(
        env: StoreEnvironment,
        onOutput: (String) -> Unit,
    ): StoreOpResult? {
        if (!needsDpkgRecovery(env.rootfsDir)) return null
        onOutput("Recovering interrupted dpkg transaction...")
        val recoverCmd =
            "DEBIAN_FRONTEND=noninteractive /usr/bin/dpkg --configure -a || " +
                "DEBIAN_FRONTEND=noninteractive /usr/bin/apt-get install -f -y --no-install-recommends"
        val recoverExit = StoreRuntime.runRootfsShell(env, ShellLaunchSpec(recoverCmd), onOutput)
        return if (recoverExit != 0) {
            StoreOpResult(
                success = false,
                exitCode = recoverExit,
                message = env.appContext.getString(R.string.store_op_dpkg_recovery_failed, recoverExit),
            )
        } else {
            null
        }
    }

    fun upgradeSystemPackages(env: StoreEnvironment, onOutput: (String) -> Unit): StoreOpResult =
        StoragePreflight.lowStorageResult(env.appContext, env.rootfsDir)
            ?: recoverInterruptedDpkg(env, onOutput)
            ?: run {
                onOutput("Upgrading system packages...")
                val cmd = "DEBIAN_FRONTEND=noninteractive /usr/bin/apt-get upgrade -y"
                val exitCode = StoreRuntime.runRootfsShell(env, ShellLaunchSpec(cmd), onOutput)
                val msg =
                    if (exitCode == 0) {
                        env.appContext.getString(R.string.store_op_sys_upgraded)
                    } else {
                        env.appContext.getString(R.string.store_op_apt_upgrade_failed, exitCode)
                    }
                StoreOpResult(success = exitCode == 0, exitCode = exitCode, message = msg)
            }

    fun runInstall(
        env: StoreEnvironment,
        spec: CatalogManager.ResolvedAppSpec,
        onOutput: (String) -> Unit,
    ): StoreOpResult {
        StoragePreflight.lowStorageResult(env.appContext, env.rootfsDir)?.let {
            return it
        }
        return try {
            when {
                spec.archiveUrl != null ->
                    recoverInterruptedDpkg(env, onOutput) ?: StoreArchivePackages.install(env, spec, onOutput)
                spec.debUrl != null -> runExternalDebInstall(env, spec, onOutput)
                spec.npmPackage != null ->
                    recoverInterruptedDpkg(env, onOutput) ?: StoreNpmPackages.install(env, spec, onOutput)
                else -> installViaApt(env, spec, onOutput)
            }
        } catch (e: IOException) {
            onOutput("Install error: ${e.message}")
            StoreOpResult(
                success = false,
                exitCode = -1,
                message = env.appContext.getString(R.string.store_op_install_failed, e.message.orEmpty()),
            )
        } catch (e: InterruptedException) {
            Thread.currentThread().interrupt()
            StoreOpResult(
                success = false,
                exitCode = -1,
                message = env.appContext.getString(R.string.store_op_install_interrupted),
            )
        }
    }

    fun runUninstall(
        env: StoreEnvironment,
        spec: CatalogManager.ResolvedAppSpec,
        onOutput: (String) -> Unit,
    ): StoreOpResult =
        if (spec.archiveUrl != null) {
            StoreArchivePackages.uninstall(env, spec, onOutput)
        } else {
            recoverInterruptedDpkg(env, onOutput) ?: StoreNpmPackages.uninstallPackage(env, spec, onOutput)
        }

    private fun installViaApt(
        env: StoreEnvironment,
        spec: CatalogManager.ResolvedAppSpec,
        onOutput: (String) -> Unit,
    ): StoreOpResult {
        recoverInterruptedDpkg(env, onOutput)?.let {
            return it
        }
        val extras = resolveExtraRuntimePackages(spec)
        val directExtras = extras.filter { it == "foot" || it == "foot-terminfo" }
        val optionalExtras = extras.filter { it !in directExtras }
        val installPackages = (spec.packages + directExtras).distinct()
        val pkgArgs = installPackages.joinToString(" ") { AppStoreManager.shellQuote(it) }
        val archOpt = AppStoreManager.shellQuote("APT::Architecture=${spec.hostArch.debianArch}")
        val optionalCmd = buildOptionalExtrasCommand(optionalExtras, archOpt)
        val cmd =
            "DEBIAN_FRONTEND=noninteractive /usr/bin/apt-get update && " +
                "DEBIAN_FRONTEND=noninteractive /usr/bin/apt-get install -y " +
                "--no-install-recommends -o $archOpt -- $pkgArgs$optionalCmd"
        val pkgs = installPackages.joinToString(" ")
        onOutput("Installing ${spec.app.name} via APT (${spec.hostArch.debianArch}): $pkgs")
        val exitCode = StoreRuntime.runRootfsShell(env, ShellLaunchSpec(cmd), onOutput)
        val msg =
            if (exitCode == 0) {
                env.appContext.getString(
                    R.string.store_op_installed,
                    spec.app.name,
                    spec.hostArch.catalogArch,
                )
            } else {
                env.appContext.getString(R.string.store_op_install_exit_failed, exitCode)
            }
        return StoreOpResult(success = exitCode == 0, exitCode = exitCode, message = msg)
    }

    internal fun installFromDebUrl(
        env: StoreEnvironment,
        spec: CatalogManager.ResolvedAppSpec,
        onOutput: (String) -> Unit,
    ): StoreOpResult {
        recoverInterruptedDpkg(env, onOutput)?.let {
            return it
        }
        val debUrl = requireNotNull(spec.debUrl)
        val stageDir = File(env.appContext.filesDir, "tmp/store-install").apply { mkdirs() }
        val debFile = File(stageDir, "${spec.app.id}-${spec.hostArch.catalogArch}.deb")
        return try {
            onOutput("Downloading ${spec.app.name} (${spec.hostArch.catalogArch})...")
            downloadDeb(debUrl, debFile, spec.debSha256)
            val guestDeb = "${AppStoreManager.GUEST_STAGE_DIR}/${debFile.name}"
            val archOpt = AppStoreManager.shellQuote("APT::Architecture=${spec.hostArch.debianArch}")
            val optionalCmd = buildOptionalExtrasCommand(resolveExtraRuntimePackages(spec), archOpt)
            val cmd =
                "DEBIAN_FRONTEND=noninteractive /usr/bin/apt-get update && " +
                    "DEBIAN_FRONTEND=noninteractive /usr/bin/apt-get install -y " +
                    "--no-install-recommends -o $archOpt ${AppStoreManager.shellQuote(guestDeb)}$optionalCmd"
            val binds = listOf(stageDir.absolutePath to AppStoreManager.GUEST_STAGE_DIR)
            onOutput("Installing ${debFile.name} via apt-get...")
            val exitCode = StoreRuntime.runRootfsShell(env, ShellLaunchSpec(cmd, binds), onOutput)
            val msg =
                if (exitCode == 0) {
                    env.appContext.getString(
                        R.string.store_op_installed,
                        spec.app.name,
                        spec.hostArch.catalogArch,
                    )
                } else {
                    env.appContext.getString(R.string.store_op_deb_install_failed, exitCode)
                }
            StoreOpResult(success = exitCode == 0, exitCode = exitCode, message = msg)
        } finally {
            debFile.delete()
        }
    }

    private fun buildOptionalExtrasCommand(optionalExtras: List<String>, archOpt: String): String =
        if (optionalExtras.isEmpty()) {
            ""
        } else {
            val optArgs = optionalExtras.joinToString(" ") { AppStoreManager.shellQuote(it) }
            " && (for p in $optArgs; do " +
                "if apt-cache show \"\$p\" >/dev/null 2>&1; then " +
                "DEBIAN_FRONTEND=noninteractive /usr/bin/apt-get install -y " +
                "--no-install-recommends -o $archOpt -- \"\$p\" || true; " +
                "fi; done)"
        }

    private fun downloadDeb(urlString: String, target: File, expectedSha256: String?) {
        DebUrlResolver.resolveAndDownloadDeb(
            urlString = urlString,
            target = target,
            connectTimeoutMs = CONNECT_TIMEOUT_MS,
            readTimeoutMs = READ_TIMEOUT_MS,
            expectedSha256 = expectedSha256,
        )
    }
}

private fun runExternalDebInstall(
    env: StoreEnvironment,
    spec: CatalogManager.ResolvedAppSpec,
    onOutput: (String) -> Unit,
): StoreOpResult {
    val policy = EnterprisePolicyManager.readPolicy(env.appContext)
    return when {
        policy.disableExternalDeb ->
            StoreOpResult(
                success = false,
                exitCode = -1,
                message = env.appContext.getString(R.string.store_op_external_deb_blocked),
            )
        policy.requirePinnedDebSha256 && spec.debSha256.isNullOrBlank() ->
            StoreOpResult(
                success = false,
                exitCode = -1,
                message = env.appContext.getString(R.string.store_op_external_deb_unpinned),
            )
        else -> StorePackages.installFromDebUrl(env, spec, onOutput)
    }
}
