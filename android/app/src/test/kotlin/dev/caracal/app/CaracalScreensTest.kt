package dev.caracal.app

import android.content.Context
import android.provider.Settings
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class CaracalScreensTest {
    @get:Rule val composeRule = createComposeRule()

    private val context: Context
        get() = ApplicationProvider.getApplicationContext()

    @Test
    fun setupScreenShowsBackgroundProcessHintOnlyWhenEnabled() {
        Settings.Global.putString(context.contentResolver, PHANTOM_KEY, "true")
        composeRule.setContent {
            CaracalExpressiveTheme {
                SetupScreen(
                    hostArch = HostArchitecture.ARM64,
                    state = SetupUiState(),
                    onInitialize = {},
                )
            }
        }
        composeRule.onNodeWithText("Background Process Limit").assertExists()
    }

    @Test
    fun setupScreenHidesBackgroundProcessHintWhenDisabled() {
        Settings.Global.putString(context.contentResolver, PHANTOM_KEY, "false")
        composeRule.setContent {
            CaracalExpressiveTheme {
                SetupScreen(
                    hostArch = HostArchitecture.ARM64,
                    state = SetupUiState(),
                    onInitialize = {},
                )
            }
        }
        composeRule.onNodeWithText("Background Process Limit").assertDoesNotExist()
    }

    @Test
    @Config(sdk = [35], qualifiers = "w900dp-h700dp")
    fun setupScreenExpandedDisplaysTwoPaneCapabilities() {
        Settings.Global.putString(context.contentResolver, PHANTOM_KEY, "false")
        composeRule.setContent {
            CaracalExpressiveTheme {
                SetupScreen(
                    hostArch = HostArchitecture.ARM64,
                    state = SetupUiState(),
                    onInitialize = {},
                )
            }
        }
        composeRule.onNodeWithText("Welcome to Caracal").assertIsDisplayed()
        composeRule.onNodeWithText("Native Wayland Windows").assertIsDisplayed()
        composeRule.onNodeWithText("Set Up Linux Environment").assertIsDisplayed()
    }

    @Test
    fun appsScreenShowsUninstallConfirmationDialog() {
        var uninstalledId: String? = null
        val apps = sampleApps()
        composeRule.setContent {
            CaracalExpressiveTheme {
                AppsScreen(
                    adaptiveState = CaracalAdaptiveState(AdaptiveWidthClass.COMPACT, false, false),
                    hostArch = HostArchitecture.ARM64,
                    debianVersion = "13",
                    compatibleApps = apps,
                    installedPackages = setOf("foot"),
                    activeOperation = null,
                    onRefresh = {},
                    onOpenStore = {},
                    actions =
                        AppActionCallbacks(
                            onInstall = {},
                            onUninstall = { uninstalledId = it.id },
                            onLaunch = {},
                            onPin = {},
                        ),
                )
            }
        }
        composeRule.onNodeWithText("Uninstall").performClick()
        composeRule.onNodeWithText("Uninstall Foot Terminal?").assertIsDisplayed()
        composeRule.onAllNodesWithText("Uninstall")[1].performClick()
        assertEquals("foot", uninstalledId)
    }

    @Test
    @Config(sdk = [35], qualifiers = "w1280dp-h800dp")
    fun storeScreenFiltersCategoriesAndShowsExpandedDetailPane() {
        val apps = sampleApps()
        val activeOp =
            ActiveAppOperation(
                appId = "vlc",
                message = "Installing VLC Media Player\u2026",
                detail = "Unpacking vlc...",
                buttonLabel = "Installing\u2026",
            )
        composeRule.setContent {
            CaracalExpressiveTheme {
                StoreScreen(
                    adaptiveState = CaracalAdaptiveState(AdaptiveWidthClass.EXPANDED, false, false),
                    hostArch = HostArchitecture.ARM64,
                    compatibleApps = apps,
                    hiddenCount = 1,
                    installedPackages = setOf("foot"),
                    activeOperation = activeOp,
                    logLines = emptyList(),
                    actions = AppActionCallbacks({}, {}, {}, {}),
                )
            }
        }
        composeRule.onNodeWithText("App Store").assertIsDisplayed()
        composeRule.onNodeWithText("Verified Catalog").assertIsDisplayed()
        composeRule.onNodeWithText("Display Profile").assertIsDisplayed()
        composeRule.onNodeWithText("Installing VLC Media Player\u2026").assertIsDisplayed()
        composeRule.onAllNodesWithText("Unpacking vlc...")[0].assertIsDisplayed()
        composeRule.onAllNodesWithText("Installing\u2026").onLast().assertIsDisplayed()

        composeRule.onAllNodesWithText("Audio & Video")[0].performClick()
        composeRule.onAllNodesWithText("VLC Media Player")[0].assertIsDisplayed()
        composeRule.onAllNodesWithText("Installing\u2026")[0].assertIsDisplayed()
        composeRule.onNodeWithText("Foot Terminal").assertDoesNotExist()
    }

    @Test
    @Config(sdk = [35], qualifiers = "w412dp-h2200dp")
    fun settingsScreenHidesDisabledHintAndOpensLicenses() {
        Settings.Global.putString(context.contentResolver, PHANTOM_KEY, "false")
        val openedLicenseIds = mutableListOf<String?>()
        composeRule.setContent {
            CaracalExpressiveTheme {
                SettingsScreen(
                    adaptiveState = CaracalAdaptiveState(AdaptiveWidthClass.COMPACT, false, false),
                    state =
                        SettingsUiState(
                            hostArch = HostArchitecture.ARM64,
                            debianVersion = "13",
                            schemaVersion = 3,
                            compositorReady = true,
                            dnsSummary = "8.8.8.8",
                            landlockAbi = 5,
                            updateInfo = null,
                            isBusy = false,
                            isCheckingUpdates = false,
                            appVersionName = "0.5.0",
                            dynamicColorEnabled = false,
                        ),
                    onCheckUpdates = {},
                    onUpgradePackages = {},
                    onToggleDynamicColor = {},
                    onOpenLicenses = { openedLicenseIds.add(it) },
                    onResetConfirmed = {},
                    onOpenDiagnostics = {},
                )
            }
        }
        composeRule.onNodeWithText("SOFTWARE UPDATES").assertIsDisplayed()
        composeRule.onNodeWithText("KDE Plasma 6").assertExists()
        composeRule.onNodeWithText("Background Process Limit").assertDoesNotExist()
        composeRule.onNodeWithText("On-device AI window upscaling").assertExists()

        composeRule.onNodeWithText("Open-Source Licenses").performScrollTo().performClick()
        composeRule.onNodeWithText("Caracal License").performScrollTo().performClick()
        assertEquals(2, openedLicenseIds.size)
        assertNull(openedLicenseIds[0])
        assertEquals(LicenseRepository.CARACAL_ID, openedLicenseIds[1])
    }

    @Test
    @Config(sdk = [35], qualifiers = "w900dp-h800dp")
    fun licensesScreenMediumDisplaysTwoPaneAndFiltersSearch() {
        composeRule.setContent {
            CaracalExpressiveTheme {
                LicensesScreen(
                    adaptiveState = CaracalAdaptiveState(AdaptiveWidthClass.MEDIUM, false, false),
                    initialEntryId = null,
                    onBack = {},
                )
            }
        }
        composeRule.onNodeWithText("Open-Source Licenses").assertIsDisplayed()
        composeRule.onAllNodesWithText("Caracal Desktop Runtime")[0].assertIsDisplayed()
        composeRule.onNodeWithText("Apache License", substring = true).assertExists()

        composeRule.onNodeWithText("Search components or licenses").performTextInput("wayland")
        composeRule.onAllNodesWithText("wayland-rs")[0].assertIsDisplayed()
    }

    @Test
    fun licensesScreenCompactOpensDetailOnSelection() {
        composeRule.setContent {
            CaracalExpressiveTheme {
                LicensesScreen(
                    adaptiveState = CaracalAdaptiveState(AdaptiveWidthClass.COMPACT, false, false),
                    initialEntryId = null,
                    onBack = {},
                )
            }
        }
        composeRule.onNodeWithText("Caracal Desktop Runtime").performClick()
        composeRule.onNodeWithText("Version 2.0, January 2004", substring = true).assertExists()
        assertTrue(
            composeRule.onNodeWithContentDescription("Navigate back").fetchSemanticsNode().id > 0,
        )
    }

    private fun sampleApps(): List<CatalogManager.CatalogApp> =
        listOf(
            CatalogManager.CatalogApp(
                id = "foot",
                name = "Foot Terminal",
                summary = "Lightweight Wayland terminal emulator.",
                packageName = "foot",
                version = "1.0",
                exec = "foot",
                packages = listOf("foot"),
                categories = listOf("System", "TerminalEmulator"),
                quirkProfile = "wayland-native",
                architectures = setOf(HostArchitecture.ARM64, HostArchitecture.X86_64),
            ),
            CatalogManager.CatalogApp(
                id = "vlc",
                name = "VLC Media Player",
                summary = "Multimedia player supporting audio and video formats.",
                packageName = "vlc",
                version = "3.0",
                exec = "vlc",
                packages = listOf("vlc"),
                categories = listOf("AudioVideo", "Player"),
                quirkProfile = "qt-wayland",
                architectures = setOf(HostArchitecture.ARM64, HostArchitecture.X86_64),
            ),
        )

    companion object {
        private const val PHANTOM_KEY = "settings_enable_monitor_phantom_procs"
    }
}
