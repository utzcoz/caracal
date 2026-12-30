package dev.caracal.app

import android.content.Context
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.provider.Settings
import android.view.View
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView
import androidx.compose.material3.SnackbarHostState
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class AdaptiveI18nUiTest {
    @get:Rule val composeRule = createComposeRule()

    private val context: Context
        get() = ApplicationProvider.getApplicationContext()

    @Test
    fun manifestDeclaresSupportsRtl() {
        val flags = context.applicationInfo.flags
        assertTrue(
            "Expected android:supportsRtl=\"true\" in AndroidManifest.xml",
            (flags and ApplicationInfo.FLAG_SUPPORTS_RTL) != 0,
        )
    }

    @Test
    @Config(sdk = [35], qualifiers = "ar-ldrtl-w412dp-h915dp")
    fun screensComposeCleanlyUnderRtlLayoutDirection() {
        Settings.Global.putString(context.contentResolver, PHANTOM_KEY, "true")
        var observedDirection: LayoutDirection? = null
        composeRule.setContent {
            observedDirection = LocalLayoutDirection.current
            CaracalExpressiveTheme {
                val snackbar = remember { SnackbarHostState() }
                AdaptiveShell(
                    adaptiveState = CaracalAdaptiveState(AdaptiveWidthClass.COMPACT, false, false),
                    activeTab = MainActivity.Tab.APPS,
                    installedAppCount = 1,
                    hasUpdates = true,
                    appVersionName = "0.5.0",
                    onSelectTab = {},
                    snackbarHostState = snackbar,
                ) {
                    AppsScreen(
                        adaptiveState = CaracalAdaptiveState(AdaptiveWidthClass.COMPACT, false, false),
                        hostArch = HostArchitecture.ARM64,
                        debianVersion = "13",
                        compatibleApps = sampleVerboseApps(),
                        installedPackages = setOf("kde-plasma-desktop", "plasma-workspace-wayland"),
                        activeOperation = null,
                        onRefresh = {},
                        onOpenStore = {},
                        actions = AppActionCallbacks({}, {}, {}, {}),
                    )
                }
            }
        }
        assertEquals(LayoutDirection.Rtl, observedDirection)
        composeRule.onAllNodesWithText("Apps")[0].assertIsDisplayed()
        composeRule.onNodeWithText("KDE Plasma 6 Desktop", substring = true).assertIsDisplayed()
    }

    @Test
    @Config(sdk = [35], qualifiers = "ar-ldrtl-w1280dp-h800dp")
    fun expandedRtlShellStoreSettingsAndLicensesCompose() {
        Settings.Global.putString(context.contentResolver, PHANTOM_KEY, "false")
        var observedDirection: LayoutDirection? = null
        composeRule.setContent {
            observedDirection = LocalLayoutDirection.current
            CaracalExpressiveTheme {
                val snackbar = remember { SnackbarHostState() }
                AdaptiveShell(
                    adaptiveState = CaracalAdaptiveState(AdaptiveWidthClass.EXPANDED, false, false),
                    activeTab = MainActivity.Tab.STORE,
                    installedAppCount = 1,
                    hasUpdates = false,
                    appVersionName = "0.5.0",
                    onSelectTab = {},
                    snackbarHostState = snackbar,
                ) {
                    StoreScreen(
                        adaptiveState = CaracalAdaptiveState(AdaptiveWidthClass.EXPANDED, false, false),
                        hostArch = HostArchitecture.ARM64,
                        compatibleApps = sampleVerboseApps(),
                        hiddenCount = 1,
                        installedPackages = setOf("kde-plasma-desktop", "plasma-workspace-wayland"),
                        activeOperation = null,
                        logLines = emptyList(),
                        actions = AppActionCallbacks({}, {}, {}, {}),
                    )
                }
            }
        }
        assertEquals(LayoutDirection.Rtl, observedDirection)
        composeRule.onNodeWithText("App Store").assertIsDisplayed()
        composeRule.onNodeWithText("Verified Catalog").assertIsDisplayed()
    }

    @Test
    @Config(sdk = [35], qualifiers = "w320dp-h640dp")
    fun narrowPhoneWithLargeFontScaleKeepsSetupCtaAccessible() {
        Settings.Global.putString(context.contentResolver, PHANTOM_KEY, "false")
        composeRule.setContent {
            val base = LocalDensity.current
            CompositionLocalProvider(LocalDensity provides Density(base.density, fontScale = 1.5f)) {
                CaracalExpressiveTheme {
                    SetupScreen(
                        hostArch = HostArchitecture.ARM64,
                        state = SetupUiState(),
                        onInitialize = {},
                    )
                }
            }
        }
        val ctaBounds =
            composeRule
                .onNodeWithText("Set Up Linux Environment")
                .performScrollTo()
                .assertIsDisplayed()
                .getUnclippedBoundsInRoot()
        val ctaHeight = ctaBounds.bottom - ctaBounds.top
        assertTrue(
            "CTA height should be >= 54dp at 1.5x font scale, got $ctaHeight",
            ctaHeight >= 54.dp,
        )
    }

    @Test
    @Config(sdk = [35], qualifiers = "w320dp-h640dp")
    fun narrowPhoneLargeFontStacksResponsiveKeyValueRow() {
        Settings.Global.putString(context.contentResolver, PHANTOM_KEY, "false")
        composeRule.setContent {
            val base = LocalDensity.current
            CompositionLocalProvider(LocalDensity provides Density(base.density, fontScale = 1.5f)) {
                CaracalExpressiveTheme {
                    SettingsScreen(
                        adaptiveState = CaracalAdaptiveState(AdaptiveWidthClass.COMPACT, false, false),
                        state =
                            SettingsUiState(
                                hostArch = HostArchitecture.ARM64,
                                debianVersion = "13",
                                schemaVersion = 4,
                                compositorReady = true,
                                dnsSummary = "2001:4860:4860::8888, 8.8.8.8 (search: corp.internal.local)",
                                landlockAbi = 5,
                                updateInfo = null,
                                isBusy = false,
                                isCheckingUpdates = false,
                                appVersionName = "0.5.0-beta.2",
                                dynamicColorEnabled = false,
                            ),
                        onCheckUpdates = {},
                        onUpgradePackages = {},
                        onToggleDynamicColor = {},
                        onOpenLicenses = {},
                        onResetConfirmed = {},
                        onOpenDiagnostics = {},
                    )
                }
            }
        }
        val labelNode = composeRule.onNodeWithText("Operating System").performScrollTo()
        val valueNode = composeRule.onNodeWithText("Debian 13").performScrollTo()
        val labelBounds = labelNode.getUnclippedBoundsInRoot()
        val valueBounds = valueNode.getUnclippedBoundsInRoot()
        assertTrue(
            "Expected value (${valueBounds.top}) to stack below label (${labelBounds.bottom})",
            valueBounds.top >= labelBounds.bottom - 2.dp,
        )
    }

    @Test
    @Config(sdk = [35], qualifiers = "w640dp-h800dp")
    fun mediumWidthStoreUsesAdaptiveGridAndDialogScrolls() {
        composeRule.setContent {
            val base = LocalDensity.current
            CompositionLocalProvider(LocalDensity provides Density(base.density, fontScale = 1.35f)) {
                CaracalExpressiveTheme {
                    StoreScreen(
                        adaptiveState = CaracalAdaptiveState(AdaptiveWidthClass.MEDIUM, false, false),
                        hostArch = HostArchitecture.ARM64,
                        compatibleApps = sampleVerboseApps(),
                        hiddenCount = 0,
                        installedPackages = setOf("kde-plasma-desktop", "plasma-workspace-wayland"),
                        activeOperation = null,
                        logLines = emptyList(),
                        actions = AppActionCallbacks({}, {}, {}, {}),
                    )
                }
            }
        }
        composeRule.onNodeWithText("App Store").assertIsDisplayed()
        composeRule.onNodeWithText("KDE Plasma 6 Desktop", substring = true).performClick()
        composeRule.onNodeWithText("Display Profile").assertExists()
        composeRule.onAllNodesWithText("Uninstall")[0].assertExists()
    }

    @Test
    @Config(sdk = [35], qualifiers = "w1280dp-h560dp")
    fun expandedShortHeightScreensScrollCleanly() {
        Settings.Global.putString(context.contentResolver, PHANTOM_KEY, "false")
        composeRule.setContent {
            val base = LocalDensity.current
            CompositionLocalProvider(LocalDensity provides Density(base.density, fontScale = 1.3f)) {
                CaracalExpressiveTheme {
                    val snackbar = remember { SnackbarHostState() }
                    AdaptiveShell(
                        adaptiveState = CaracalAdaptiveState(AdaptiveWidthClass.EXPANDED, false, false),
                        activeTab = MainActivity.Tab.SETTINGS,
                        installedAppCount = 12,
                        hasUpdates = true,
                        appVersionName = "0.5.0",
                        onSelectTab = {},
                        snackbarHostState = snackbar,
                    ) {
                        SettingsScreen(
                            adaptiveState = CaracalAdaptiveState(AdaptiveWidthClass.EXPANDED, false, false),
                            state =
                                SettingsUiState(
                                    hostArch = HostArchitecture.ARM64,
                                    debianVersion = "13",
                                    schemaVersion = 4,
                                    compositorReady = true,
                                    dnsSummary = "8.8.8.8",
                                    landlockAbi = 5,
                                    updateInfo = SystemUpdateInfo(5, listOf("a"), "5 updates available"),
                                    isBusy = false,
                                    isCheckingUpdates = false,
                                    appVersionName = "0.5.0",
                                    dynamicColorEnabled = false,
                                ),
                            onCheckUpdates = {},
                            onUpgradePackages = {},
                            onToggleDynamicColor = {},
                            onOpenLicenses = {},
                            onResetConfirmed = {},
                            onOpenDiagnostics = {},
                        )
                    }
                }
            }
        }
        composeRule.onNodeWithText("Caracal 0.5.0").assertIsDisplayed()
        composeRule.onNodeWithText("About & Legal").performScrollTo().performClick()
        composeRule.onNodeWithText("Open-Source Licenses").assertExists()
    }

    @Test
    @Config(sdk = [35], qualifiers = "w320dp-h640dp-port")
    fun compactPhoneWindowChromeRendersUnderLargeFontScale() {
        val intent =
            Intent(context, CaracalWindowActivity::class.java).apply {
                putExtra(
                    CaracalWindowActivity.EXTRA_WINDOW_TITLE,
                    "Very Long Localized Desktop Application Title",
                )
            }
        val controller = Robolectric.buildActivity(CaracalWindowActivity::class.java, intent)
        val activity = controller.get()
        activity.resources.configuration.fontScale = 1.5f
        controller.create()
        try {
            val bar = activity.window.decorView.findViewWithTag<LinearLayout>(PhoneWindowChrome.PHONE_BAR_TAG)
            val widthSpec = View.MeasureSpec.makeMeasureSpec(320, View.MeasureSpec.EXACTLY)
            val heightSpec = View.MeasureSpec.makeMeasureSpec(640, View.MeasureSpec.AT_MOST)
            bar.measure(widthSpec, heightSpec)
            bar.layout(0, 0, bar.measuredWidth, bar.measuredHeight)

            val title = bar.getChildAt(0) as TextView
            val buttons = (1 until bar.childCount).map { bar.getChildAt(it) as Button }
            assertEquals(3, buttons.size)
            assertTrue("Title must remain visible", title.measuredWidth > 0)
            for (button in buttons) {
                assertTrue("Button '${button.text}' must have non-zero size", button.measuredWidth > 0)
                assertTrue("Button '${button.text}' must have non-zero height", button.measuredHeight > 0)
            }
        } finally {
            controller.destroy()
        }
    }

    private fun sampleVerboseApps(): List<CatalogManager.CatalogApp> =
        listOf(
            CatalogManager.CatalogApp(
                id = "kde-plasma-desktop",
                name = "KDE Plasma 6 Desktop Environment (Wayland Session)",
                summary =
                    "A comprehensive cross-platform desktop suite with verbose localized summary " +
                        "text designed to wrap across multiple lines on compact screens.",
                packageName = "kde-plasma-desktop",
                version = "6.3",
                exec = "caracal-kde-session",
                packages = listOf("kde-plasma-desktop", "plasma-workspace-wayland"),
                categories = listOf("System", "Utility", "Development"),
                quirkProfile = "qt-wayland",
                architectures = setOf(HostArchitecture.ARM64, HostArchitecture.X86_64),
            ),
            CatalogManager.CatalogApp(
                id = "vlc",
                name = "VLC Media Player",
                summary = "Versatile multimedia player supporting audio and video codecs.",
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
