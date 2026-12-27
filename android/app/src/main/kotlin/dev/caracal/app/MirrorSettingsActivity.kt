package dev.caracal.app

import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.caracal.backend.tracebox.DebianMirrorConfig
import dev.caracal.backend.tracebox.DebianMirrorPreset
import dev.caracal.backend.tracebox.DebianMirrorSelection
import java.io.File
import java.util.concurrent.Executors

class MirrorSettingsActivity : ComponentActivity() {
    private val executor = Executors.newSingleThreadExecutor()
    private var selection by mutableStateOf(DebianMirrorSelection.DEFAULT)
    private var themeMode by mutableStateOf(AppThemeMode.SYSTEM)
    private var dynamicColor by mutableStateOf(false)
    private var isProbing by mutableStateOf(false)
    private var isRootfsReady by mutableStateOf(false)
    private val latencyMsByPreset = mutableStateMapOf<DebianMirrorPreset, Long?>()
    private val probedPresets = mutableStateMapOf<DebianMirrorPreset, Boolean>()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        selection = CaracalPreferences.getMirrorSelection(applicationContext)
        isRootfsReady = File(filesDir, "rootfs/etc/debian_version").isFile
        themeMode = CaracalPreferences.getThemeMode(applicationContext)
        dynamicColor = CaracalPreferences.isDynamicColorEnabled(applicationContext)

        setContent {
            val darkTheme = resolveDarkTheme(themeMode, isSystemInDarkTheme())
            SyncSystemBars(this, darkTheme)
            CaracalExpressiveTheme(darkTheme = darkTheme, dynamicColor = dynamicColor) {
                val adaptiveState = rememberCaracalAdaptiveState()
                MirrorSettingsScreen(
                    adaptiveState = adaptiveState,
                    selection = selection,
                    isRootfsReady = isRootfsReady,
                    isProbing = isProbing,
                    latencyMsByPreset = latencyMsByPreset,
                    probedPresets = probedPresets,
                    onSelectionChange = { selection = it },
                    onTestSpeed = ::runSpeedProbe,
                    onSave = { refreshApt -> saveSelection(refreshApt) },
                    onBack = ::finish,
                )
            }
        }
    }

    override fun onResume() {
        super.onResume()
        themeMode = CaracalPreferences.getThemeMode(applicationContext)
        dynamicColor = CaracalPreferences.isDynamicColorEnabled(applicationContext)
    }

    override fun onDestroy() {
        executor.shutdownNow()
        super.onDestroy()
    }

    private fun runSpeedProbe() {
        if (isProbing) return
        isProbing = true
        latencyMsByPreset.clear()
        probedPresets.clear()
        val customApt = selection.customAptUri
        executor.execute {
            val targets = DebianMirrorPreset.entries.filter { it != DebianMirrorPreset.CUSTOM }
            for (preset in targets) {
                val latency = DebianMirrorConfig.probeLatencyMs(preset.aptUri)
                runOnUiThread {
                    latencyMsByPreset[preset] = latency
                    probedPresets[preset] = true
                }
            }
            if (DebianMirrorConfig.isValidHttpUrl(customApt)) {
                val latency = DebianMirrorConfig.probeLatencyMs(customApt)
                runOnUiThread {
                    latencyMsByPreset[DebianMirrorPreset.CUSTOM] = latency
                    probedPresets[DebianMirrorPreset.CUSTOM] = true
                }
            }
            runOnUiThread { isProbing = false }
        }
    }

    private fun saveSelection(refreshApt: Boolean) {
        CaracalPreferences.setMirrorSelection(applicationContext, selection)
        val rootfs = File(filesDir, "rootfs")
        if (rootfs.isDirectory && File(rootfs, "etc/debian_version").isFile) {
            runCatching { DebianMirrorConfig.applyAptSources(rootfs, selection) }
        }
        val label = mirrorPresetLabel(this, selection.preset)
        Toast.makeText(this, getString(R.string.mirror_saved_toast, label), Toast.LENGTH_SHORT).show()
        val resultIntent = Intent().putExtra(EXTRA_REFRESH_APT, refreshApt && isRootfsReady)
        setResult(RESULT_OK, resultIntent)
        finish()
    }

    companion object {
        const val EXTRA_REFRESH_APT = "dev.caracal.app.EXTRA_REFRESH_APT"

        fun createIntent(context: Context): Intent = Intent(context, MirrorSettingsActivity::class.java)
    }
}
