package dev.caracal.app

import android.net.Uri
import android.system.Os
import android.system.OsConstants
import androidx.activity.ComponentActivity
import dev.caracal.backend.api.BackendCapabilities
import dev.caracal.backend.tracebox.SubsystemMigrator
import dev.caracal.backend.tracebox.TraceboxBackend
import java.io.BufferedOutputStream
import java.io.File
import java.io.IOException
import java.io.OutputStream
import java.time.Instant
import java.util.concurrent.ExecutorService
import java.util.zip.GZIPOutputStream

internal data class DiagnosticsSnapshot(
    val appVersion: String,
    val hostArch: String,
    val debianVersion: String,
    val schemaVersion: Int,
    val landlockAbi: Int,
    val mirrorPreset: String,
    val mesaStatus: MesaPackStatus,
    val backendCapabilities: List<BackendCapabilities>,
    val installedAppIds: List<String>,
    val logLines: List<String>,
    val recentExitReport: String = "",
    val pageSizeBytes: Long = 0L,
    val gpuSummary: String = "",
    val gpuDriverPreference: String = GpuDriverPreference.AUTO.prefValue,
)

internal object DiagnosticsBundleExporter {
    const val BUNDLE_FILE_NAME = "caracal-diagnostics.tar.gz"
    private const val RUNTIME_MANIFEST_REL = "etc/caracal/runtime-manifest.json"
    private val URL_CREDENTIAL_REGEX = Regex("""(https?://)[^@\s/]+@""")
    private val AUTH_SCHEME_REGEX = Regex("""(?i)(authorization\s*[:=]\s*(?:basic|bearer|digest)\s+)(\S+)""")
    private val SECRET_KV_REGEX =
        Regex("""(?i)("\s*)?\b(authorization|bearer|password|token|secret)\b("?\s*[:=]\s*"?)([^",\s}]+)""")
    private val BEARER_REGEX = Regex("""(?i)(bearer\s+)([A-Za-z0-9._\-+/=]+)""")
    private val HOME_USER_PATH_REGEX = Regex("""(/home/)([^/\s"',:}]+)(/)""")

    fun redactSensitiveText(raw: String): String =
        raw.replace(URL_CREDENTIAL_REGEX, "$1***@")
            .replace(AUTH_SCHEME_REGEX, "$1[REDACTED]")
            .replace(SECRET_KV_REGEX, "$1$2$3[REDACTED]")
            .replace(BEARER_REGEX, "$1[REDACTED]")
            .replace(HOME_USER_PATH_REGEX, "$1[REDACTED]$3")

    fun formatSummaryJson(snapshot: DiagnosticsSnapshot): String {
        val esc: (String) -> String = {
            redactSensitiveText(it).replace("\\", "\\\\").replace("\"", "\\\"").replace("\n", "\\n")
        }
        val backendsJson =
            snapshot.backendCapabilities.joinToString(",") { cap ->
                """{"tier":"${cap.tier.name}","available":${cap.available},""" +
                    """"abi":"${esc(cap.abi)}","landlockAbi":${cap.landlockAbi},""" +
                    """"note":"${esc(cap.note)}"}"""
            }
        return buildString {
            append('{')
            append("\"exportedAt\":\"${Instant.now()}\",")
            append("\"appVersion\":\"${esc(snapshot.appVersion)}\",")
            append("\"hostArch\":\"${esc(snapshot.hostArch)}\",")
            append("\"debianVersion\":\"${esc(snapshot.debianVersion)}\",")
            append("\"schemaVersion\":${snapshot.schemaVersion},")
            append("\"landlockAbi\":${snapshot.landlockAbi},")
            append("\"pageSizeBytes\":${snapshot.pageSizeBytes},")
            append("\"gpuSummary\":\"${esc(snapshot.gpuSummary)}\",")
            append("\"gpuDriverPreference\":\"${esc(snapshot.gpuDriverPreference)}\",")
            append("\"mirrorPreset\":\"${esc(snapshot.mirrorPreset)}\",")
            append(
                "\"mesa\":{\"installed\":${snapshot.mesaStatus.installed}," +
                    "\"version\":\"${esc(snapshot.mesaStatus.version)}\"," +
                    "\"virtio\":${snapshot.mesaStatus.hasVirtioIcd}," +
                    "\"turnip\":${snapshot.mesaStatus.hasTurnipIcd}," +
                    "\"sizeBytes\":${snapshot.mesaStatus.sizeBytes}," +
                    "\"bundledAvailable\":${snapshot.mesaStatus.bundledAvailable}," +
                    "\"installedSource\":\"${esc(snapshot.mesaStatus.installedSource)}\"},",
            )
            append("\"installedAppCount\":${snapshot.installedAppIds.size},")
            append("\"backends\":[$backendsJson]")
            append('}')
        }
    }

