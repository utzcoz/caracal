package dev.caracal.app

import android.content.Context
import android.content.SharedPreferences
import android.hardware.display.DisplayManager
import android.view.Display
import androidx.core.content.edit

internal enum class DisplayLaunchPreference(val prefValue: String) {
    AUTO("auto"),
    DEFAULT_DISPLAY("default"),
    EXTERNAL_DISPLAY("external");

    companion object {
        fun fromPref(raw: String?): DisplayLaunchPreference =
            entries.firstOrNull { it.prefValue == raw } ?: AUTO
    }
}

internal object DisplayPreferenceStore {
    private const val PREFS_NAME = "caracal_display_prefs"
    private const val KEY_GLOBAL_PREF = "global_display_pref"
    private const val APP_PREFIX = "app_display_"

    fun getGlobalPreference(context: Context): DisplayLaunchPreference =
        DisplayLaunchPreference.fromPref(prefs(context).getString(KEY_GLOBAL_PREF, null))

    fun setGlobalPreference(context: Context, preference: DisplayLaunchPreference) {
        prefs(context).edit { putString(KEY_GLOBAL_PREF, preference.prefValue) }
    }

    fun getAppDisplayOverride(context: Context, appTitleOrId: String): Int? {
        val key = WindowBoundsStore.normalizeKey(appTitleOrId)
        val store = prefs(context)
        val prefKey = "$APP_PREFIX$key"
        return if (key.isNotEmpty() && store.contains(prefKey)) {
            store.getInt(prefKey, Display.DEFAULT_DISPLAY)
        } else {
            null
        }
    }

    fun setAppDisplayOverride(context: Context, appTitleOrId: String, displayId: Int?) {
        val key = WindowBoundsStore.normalizeKey(appTitleOrId)
        if (key.isEmpty()) return
        val prefKey = "$APP_PREFIX$key"
        prefs(context).edit {
            if (displayId == null) {
                remove(prefKey)
            } else {
                putInt(prefKey, displayId)
            }
        }
    }

    fun clearAll(context: Context) {
        prefs(context).edit { clear() }
    }

    fun queryConnectedDisplayIds(context: Context): List<Int> {
        val dm = context.getSystemService(DisplayManager::class.java)
        val ids = dm?.displays?.map { it.displayId }.orEmpty()
        return ids.ifEmpty { listOf(Display.DEFAULT_DISPLAY) }
    }

    fun resolveTargetDisplayId(
        explicitDisplayId: Int?,
        appPreferredDisplayId: Int?,
        globalPreference: DisplayLaunchPreference,
        availableDisplayIds: List<Int>,
        activeTargetDisplayId: Int? = null,
    ): Int {
        val available = availableDisplayIds.ifEmpty { listOf(Display.DEFAULT_DISPLAY) }
        val chosen =
            explicitDisplayId?.takeIf { it in available } ?: appPreferredDisplayId?.takeIf { it in available }
        return chosen ?: resolveGlobalPreference(globalPreference, available, activeTargetDisplayId)
    }

    fun resolveForLaunch(
        context: Context,
        appTitleOrId: String,
        explicitDisplayId: Int? = null,
    ): Int =
        resolveTargetDisplayId(
            explicitDisplayId = explicitDisplayId,
            appPreferredDisplayId = getAppDisplayOverride(context, appTitleOrId),
            globalPreference = getGlobalPreference(context),
            availableDisplayIds = queryConnectedDisplayIds(context),
            activeTargetDisplayId = CaracalHostService.activeTargetDisplayId,
        )

    private fun resolveGlobalPreference(
        preference: DisplayLaunchPreference,
        available: List<Int>,
        activeTargetDisplayId: Int?,
    ): Int =
        when (preference) {
            DisplayLaunchPreference.DEFAULT_DISPLAY -> Display.DEFAULT_DISPLAY
            DisplayLaunchPreference.EXTERNAL_DISPLAY ->
                available.firstOrNull { it != Display.DEFAULT_DISPLAY } ?: Display.DEFAULT_DISPLAY
            DisplayLaunchPreference.AUTO ->
                activeTargetDisplayId?.takeIf { it in available } ?: Display.DEFAULT_DISPLAY
        }

    private fun prefs(context: Context): SharedPreferences =
        context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
}
