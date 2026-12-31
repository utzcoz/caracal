package dev.caracal.app

import android.app.Activity
import android.app.Presentation
import android.graphics.Bitmap
import android.graphics.Color
import android.graphics.PixelFormat
import android.graphics.drawable.ColorDrawable
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.Image
import android.media.ImageReader
import android.view.Display
import android.view.ViewGroup
import android.view.Window
import android.view.WindowInsets
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.LocalOnBackPressedDispatcherOwner
import androidx.activity.setViewTreeOnBackPressedDispatcherOwner
import androidx.compose.material3.SnackbarHostState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.ComposeView
import androidx.core.view.WindowCompat
import androidx.lifecycle.setViewTreeLifecycleOwner
import androidx.lifecycle.setViewTreeViewModelStoreOwner
import androidx.savedstate.setViewTreeSavedStateRegistryOwner
import dev.caracal.backend.tracebox.HostDnsResolver
import dev.caracal.backend.tracebox.RootfsProvisioner
import dev.caracal.backend.tracebox.SubsystemMigrator
import dev.caracal.backend.tracebox.TraceboxBackend
import java.io.File
import java.io.FileOutputStream
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

internal data class UiCaptureSpec(
    val screen: String,
    val width: Int,
    val height: Int,
    val dpi: Int,
    val outFile: File,
)

private data class UiCaptureData(
    val hostArch: HostArchitecture,
    val compatibleApps: List<CatalogManager.CatalogApp>,
    val hiddenCount: Int,
    val installedPackages: Set<String>,
    val debianVersion: String,
    val schemaVersion: Int,
    val compositorReady: Boolean,
    val dnsSummary: String,
    val landlockAbi: Int,
    val appVersionName: String,
)

/**
 * Renders Jetpack Compose screens directly onto a private [VirtualDisplay] backed by an [ImageReader] so
 * captured PNGs contain strictly app UI (no Android status bar, navigation bar, or launcher chrome).
 */
internal object UiScreenshotCapture {
    private const val DISPLAY_NAME = "CaracalUiCapture"
    private const val READER_MAX_IMAGES = 3
    private const val DP_SCALE_BASE = 160f
    private const val COMPACT_HEIGHT_LIMIT_DP = 480f
    private const val UI_TIMEOUT_MS = 10_000L
    private const val FRAME_WAIT_MS = 6_000L
    private const val SETTLE_WAIT_MS = 500L
    private const val POLL_MS = 50L
    private const val PNG_QUALITY = 100
    private const val SAMPLE_STEP = 16
    private const val MIN_NON_BLACK_SAMPLES = 20
    private const val DEFAULT_APP_VERSION = "0.5.0"

    fun capture(activity: Activity, backend: TraceboxBackend, spec: UiCaptureSpec) {
        val owner =
            activity as? ComponentActivity
                ?: error("UiScreenshotCapture requires ComponentActivity, got ${activity::class.java.name}")
        val data = loadCaptureData(owner, backend)
        spec.outFile.parentFile?.mkdirs()

        val displayManager = owner.getSystemService(DisplayManager::class.java)
        val reader =
            ImageReader.newInstance(spec.width, spec.height, PixelFormat.RGBA_8888, READER_MAX_IMAGES)
        val virtualDisplay =
            checkNotNull(
                displayManager.createVirtualDisplay(
                    DISPLAY_NAME,
                    spec.width,
                    spec.height,
                    spec.dpi,
                    reader.surface,
                    0,
                ),
            ) {
                "createVirtualDisplay returned null"
            }

        var presentation: Presentation? = null
        try {
            val display = virtualDisplay.display
            check(display.displayId != Display.DEFAULT_DISPLAY) { "VirtualDisplay reused default display" }
            presentation = showComposePresentation(owner, display, spec, data)
            val bitmap = awaitNonBlankBitmap(reader)
            FileOutputStream(spec.outFile).use { bitmap.compress(Bitmap.CompressFormat.PNG, PNG_QUALITY, it) }
            bitmap.recycle()
            check(spec.outFile.isFile && spec.outFile.length() > 0L) {
                "Failed to write ${spec.outFile.absolutePath}"
            }
        } finally {
            dismissPresentation(owner, presentation)
            virtualDisplay.release()
            reader.close()
        }
    }

