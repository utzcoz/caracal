package dev.caracal.app

import android.content.Context
import android.provider.Settings
import androidx.compose.material3.MaterialTheme
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class ThemeSupportTest {
    @get:Rule val composeRule = createComposeRule()

    private val context: Context
        get() = ApplicationProvider.getApplicationContext()

    @Test
    fun themeModePreferencesAndResolution() {
        assertEquals(AppThemeMode.SYSTEM, AppThemeMode.fromPref(null))
        assertEquals(AppThemeMode.SYSTEM, AppThemeMode.fromPref("bogus"))
        assertEquals(AppThemeMode.LIGHT, AppThemeMode.fromPref("light"))
        assertEquals(AppThemeMode.DARK, AppThemeMode.fromPref("dark"))

        assertFalse(resolveDarkTheme(AppThemeMode.LIGHT, isSystemDark = true))
        assertTrue(resolveDarkTheme(AppThemeMode.DARK, isSystemDark = false))
        assertTrue(resolveDarkTheme(AppThemeMode.SYSTEM, isSystemDark = true))
        assertFalse(resolveDarkTheme(AppThemeMode.SYSTEM, isSystemDark = false))

        CaracalPreferences.setThemeMode(context, AppThemeMode.LIGHT)
        assertEquals(AppThemeMode.LIGHT, CaracalPreferences.getThemeMode(context))
        assertFalse(isDarkThemeActive(context))

        CaracalPreferences.setThemeMode(context, AppThemeMode.DARK)
        assertEquals(AppThemeMode.DARK, CaracalPreferences.getThemeMode(context))
        assertTrue(isDarkThemeActive(context))
    }

    @Test
    fun lightAndDarkThemeColorsAndPalettesHaveProperLuminance() {
        var lightBg = Color.Black
        var lightFg = Color.White
        var darkBg = Color.White
        var darkFg = Color.Black
        composeRule.setContent {
            CaracalExpressiveTheme(darkTheme = false) {
                lightBg = MaterialTheme.colorScheme.background
                lightFg = MaterialTheme.colorScheme.onBackground
            }
            CaracalExpressiveTheme(darkTheme = true) {
                darkBg = MaterialTheme.colorScheme.background
                darkFg = MaterialTheme.colorScheme.onBackground
            }
        }
        composeRule.waitForIdle()
        assertTrue(lightBg.luminance() > 0.8f)
        assertTrue(lightFg.luminance() < 0.2f)
        assertTrue(darkBg.luminance() < 0.1f)
        assertTrue(darkFg.luminance() > 0.8f)

        val lightChrome = PhoneWindowChrome.paletteFor(darkTheme = false)
        val darkChrome = PhoneWindowChrome.paletteFor(darkTheme = true)
        assertEquals("#F8F9FC", lightChrome.bg)
        assertEquals("#141A24", lightChrome.text)
        assertEquals("#141A24", darkChrome.bg)
        assertEquals("#F3F6FA", darkChrome.text)

        CaracalPreferences.setThemeMode(context, AppThemeMode.LIGHT)
        assertEquals("#F8F9FC", AppStoreViews.paletteFor(context).bg)
        CaracalPreferences.setThemeMode(context, AppThemeMode.DARK)
        assertEquals("#141A24", AppStoreViews.paletteFor(context).bg)
    }

    @Test
    @Config(sdk = [35], qualifiers = "w412dp-h2200dp")
    fun settingsScreenRendersThemeChipsAndDispatchesSelection() {
        Settings.Global.putString(context.contentResolver, "settings_enable_monitor_phantom_procs", "false")
        var chosen: AppThemeMode? = null
        composeRule.setContent {
            CaracalExpressiveTheme(darkTheme = false) {
                SettingsScreen(
                    adaptiveState = CaracalAdaptiveState(AdaptiveWidthClass.COMPACT, false, false),
                    state =
                        SettingsUiState(
                            hostArch = HostArchitecture.ARM64,
                            debianVersion = "13",
                            schemaVersion = 11,
                            compositorReady = true,
                            dnsSummary = "8.8.8.8",
                            landlockAbi = 5,
                            updateInfo = null,
                            isBusy = false,
                            isCheckingUpdates = false,
                            appVersionName = "0.5.0",
                            dynamicColorEnabled = false,
                            selectedThemeMode = AppThemeMode.SYSTEM,
                        ),
                    onCheckUpdates = {},
                    onUpgradePackages = {},
                    onToggleDynamicColor = {},
                    onOpenLicenses = {},
                    onResetConfirmed = {},
                    onOpenDiagnostics = {},
                    onSelectThemeMode = { chosen = it },
                )
            }
        }
        composeRule.onNodeWithText("Theme").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("Light").performScrollTo().performClick()
        assertEquals(AppThemeMode.LIGHT, chosen)
        composeRule.onNodeWithText("Dark").performScrollTo().performClick()
        assertEquals(AppThemeMode.DARK, chosen)
    }

    @Test
    @Config(sdk = [35], qualifiers = "zh-rCN")
    fun simplifiedChineseThemeStrings() {
        assertEquals("主题外观", context.getString(R.string.settings_theme_title))
        assertEquals("浅色", context.getString(R.string.settings_theme_light))
        assertEquals("深色", context.getString(R.string.settings_theme_dark))
    }

    @Test
    @Config(sdk = [35], qualifiers = "zh-rTW")
    fun traditionalChineseThemeStrings() {
        assertEquals("主題外觀", context.getString(R.string.settings_theme_title))
        assertEquals("淺色", context.getString(R.string.settings_theme_light))
        assertEquals("深色", context.getString(R.string.settings_theme_dark))
    }
}
