package dev.caracal.app

import android.content.Context
import android.provider.Settings
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.core.app.ApplicationProvider
import dev.caracal.backend.tracebox.DebianMirrorPreset
import dev.caracal.backend.tracebox.DebianMirrorSelection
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
class MirrorSettingsScreenTest {
    @get:Rule val composeRule = createComposeRule()

    private val context: Context
        get() = ApplicationProvider.getApplicationContext()

    @Test
    fun mirrorPreferencesRoundTrip() {
        val saved =
            DebianMirrorSelection(
                preset = DebianMirrorPreset.CUSTOM,
                customAptUri = " https://mirror.example.org/debian ",
                customSecurityUri = "https://sec.example.org/debian-security",
                customRootfsMirror = "https://proxy.example.org/",
            )
        CaracalPreferences.setMirrorSelection(context, saved)
        val loaded = CaracalPreferences.getMirrorSelection(context)
        assertEquals(DebianMirrorPreset.CUSTOM, loaded.preset)
        assertEquals("https://mirror.example.org/debian", loaded.customAptUri)
        assertEquals("https://sec.example.org/debian-security", loaded.customSecurityUri)
        assertEquals("https://proxy.example.org/", loaded.customRootfsMirror)
    }

    @Test
    fun mirrorValidationChecksCustomUrls() {
        assertTrue(isMirrorSelectionValid(DebianMirrorSelection(preset = DebianMirrorPreset.TUNA)))
        assertFalse(isMirrorSelectionValid(DebianMirrorSelection(preset = DebianMirrorPreset.CUSTOM)))
        assertTrue(
            isMirrorSelectionValid(
                DebianMirrorSelection(
                    preset = DebianMirrorPreset.CUSTOM,
                    customAptUri = "https://mirrors.tuna.tsinghua.edu.cn/debian",
                ),
            ),
        )
        assertFalse(
            isMirrorSelectionValid(
                DebianMirrorSelection(
                    preset = DebianMirrorPreset.CUSTOM,
                    customAptUri = "https://mirrors.tuna.tsinghua.edu.cn/debian",
                    customRootfsMirror = "not-a-url",
                ),
            ),
        )
    }

    @Test
    @Config(sdk = [35], qualifiers = "w1280dp-h800dp")
    fun mirrorScreenSelectsChinesePresetAndValidatesCustom() {
        var selection by mutableStateOf(DebianMirrorSelection.DEFAULT)
        var savedRefresh: Boolean? = null
        composeRule.setContent {
            CaracalExpressiveTheme {
                MirrorSettingsScreen(
                    adaptiveState = CaracalAdaptiveState(AdaptiveWidthClass.EXPANDED, false, false),
                    selection = selection,
                    isRootfsReady = true,
                    isProbing = false,
                    latencyMsByPreset = mapOf(DebianMirrorPreset.TUNA to 42L),
                    probedPresets = mapOf(DebianMirrorPreset.TUNA to true),
                    onSelectionChange = { selection = it },
                    onTestSpeed = {},
                    onSave = { savedRefresh = it },
                    onBack = {},
                )
            }
        }
        composeRule.onNodeWithText("Download Mirrors").assertIsDisplayed()
        composeRule.onNodeWithText("42 ms").assertIsDisplayed()
        composeRule.onNodeWithText("Tsinghua University (TUNA)").performClick()
        assertEquals(DebianMirrorPreset.TUNA, selection.preset)
        composeRule.onNodeWithText("Save & Refresh APT").assertIsEnabled().performClick()
        assertEquals(true, savedRefresh)

        composeRule.onNodeWithText("Custom Mirror").performScrollTo().performClick()
        composeRule.onNodeWithText("Save Mirror").assertIsNotEnabled()
    }

    @Test
    fun setupExposesMirrorControls() {
        Settings.Global.putString(context.contentResolver, "settings_enable_monitor_phantom_procs", "false")
        var setupMirrorClicked = false
        composeRule.setContent {
            CaracalExpressiveTheme {
                SetupScreen(
                    hostArch = HostArchitecture.ARM64,
                    state = SetupUiState(),
                    onInitialize = {},
                    selectedMirrorLabel = "USTC",
                    onConfigureMirror = { setupMirrorClicked = true },
                )
            }
        }
        composeRule.onNodeWithText("Mirror: USTC").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("Change").performScrollTo().performClick()
        assertTrue(setupMirrorClicked)
    }

    @Test
    fun settingsExposesMirrorControls() {
        Settings.Global.putString(context.contentResolver, "settings_enable_monitor_phantom_procs", "false")
        var settingsMirrorClicked = false
        composeRule.setContent {
            CaracalExpressiveTheme {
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
                            mirrorLabel = "Alibaba Cloud",
                        ),
                    onCheckUpdates = {},
                    onUpgradePackages = {},
                    onToggleDynamicColor = {},
                    onOpenLicenses = {},
                    onResetConfirmed = {},
                    onOpenDiagnostics = {},
                    onOpenMirrors = { settingsMirrorClicked = true },
                )
            }
        }
        composeRule.onNodeWithText("Download Mirrors").performScrollTo().performClick()
        assertTrue(settingsMirrorClicked)
    }

    @Test
    @Config(sdk = [35], qualifiers = "zh-rCN")
    fun simplifiedChineseMirrorStrings() {
        assertEquals("下载镜像源", context.getString(R.string.mirror_title))
        assertEquals("清华大学（TUNA）", context.getString(R.string.mirror_preset_tuna))
        assertEquals("测速", context.getString(R.string.mirror_test_speed))
    }

    @Test
    @Config(sdk = [35], qualifiers = "zh-rTW")
    fun traditionalChineseMirrorStrings() {
        assertEquals("下載鏡像站", context.getString(R.string.mirror_title))
        assertEquals("清華大學（TUNA）", context.getString(R.string.mirror_preset_tuna))
        assertEquals("測速", context.getString(R.string.mirror_test_speed))
    }
}