    private fun loadCaptureData(activity: ComponentActivity, backend: TraceboxBackend): UiCaptureData {
        val ctx = activity.applicationContext
        val hostArch = HostArchitecture.detect()
        val rootfs = File(ctx.filesDir, "rootfs")
        val storeManager = AppStoreManager(ctx, backend)
        val catalog = CatalogManager.loadVerifiedCatalog(ctx)
        val compatible = catalog.compatibleApps(hostArch)
        val hidden = catalog.incompatibleCount(hostArch)
        val installed =
            if (File(rootfs, "var/lib/dpkg/status").isFile) {
                storeManager.detectInstalledPackages(hostArch)
            } else {
                emptySet()
            }
        val deb = if (rootfs.isDirectory) storeManager.readDebianVersion() else "13"
        val schema =
            if (rootfs.isDirectory) {
                storeManager.readSchemaVersion()
            } else {
                SubsystemMigrator.CURRENT_SCHEMA_VERSION
            }
        val compReady = RootfsProvisioner.isGuestRuntimePresent(rootfs)
        val dns = runCatching { HostDnsResolver.activeDnsSummary(ctx) }.getOrDefault("Unavailable")
        val caps = backend.probeCapabilities()
        val versionName = runCatching {
            activity.packageManager.getPackageInfo(activity.packageName, 0).versionName
        }
            .getOrNull()
            .orEmpty()
            .ifEmpty { DEFAULT_APP_VERSION }
        return UiCaptureData(
            hostArch = hostArch,
            compatibleApps = compatible,
            hiddenCount = hidden,
            installedPackages = installed,
            debianVersion = deb,
            schemaVersion = schema,
            compositorReady = compReady,
            dnsSummary = dns,
            landlockAbi = caps.landlockAbi,
            appVersionName = versionName,
        )
    }

    private fun showComposePresentation(
        owner: ComponentActivity,
        display: Display,
        spec: UiCaptureSpec,
        data: UiCaptureData,
    ): Presentation {
        val widthDp = spec.width / (spec.dpi / DP_SCALE_BASE)
        val heightDp = spec.height / (spec.dpi / DP_SCALE_BASE)
        val adaptiveState =
            CaracalAdaptiveState(
                widthClass = classifyAdaptiveWidth(widthDp.toInt()),
                isCompactHeight = heightDp < COMPACT_HEIGHT_LIMIT_DP,
                isTabletop = false,
            )

        lateinit var shown: Presentation
        val latch = CountDownLatch(1)
        var uiError: Throwable? = null
        owner.runOnUiThread {
            try {
                shown = buildAndShowPresentation(owner, display, spec.screen, adaptiveState, data)
            } catch (e: IllegalStateException) {
                uiError = e
            } catch (e: WindowManager.BadTokenException) {
                uiError = e
            } finally {
                latch.countDown()
            }
        }
        check(latch.await(UI_TIMEOUT_MS, TimeUnit.MILLISECONDS)) { "Timed out showing UI presentation" }
        uiError?.let { throw it }
        return shown
    }

    private fun buildAndShowPresentation(
        owner: ComponentActivity,
        display: Display,
        screen: String,
        adaptiveState: CaracalAdaptiveState,
        data: UiCaptureData,
    ): Presentation =
        Presentation(owner, display).apply {
            requestWindowFeature(Window.FEATURE_NO_TITLE)
            window?.setBackgroundDrawable(ColorDrawable(Color.TRANSPARENT))
            window?.setLayout(
                WindowManager.LayoutParams.MATCH_PARENT,
                WindowManager.LayoutParams.MATCH_PARENT,
            )
            window?.let { WindowCompat.setDecorFitsSystemWindows(it, false) }
            window?.decorView?.let { decor ->
                decor.setViewTreeLifecycleOwner(owner)
                decor.setViewTreeSavedStateRegistryOwner(owner)
                decor.setViewTreeViewModelStoreOwner(owner)
                decor.setViewTreeOnBackPressedDispatcherOwner(owner)
            }
            val composeView =
                ComposeView(context).apply {
                    layoutParams =
                        ViewGroup.LayoutParams(
                            ViewGroup.LayoutParams.MATCH_PARENT,
                            ViewGroup.LayoutParams.MATCH_PARENT,
                        )
                    setContent {
                        CompositionLocalProvider(LocalOnBackPressedDispatcherOwner provides owner) {
                            CaracalExpressiveTheme(darkTheme = true, dynamicColor = false) {
                                RenderCapturedScreen(screen, adaptiveState, data)
                            }
                        }
                    }
                }
            setContentView(composeView)
            show()
            window?.insetsController?.hide(WindowInsets.Type.systemBars())
        }

    private fun dismissPresentation(owner: ComponentActivity, presentation: Presentation?) {
        if (presentation == null) return
        val latch = CountDownLatch(1)
        owner.runOnUiThread {
            runCatching { presentation.dismiss() }
            latch.countDown()
        }
        latch.await(UI_TIMEOUT_MS, TimeUnit.MILLISECONDS)
    }

    private fun awaitNonBlankBitmap(reader: ImageReader): Bitmap {
        Thread.sleep(SETTLE_WAIT_MS)
        val deadline = System.currentTimeMillis() + FRAME_WAIT_MS
        var result: Bitmap? = null
        while (result == null && System.currentTimeMillis() < deadline) {
            val image = reader.acquireLatestImage()
            if (image != null) {
                val bmp = image.use { imageToBitmap(it) }
                if (isNonBlank(bmp)) {
                    Thread.sleep(SETTLE_WAIT_MS)
                    val newer = reader.acquireLatestImage()?.use { imageToBitmap(it) }
                    if (newer != null && isNonBlank(newer)) {
                        bmp.recycle()
                        result = newer
                    } else {
                        newer?.recycle()
                        result = bmp
                    }
                } else {
                    bmp.recycle()
                }
            }
            if (result == null) Thread.sleep(POLL_MS)
        }
        return result ?: error("Timed out waiting for non-blank Compose frame")
    }

