package dev.caracal.app

import java.io.File

internal object StoreArchivePackages {
    private const val CONNECT_TIMEOUT_MS = 20_000
    private const val READ_TIMEOUT_MS = 180_000
    internal const val OPT_CARACAL_REL = "opt/caracal"
    internal const val INSTALLED_MARKER = ".caracal-installed"

    fun install(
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
            policy.requirePinnedDebSha256 && spec.archiveSha256.isNullOrBlank() ->
                StoreOpResult(
                    success = false,
                    exitCode = -1,
                    message = env.appContext.getString(R.string.store_op_external_deb_unpinned),
                )
            else -> downloadAndExtract(env, spec, onOutput)
        }
    }

    fun uninstall(
        env: StoreEnvironment,
        spec: CatalogManager.ResolvedAppSpec,
        onOutput: (String) -> Unit,
    ): StoreOpResult {
        val execBin = execBasename(spec.exec)
        val qDir = AppStoreManager.shellQuote("/$OPT_CARACAL_REL/${spec.app.id}")
        val qBin = AppStoreManager.shellQuote("/usr/local/bin/$execBin")
        val cmd = "rm -rf -- $qDir && rm -f -- $qBin"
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

    private fun downloadAndExtract(
        env: StoreEnvironment,
        spec: CatalogManager.ResolvedAppSpec,
        onOutput: (String) -> Unit,
    ): StoreOpResult {
        val archiveUrl = requireNotNull(spec.archiveUrl)
        val stageDir = File(env.appContext.filesDir, "tmp/store-install").apply { mkdirs() }
        val archiveFile = File(stageDir, "${spec.app.id}-${spec.hostArch.catalogArch}.tar.gz")
        return try {
            onOutput("Downloading ${spec.app.name} (${spec.hostArch.catalogArch})...")
            ArchiveUrlResolver.resolveAndDownloadArchive(
                urlString = archiveUrl,
                target = archiveFile,
                connectTimeoutMs = CONNECT_TIMEOUT_MS,
                readTimeoutMs = READ_TIMEOUT_MS,
                expectedSha256 = spec.archiveSha256,
            )
            extractStagedArchive(env, spec, stageDir, archiveFile, onOutput)
        } finally {
            archiveFile.delete()
        }
    }

    private fun extractStagedArchive(
        env: StoreEnvironment,
        spec: CatalogManager.ResolvedAppSpec,
        stageDir: File,
        archiveFile: File,
        onOutput: (String) -> Unit,
    ): StoreOpResult {
        val prereqs = (spec.packages + listOf("tar", "gzip", "ca-certificates")).distinct()
        val pkgArgs = prereqs.joinToString(" ") { AppStoreManager.shellQuote(it) }
        val archOpt = AppStoreManager.shellQuote("APT::Architecture=${spec.hostArch.debianArch}")
        val optExtras = resolveExtraRuntimePackages(spec).filter { it !in prereqs }
        val optCmd = buildOptionalExtrasCmd(optExtras, archOpt)
        val execBin = execBasename(spec.exec)
        val guestArchive =
            AppStoreManager.shellQuote("${AppStoreManager.GUEST_STAGE_DIR}/${archiveFile.name}")
        val dest = "/$OPT_CARACAL_REL/${spec.app.id}"
        val qDest = AppStoreManager.shellQuote(dest)
        val qTmp = AppStoreManager.shellQuote("$dest.tmp")
        val qSrcBin = AppStoreManager.shellQuote("$dest/bin/$execBin")
        val qDstBin = AppStoreManager.shellQuote("/usr/local/bin/$execBin")
        val qMarker = AppStoreManager.shellQuote("$dest/$INSTALLED_MARKER")
        val cmd =
            "DEBIAN_FRONTEND=noninteractive /usr/bin/apt-get update && " +
                "DEBIAN_FRONTEND=noninteractive /usr/bin/apt-get install -y " +
                "--no-install-recommends -o $archOpt -- $pkgArgs$optCmd && " +
                "rm -rf -- $qTmp && mkdir -p -- $qTmp /usr/local/bin && " +
                "/usr/bin/tar -xzf $guestArchive --strip-components=1 -C $qTmp && " +
                "rm -rf -- $qDest && mv -- $qTmp $qDest && " +
                "ln -sfn -- $qSrcBin $qDstBin && touch -- $qMarker"
        val binds = listOf(stageDir.absolutePath to AppStoreManager.GUEST_STAGE_DIR)
        onOutput("Installing ${spec.app.name} into $dest...")
        val exitCode = StoreRuntime.runRootfsShell(env, ShellLaunchSpec(cmd, binds), onOutput)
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

    private fun buildOptionalExtrasCmd(optionalExtras: List<String>, archOpt: String): String =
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

    private fun execBasename(exec: String): String = exec.trim().substringBefore(' ').substringAfterLast('/')
}
