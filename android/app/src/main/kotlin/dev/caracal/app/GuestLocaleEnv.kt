package dev.caracal.app

import android.content.Context
import java.util.Locale

private val COUNTRY_TO_XKB_LAYOUT =
    mapOf(
        "DE" to "de",
        "FR" to "fr",
        "GB" to "gb",
        "ES" to "es",
        "IT" to "it",
        "JP" to "jp",
        "KR" to "kr",
        "BR" to "br",
        "RU" to "ru",
        "PL" to "pl",
        "SE" to "se",
        "NO" to "no",
        "DK" to "dk",
        "FI" to "fi",
        "PT" to "pt",
        "CH" to "ch",
        "NL" to "nl",
        "CZ" to "cz",
        "TR" to "tr",
    )

internal fun resolveCompositorXkbLayout(context: Context): String? =
    resolveCompositorXkbLayout(AppLanguageManager.resolveEffectiveLocale(context))

internal fun resolveCompositorXkbLayout(locale: Locale): String? =
    COUNTRY_TO_XKB_LAYOUT[locale.country.uppercase(Locale.ROOT)]

internal fun resolveGuestLocaleEnv(context: Context): Map<String, String> =
    resolveGuestLocaleEnv(AppLanguageManager.resolveEffectiveLocale(context))

internal fun resolveGuestLocaleEnv(locale: Locale): Map<String, String> {
    val lang = locale.language.lowercase(Locale.ROOT)
    val country = locale.country.uppercase(Locale.ROOT)
    val script = locale.script
    val (caracalLocale, gettextLanguage) =
        when {
            lang == "zh" && (country == "HK" || country == "MO") -> "zh_HK.UTF-8" to "zh_HK:zh_TW:zh"
            lang == "zh" && (country == "TW" || script.equals("Hant", ignoreCase = true)) ->
                "zh_TW.UTF-8" to "zh_TW:zh_HK:zh"
            lang == "zh" -> "zh_CN.UTF-8" to "zh_CN:zh"
            lang.isEmpty() -> "C.UTF-8" to ""
            country.isNotEmpty() -> "${lang}_$country.UTF-8" to "${lang}_$country:$lang"
            else -> "$lang.UTF-8" to lang
        }
    return buildMap {
        put("LANG", "C.UTF-8")
        put("LC_CTYPE", "C.UTF-8")
        put("CARACAL_LOCALE", caracalLocale)
        if (gettextLanguage.isNotEmpty()) {
            put("LANGUAGE", gettextLanguage)
        }
        put("GTK_IM_MODULE", "wayland")
        put("QT_IM_MODULE", "wayland")
        put("SDL_IM_MODULE", "wayland")
        put("GLFW_IM_MODULE", "wayland")
        put("ELECTRON_OZONE_PLATFORM_HINT", "wayland")
    }
}