    private fun isNonBlank(bitmap: Bitmap): Boolean {
        var nonBlack = 0
        for (y in 0 until bitmap.height step SAMPLE_STEP) {
            for (x in 0 until bitmap.width step SAMPLE_STEP) {
                val p = bitmap.getPixel(x, y)
                if (Color.red(p) > 0 || Color.green(p) > 0 || Color.blue(p) > 0) {
                    nonBlack++
                    if (nonBlack >= MIN_NON_BLACK_SAMPLES) return true
                }
            }
        }
        return false
    }

    private fun imageToBitmap(image: Image): Bitmap {
        val plane = image.planes[0]
        val rowPadding = plane.rowStride - plane.pixelStride * image.width
        val padded =
            Bitmap.createBitmap(
                image.width + rowPadding / plane.pixelStride,
                image.height,
                Bitmap.Config.ARGB_8888,
            )
        padded.copyPixelsFromBuffer(plane.buffer)
        val cropped = Bitmap.createBitmap(padded, 0, 0, image.width, image.height)
        if (cropped !== padded) padded.recycle()
        return cropped
    }
}

@Composable
private fun RenderCapturedScreen(
    screen: String,
    adaptiveState: CaracalAdaptiveState,
    data: UiCaptureData,
) {
    val snackbarHostState = remember { SnackbarHostState() }
    val noopActions = remember { AppActionCallbacks({}, {}, {}, {}) }
    val installedCount =
        data.compatibleApps.count { AppStoreManager.isInstalled(it, data.installedPackages, data.hostArch) }

    when (screen) {
        "licenses" ->
            LicensesScreen(
                adaptiveState = adaptiveState,
                initialEntryId = LicenseRepository.CARACAL_ID,
                onBack = {},
            )
        "apps" ->
            RenderShellTab(MainActivity.Tab.APPS, adaptiveState, installedCount, data, snackbarHostState) {
                modifier ->
                AppsScreen(
                    adaptiveState = adaptiveState,
                    hostArch = data.hostArch,
                    debianVersion = data.debianVersion,
                    compatibleApps = data.compatibleApps,
                    installedPackages = data.installedPackages,
                    activeOperation = null,
                    onRefresh = {},
                    onOpenStore = {},
                    actions = noopActions,
                    modifier = modifier,
                )
            }
        "settings" ->
            RenderShellTab(
                MainActivity.Tab.SETTINGS,
                adaptiveState,
                installedCount,
                data,
                snackbarHostState,
            ) { modifier ->
                SettingsScreen(
                    adaptiveState = adaptiveState,
                    state =
                        SettingsUiState(
                            hostArch = data.hostArch,
                            debianVersion = data.debianVersion,
                            schemaVersion = data.schemaVersion,
                            compositorReady = data.compositorReady,
                            dnsSummary = data.dnsSummary,
                            landlockAbi = data.landlockAbi,
                            updateInfo = null,
                            isBusy = false,
                            isCheckingUpdates = false,
                            appVersionName = data.appVersionName,
                            dynamicColorEnabled = false,
                            activeOperation = null,
                        ),
                    onCheckUpdates = {},
                    onUpgradePackages = {},
                    onToggleDynamicColor = {},
                    onOpenLicenses = {},
                    onResetConfirmed = {},
                    onOpenDiagnostics = {},
                    modifier = modifier,
                )
            }
        else ->
            RenderShellTab(MainActivity.Tab.STORE, adaptiveState, installedCount, data, snackbarHostState) {
                modifier ->
                StoreScreen(
                    adaptiveState = adaptiveState,
                    hostArch = data.hostArch,
                    compatibleApps = data.compatibleApps,
                    hiddenCount = data.hiddenCount,
                    installedPackages = data.installedPackages,
                    activeOperation = null,
                    logLines = emptyList(),
                    actions = noopActions,
                    modifier = modifier,
                )
            }
    }
}

@Composable
private fun RenderShellTab(
    tab: MainActivity.Tab,
    adaptiveState: CaracalAdaptiveState,
    installedCount: Int,
    data: UiCaptureData,
    snackbarHostState: SnackbarHostState,
    content: @Composable (Modifier) -> Unit,
) {
    AdaptiveShell(
        adaptiveState = adaptiveState,
        activeTab = tab,
        installedAppCount = installedCount,
        hasUpdates = false,
        appVersionName = data.appVersionName,
        onSelectTab = {},
        snackbarHostState = snackbarHostState,
        content = content,
    )
}
