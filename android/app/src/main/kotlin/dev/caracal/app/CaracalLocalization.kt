package dev.caracal.app

import android.app.LocaleManager
import android.content.Context
import android.os.Build
import android.os.LocaleList
import androidx.compose.runtime.Composable
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import java.util.Locale

internal enum class AppLanguage(val tag: String?) {
    SYSTEM(null),
    ENGLISH("en"),
    CHINESE_SIMPLIFIED("zh-CN"),
    CHINESE_HK("zh-HK"),
    CHINESE_TW("zh-TW"),
}

internal object AppLanguageManager {
    fun currentLanguage(context: Context): AppLanguage {
        val locales =
            try {
                context.getSystemService(LocaleManager::class.java)?.applicationLocales
            } catch (_: SecurityException) {
                null
            } catch (_: IllegalStateException) {
                null
            }
        val first = locales?.takeIf { !it.isEmpty }?.get(0) ?: return AppLanguage.SYSTEM
        return when {
            first.language.equals("zh", ignoreCase = true) ->
                when {
                    first.country.equals("HK", ignoreCase = true) ||
                        first.country.equals("MO", ignoreCase = true) -> AppLanguage.CHINESE_HK
                    first.country.equals("TW", ignoreCase = true) ||
                        first.script.equals("Hant", ignoreCase = true) -> AppLanguage.CHINESE_TW
                    else -> AppLanguage.CHINESE_SIMPLIFIED
                }
            first.language.equals("en", ignoreCase = true) -> AppLanguage.ENGLISH
            else -> AppLanguage.SYSTEM
        }
    }

    fun applyLanguage(context: Context, language: AppLanguage) {
        val manager = context.getSystemService(LocaleManager::class.java) ?: return
        val localeList =
            if (language.tag == null) {
                LocaleList.getEmptyLocaleList()
            } else {
                LocaleList.forLanguageTags(language.tag)
            }
        manager.applicationLocales = localeList
    }

    fun resolveEffectiveLocale(context: Context): Locale {
        val appLocales =
            try {
                context.getSystemService(LocaleManager::class.java)?.applicationLocales
            } catch (_: SecurityException) {
                null
            } catch (_: IllegalStateException) {
                null
            }
        if (appLocales != null && !appLocales.isEmpty) {
            return appLocales[0]
        }
        val configLocales = context.resources.configuration.locales
        return if (!configLocales.isEmpty) configLocales[0] else Locale.getDefault()
    }
}

private val CATEGORY_LABEL_RES: Map<String, Int> =
    mapOf(
        "All" to R.string.cat_all,
        "Installed" to R.string.cat_installed,
        "Development" to R.string.cat_development,
        "Network" to R.string.cat_network,
        "Office" to R.string.cat_office,
        "Graphics" to R.string.cat_graphics,
        "AudioVideo" to R.string.cat_audio_video,
        "Science" to R.string.cat_science,
        "Education" to R.string.cat_education,
        "Game" to R.string.cat_game,
        "Utility" to R.string.cat_utility,
        "System" to R.string.cat_system,
        "TextEditor" to R.string.cat_text_editor,
        "TerminalEmulator" to R.string.cat_terminal,
        "WebBrowser" to R.string.cat_web_browser,
        "RasterGraphics" to R.string.cat_graphics,
        "3DGraphics" to R.string.cat_3d_graphics,
        "IDE" to R.string.cat_ide,
        "Player" to R.string.cat_player,
        "Emulator" to R.string.cat_emulator,
    )

internal fun localizedCategoryLabel(context: Context, raw: String): String {
    val resId = CATEGORY_LABEL_RES[raw] ?: return raw
    return context.getString(resId)
}

@Composable
internal fun localizedCategoryLabel(raw: String): String {
    val resId = CATEGORY_LABEL_RES[raw] ?: return raw
    return stringResource(resId)
}

@Composable
internal fun localizedAppCount(count: Int): String = pluralStringResource(R.plurals.app_count, count, count)

@Composable
internal fun localizedUpdateCount(count: Int): String =
    when (count) {
        0 -> stringResource(R.string.updates_up_to_date)
        else -> pluralStringResource(R.plurals.updates_available, count, count)
    }

@Composable
internal fun localizedPackageSourceLabel(spec: CatalogManager.ResolvedAppSpec): String =
    stringResource(
        when {
            spec.archiveUrl != null -> R.string.source_direct_archive
            spec.npmPackage != null -> R.string.source_npm_registry
            spec.debUrl != null -> R.string.source_direct_pkg
            else -> R.string.source_debian_repo
        },
    )

@Composable
internal fun localizedLicenseCategoryLabel(category: LicenseCategory): String =
    stringResource(
        when (category) {
            LicenseCategory.ALL -> R.string.license_cat_all
            LicenseCategory.CARACAL -> R.string.license_cat_caracal
            LicenseCategory.ANDROID -> R.string.license_cat_android
            LicenseCategory.RUST -> R.string.license_cat_rust
            LicenseCategory.LINUX -> R.string.license_cat_linux
        },
    )

internal fun localizedDnsSummary(context: Context, raw: String): String {
    val searchMarker = " (search: "
    val searchStart = raw.indexOf(searchMarker)
    val hasSearch = searchStart >= 0 && raw.endsWith(")")
    val basePart = if (hasSearch) raw.substring(0, searchStart) else raw
    val searchDomains =
        if (hasSearch) raw.substring(searchStart + searchMarker.length, raw.length - 1) else null
    val fallbackPrefix = "Fallback: "
    val formattedBase =
        if (basePart.startsWith(fallbackPrefix)) {
            context.getString(R.string.dns_fallback_prefix, basePart.removePrefix(fallbackPrefix))
        } else {
            basePart
        }
    return if (!searchDomains.isNullOrBlank()) {
        context.getString(R.string.dns_search_suffix, formattedBase, searchDomains)
    } else {
        formattedBase
    }
}

internal fun localizedMigrationMessage(context: Context, raw: String): String {
    val migratedPrefix = "Migrated runtime to "
    val rollbackPrefix = "Migration failed and rolled back: "
    return when {
        raw == "Backing up previous Caracal runtime..." -> context.getString(R.string.migrating_step_backup)
        raw == "Applying Caracal guest runtime overlay..." ->
            context.getString(R.string.migrating_step_overlay)
        raw.startsWith(rollbackPrefix) ->
            context.getString(R.string.migrating_rollback_summary, raw.removePrefix(rollbackPrefix))
        raw.startsWith(migratedPrefix) && raw.endsWith(")") -> {
            val rest = raw.removePrefix(migratedPrefix)
            val paren = rest.lastIndexOf(" (")
            if (paren > 0) {
                context.getString(
                    R.string.migrating_done_summary,
                    rest.substring(0, paren),
                    rest.substring(paren + 2, rest.length - 1),
                )
            } else {
                raw
            }
        }
        else -> raw
    }
}

@Composable
internal fun localizedPhantomSummary(status: PhantomProcessDetector.Status): String {
    val raw = status.summary
    return when {
        raw.contains("active by default") ->
            stringResource(R.string.phantom_status_default, Build.VERSION.RELEASE)
        raw.contains("disabled") -> stringResource(R.string.phantom_status_disabled)
        raw.contains("enabled") -> stringResource(R.string.phantom_status_enabled)
        raw.contains("unknown") -> stringResource(R.string.phantom_status_unknown)
        raw.contains("unavailable") -> stringResource(R.string.phantom_status_unavailable)
        else -> raw
    }
}