    fun exportBundle(
        snapshot: DiagnosticsSnapshot,
        rootfsDir: File,
        outputStream: OutputStream,
    ): Int {
        var written = 0
        GZIPOutputStream(BufferedOutputStream(outputStream)).use { gz ->
            written += writeTextEntry(gz, "diagnostics/summary.json", formatSummaryJson(snapshot))
            val logBody = snapshot.logLines.joinToString("\n") { redactSensitiveText(it) } + "\n"
            written += writeTextEntry(gz, "diagnostics/console.log", logBody)
            val appsBody = snapshot.installedAppIds.sorted().joinToString("\n") + "\n"
            written += writeTextEntry(gz, "diagnostics/installed-apps.txt", appsBody)
            val manifestFile = File(rootfsDir, RUNTIME_MANIFEST_REL)
            if (manifestFile.isFile) {
                val manifestText = redactSensitiveText(manifestFile.readText(Charsets.UTF_8))
                written += writeTextEntry(gz, "diagnostics/runtime-manifest.json", manifestText)
            }
            if (snapshot.recentExitReport.isNotBlank()) {
                written += writeTextEntry(gz, "diagnostics/process-exits.txt", snapshot.recentExitReport)
            }
            PosixTarIo.writeEof(gz)
        }
        return written
    }

    fun exportAsync(
        activity: ComponentActivity,
        backend: TraceboxBackend,
        executor: ExecutorService,
        uri: Uri,
        logLinesSnapshot: List<String>,
        onLog: (String) -> Unit,
    ) {
        val ctx = activity.applicationContext
        executor.execute {
            val result = runCatching {
                val rootfs = File(ctx.filesDir, "rootfs")
                val arch = HostArchitecture.detect()
                val store = AppStoreManager(ctx, backend)
                val installedPkgs = store.detectInstalledPackages(arch)
                val installedIds = runCatching {
                    CatalogManager.loadVerifiedCatalog(ctx).compatibleApps(arch)
                }
                    .getOrDefault(emptyList())
                    .filter { AppStoreManager.isInstalled(it, installedPkgs, arch) }
                    .map { it.id }
                val pkgInfo = runCatching {
                    ctx.packageManager.getPackageInfo(ctx.packageName, 0)
                }
                    .getOrNull()
                val backendCaps = backend.probeCapabilities()
                val pageSize = runCatching {
                    Os.sysconf(OsConstants._SC_PAGESIZE)
                }
                    .getOrDefault(backendCaps.pageSizeBytes)
                val snap =
                    DiagnosticsSnapshot(
                        appVersion = pkgInfo?.versionName.orEmpty().ifBlank { "0.5.0" },
                        hostArch = arch.catalogArch,
                        debianVersion = store.readDebianVersion(),
                        schemaVersion = SubsystemMigrator.readSchemaVersion(rootfs),
                        landlockAbi = backendCaps.landlockAbi,
                        mirrorPreset = CaracalPreferences.getMirrorSelection(ctx).preset.id,
                        mesaStatus = BundledMesaPackInstaller.inspectWithBundled(ctx, rootfs, arch),
                        backendCapabilities = BackendSelector(ctx).probeAll(),
                        installedAppIds = installedIds,
                        logLines = logLinesSnapshot,
                        recentExitReport =
                            ProcessExitDiagnostics.formatReport(
                                ProcessExitDiagnostics.queryRecentAbnormalExits(ctx),
                            ),
                        pageSizeBytes = pageSize,
                        gpuSummary = AppStoreManager.activeGpuSummary(),
                        gpuDriverPreference = BackendSelector.getGpuDriverPreference(ctx).prefValue,
                    )
                ctx.contentResolver.openOutputStream(uri)?.use { out -> exportBundle(snap, rootfs, out) }
                    ?: throw IOException("Unable to open diagnostics destination")
            }
            result
                .onSuccess { count ->
                    onLog(ctx.resources.getQuantityString(R.plurals.diag_export_done, count, count))
                }
                .onFailure { err ->
                    onLog(ctx.getString(R.string.diag_export_failed, err.message.orEmpty()))
                }
        }
    }

    private fun writeTextEntry(out: OutputStream, name: String, content: String): Int {
        val bytes = content.toByteArray(Charsets.UTF_8)
        PosixTarIo.writeEntry(
            out,
            TarHeader(name, bytes.size.toLong(), PosixTarIo.MODE_FILE, PosixTarIo.TYPE_FILE),
        )
        out.write(bytes)
        PosixTarIo.writePadding(out, bytes.size.toLong())
        return 1
    }
}
