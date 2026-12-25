package dev.caracal.app

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.res.ColorStateList
import android.graphics.Color
import android.graphics.Typeface
import android.view.Gravity
import android.view.View
import android.widget.Button
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.ScrollView
import android.widget.TextView
import dev.caracal.backend.tracebox.RootfsProvisioner
import java.io.File
import java.util.concurrent.ExecutorService

internal class SetupViewController(
    private val activity: Activity,
    private val executor: ExecutorService,
    private val hostArch: HostArchitecture,
    private val onInitialized: () -> Unit,
) {
    private lateinit var progressBar: ProgressBar
    private lateinit var statusView: TextView
    private lateinit var errorView: TextView
    private lateinit var initButton: Button
    private var running = false

    fun buildView(): View {
        val column =
            LinearLayout(activity).apply {
                orientation = LinearLayout.VERTICAL
                gravity = Gravity.CENTER_HORIZONTAL
                setPadding(PAD_H, PAD_TOP, PAD_H, PAD_BOTTOM)
            }
        val icon =
            ImageView(activity).apply {
                setImageResource(R.mipmap.ic_launcher)
                scaleType = ImageView.ScaleType.FIT_CENTER
            }
        val title =
            TextView(activity).apply {
                text = "Welcome to Caracal"
                textSize = HERO_TITLE_SP
                gravity = Gravity.CENTER
                setTypeface(null, Typeface.BOLD)
                setTextColor(Color.parseColor(CaracalUiTokens.COLOR_TEXT_PRIMARY))
            }
        val subtitle =
            CaracalUiTokens.bodyText(
                    activity,
                    "Run GPU-accelerated Debian 13 desktop apps natively on Android — no root required.",
                )
                .apply { gravity = Gravity.CENTER }

        column.addView(icon, LinearLayout.LayoutParams(HERO_ICON_PX, HERO_ICON_PX))
        column.addView(title, matchWrapTop(GAP_LG))
        column.addView(subtitle, matchWrapTop(GAP_SM))
        column.addView(buildReadinessCard(), matchWrapTop(GAP_XL))
        buildPhantomCard()?.let { column.addView(it, matchWrapTop(GAP_MD)) }
        column.addView(buildProgressCard(), matchWrapTop(GAP_MD))

        return ScrollView(activity).apply {
            setBackgroundColor(Color.parseColor(CaracalUiTokens.COLOR_BG))
            isFillViewport = true
            addView(column)
        }
    }

    private fun buildReadinessCard(): LinearLayout {
        val artifact = RootfsProvisioner.PINNED_DEBIAN13[hostArch.debianArch]
        val sizeText = artifact?.let { formatBytesMb(it.sizeBytes) } ?: "~30 MB"
        val chips =
            LinearLayout(activity).apply {
                orientation = LinearLayout.HORIZONTAL
                addView(
                    CaracalUiTokens.chip(
                        activity,
                        hostArch.displayLabel,
                        CaracalUiTokens.COLOR_ACCENT,
                    ),
                )
                addView(
                    CaracalUiTokens.chip(activity, "Tracebox", CaracalUiTokens.COLOR_SURFACE),
                    wrapLeft(GAP_SM),
                )
                addView(
                    CaracalUiTokens.chip(
                        activity,
                        "Debian 13 · $sizeText",
                        CaracalUiTokens.COLOR_SURFACE,
                        CaracalUiTokens.COLOR_TEXT_SECONDARY,
                    ),
                    wrapLeft(GAP_SM),
                )
            }
        return CaracalUiTokens.card(activity).apply {
            addView(CaracalUiTokens.sectionTitle(activity, "Device Readiness"))
            addView(chips, matchWrapTop(GAP_MD))
            addView(
                CaracalUiTokens.mutedText(
                    activity,
                    "Downloads the SHA-256-pinned Debian 13 rootfs, configures DNS/APT, " +
                        "and unpacks the bundled Wayland compositor.",
                ),
                matchWrapTop(GAP_MD),
            )
        }
    }

    private fun buildPhantomCard(): LinearLayout? {
        val status = PhantomProcessDetector.check(activity)
        if (!status.monitoringEnabled) return null
        val btn =
            CaracalUiTokens.secondaryButton(activity, "Open Dev Options") {
                try {
                    activity.startActivity(PhantomProcessDetector.devOptionsIntent())
                } catch (_: ActivityNotFoundException) {
                    showError("Developer Options screen unavailable on this device.")
                } catch (_: SecurityException) {
                    showError("Unable to open Developer Options directly.")
                }
            }
        return CaracalUiTokens.card(activity, CaracalUiTokens.COLOR_WARNING_BG).apply {
            addView(
                CaracalUiTokens.sectionTitle(activity, "Phantom Process Monitor").apply {
                    setTextColor(Color.parseColor(CaracalUiTokens.COLOR_WARNING_TEXT))
                },
            )
            addView(
                CaracalUiTokens.mutedText(
                    activity,
                    "${status.summary} Disable the limit in Developer Options for best stability.",
                ),
                matchWrapTop(GAP_SM),
            )
            addView(btn, wrapTop(GAP_MD))
        }
    }

    private fun buildProgressCard(): LinearLayout {
        progressBar =
            ProgressBar(activity, null, android.R.attr.progressBarStyleHorizontal).apply {
                max = PROGRESS_MAX
                progress = 0
                progressTintList = ColorStateList.valueOf(Color.parseColor(CaracalUiTokens.COLOR_ACCENT))
                progressBackgroundTintList =
                    ColorStateList.valueOf(Color.parseColor(CaracalUiTokens.COLOR_SURFACE))
            }
        statusView = CaracalUiTokens.mutedText(activity, "Ready to initialize Debian 13.")
        errorView =
            CaracalUiTokens.mutedText(activity, "").apply {
                setTextColor(Color.parseColor(CaracalUiTokens.COLOR_WARNING_TEXT))
                visibility = View.GONE
            }
        initButton =
            CaracalUiTokens.primaryButton(activity, "Initialize Linux Environment") {
                startInitialization()
            }
        return CaracalUiTokens.card(activity).apply {
            addView(progressBar, matchWrapTop(0))
            addView(statusView, matchWrapTop(GAP_SM))
            addView(errorView, matchWrapTop(GAP_SM))
            addView(initButton, matchWrapTop(GAP_LG))
        }
    }

    private fun startInitialization() {
        if (running) return
        running = true
        errorView.visibility = View.GONE
        initButton.isEnabled = false
        initButton.text = "Initializing..."
        updateProgress(PROGRESS_START, "Starting download...")
        executor.execute { runInitWork() }
    }

    private fun runInitWork() {
        val result = runCatching {
            val filesDir = activity.applicationContext.filesDir
            val tar = File(filesDir, "rootfs.tar.gz")
            val rootfs = File(filesDir, "rootfs")
            if (!tar.isFile) {
                RootfsProvisioner.downloadPinnedRootfs(tar, hostArch.debianArch) { done, total ->
                    val pct =
                        if (total > 0) {
                            (PROGRESS_START + (done * PROGRESS_DOWNLOAD_SPAN / total)).toInt()
                        } else {
                            PROGRESS_START
                        }
                    updateProgress(
                        pct.coerceIn(PROGRESS_START, PROGRESS_DOWNLOAD_END),
                        "Downloading Debian 13... ${formatBytesMb(done)} / ${formatBytesMb(total)}",
                    )
                }
            }
            updateProgress(PROGRESS_EXTRACT, "Verifying SHA-256 & extracting rootfs...")
            RootfsProvisioner.extractTarGz(tar, rootfs)
            updateProgress(PROGRESS_OVERLAY, "Installing runtime overlay & Wayland compositor...")
            RootfsProvisioner.applyGuestOverlay(activity.applicationContext, rootfs)
            updateProgress(PROGRESS_MAX, "Linux environment ready!")
        }
        activity.runOnUiThread {
            running = false
            result
                .onSuccess { onInitialized() }
                .onFailure { err ->
                    initButton.isEnabled = true
                    initButton.text = "Retry Initialization"
                    showError("Initialization failed: ${err.message ?: "unknown error"}")
                }
        }
    }

    private fun updateProgress(pct: Int, message: String) {
        activity.runOnUiThread {
            progressBar.progress = pct
            statusView.text = message
        }
    }

    private fun showError(message: String) {
        errorView.text = message
        errorView.visibility = View.VISIBLE
    }

    companion object {
        private const val HERO_ICON_PX = 168
        private const val HERO_TITLE_SP = 24f
        private const val PAD_H = 36
        private const val PAD_TOP = 64
        private const val PAD_BOTTOM = 48
        private const val GAP_SM = 12
        private const val GAP_MD = 18
        private const val GAP_LG = 26
        private const val GAP_XL = 34
        private const val PROGRESS_START = 5
        private const val PROGRESS_DOWNLOAD_END = 70
        private const val PROGRESS_DOWNLOAD_SPAN = 65
        private const val PROGRESS_EXTRACT = 82
        private const val PROGRESS_OVERLAY = 94
        private const val PROGRESS_MAX = 100

        private fun matchWrapTop(topMarginPx: Int): LinearLayout.LayoutParams =
            LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.MATCH_PARENT,
                    LinearLayout.LayoutParams.WRAP_CONTENT,
                )
                .apply { topMargin = topMarginPx }

        private fun wrapTop(topMarginPx: Int): LinearLayout.LayoutParams =
            LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.WRAP_CONTENT,
                    LinearLayout.LayoutParams.WRAP_CONTENT,
                )
                .apply { topMargin = topMarginPx }

        private fun wrapLeft(leftMarginPx: Int): LinearLayout.LayoutParams =
            LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.WRAP_CONTENT,
                    LinearLayout.LayoutParams.WRAP_CONTENT,
                )
                .apply { leftMargin = leftMarginPx }
    }
}
