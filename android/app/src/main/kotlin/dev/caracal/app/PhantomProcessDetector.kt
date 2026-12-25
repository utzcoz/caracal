package dev.caracal.app

import android.content.Context
import android.content.Intent
import android.os.Build
import android.provider.Settings

object PhantomProcessDetector {
    private const val SETTING_KEY = "settings_enable_monitor_phantom_procs"

    data class Status(
        val monitoringEnabled: Boolean,
        val summary: String,
    )

    fun check(context: Context): Status {
        val rawValue =
            try {
                Settings.Global.getString(context.contentResolver, SETTING_KEY)
            } catch (_: SecurityException) {
                return Status(
                    monitoringEnabled = true,
                    summary = "Phantom Process Monitor unreadable (may be enabled by default)",
                )
            }
        return classifySetting(rawValue, Build.VERSION.RELEASE)
    }

    internal fun classifySetting(rawValue: String?, release: String): Status =
        when (rawValue?.lowercase()) {
            "false",
            "0" ->
                Status(
                    monitoringEnabled = false,
                    summary = "Phantom Process Monitor disabled ($SETTING_KEY=$rawValue)",
                )
            "true",
            "1" ->
                Status(
                    monitoringEnabled = true,
                    summary = "Phantom Process Monitor enabled ($SETTING_KEY=$rawValue)",
                )
            null ->
                Status(
                    monitoringEnabled = true,
                    summary = "Phantom Process Monitor active by default (Android $release)",
                )
            else ->
                Status(
                    monitoringEnabled = true,
                    summary = "Phantom Process Monitor state unknown ($SETTING_KEY=$rawValue)",
                )
        }

    fun devOptionsIntent(): Intent = Intent(Settings.ACTION_APPLICATION_DEVELOPMENT_SETTINGS)
}
