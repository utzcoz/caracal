package dev.caracal.app

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.Settings
import android.widget.Button
import android.widget.LinearLayout
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.test.core.app.ApplicationProvider
import java.io.File
import java.util.Locale
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowAlertDialog

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "zh-rCN")
class ChineseLocalizationTest {
    @get:Rule val composeRule = createComposeRule()

    private val context: Context
        get() = ApplicationProvider.getApplicationContext()

    @Test
    fun simplifiedChineseSetupAndAppsAndUninstallDialog() {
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
        composeRule.onNodeWithText("欢迎使用 Caracal").assertIsDisplayed()
        composeRule.onNodeWithText("配置 Linux 环境").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("后台进程限制").assertExists()
    }

    @Test
    fun simplifiedChineseAppsScreenAndUninstallDialog() {
        composeRule.setContent {
            CaracalExpressiveTheme {
                AppsScreen(
                    adaptiveState = CaracalAdaptiveState(AdaptiveWidthClass.COMPACT, false, false),
                    hostArch = HostArchitecture.ARM64,
                    debianVersion = "13",
                    compatibleApps = sampleApps(),
                    installedPackages = setOf("foot"),
                    activeOperation = null,
                    onRefresh = {},
                    onOpenStore = {},
                    actions = AppActionCallbacks({}, {}, {}, {}),
                )
            }
        }
        composeRule.onNodeWithText("应用").assertIsDisplayed()
        composeRule.onNodeWithText("已安装应用").assertIsDisplayed()
        composeRule.onNodeWithText("启动").assertIsDisplayed()
        composeRule.onNodeWithText("固定到桌面").assertIsDisplayed()
        composeRule.onNodeWithText("卸载").performClick()
        composeRule.onNodeWithText("卸载 Foot Terminal？").assertIsDisplayed()
    }

    @Test
    @Config(sdk = [35], qualifiers = "zh-rCN-w1280dp-h800dp")
    fun simplifiedChineseStoreScreenRendersTranslatedLabels() {
        composeRule.setContent {
            CaracalExpressiveTheme {
                StoreScreen(
                    adaptiveState = CaracalAdaptiveState(AdaptiveWidthClass.EXPANDED, false, false),
                    hostArch = HostArchitecture.ARM64,
                    compatibleApps = sampleApps(),
                    hiddenCount = 1,
                    installedPackages = setOf("foot"),
                    activeOperation = null,
                    logLines = emptyList(),
                    actions = AppActionCallbacks({}, {}, {}, {}),
                )
            }
        }
        composeRule.onNodeWithText("应用商店").assertIsDisplayed()
        composeRule.onNodeWithText("已签名验证目录").assertIsDisplayed()
        composeRule.onAllNodesWithText("影音")[0].assertIsDisplayed()
        composeRule.onNodeWithText("显示配置").assertIsDisplayed()
    }

    @Test
    @Config(sdk = [35], qualifiers = "zh-rCN-w412dp-h2200dp")
    fun simplifiedChineseSettingsShowsLanguageOptions() {
        Settings.Global.putString(context.contentResolver, PHANTOM_KEY, "false")
        composeRule.setContent {
            CaracalExpressiveTheme {
                SettingsScreen(
                    adaptiveState = CaracalAdaptiveState(AdaptiveWidthClass.COMPACT, false, false),
                    state = sampleSettingsState(),
                    onCheckUpdates = {},
                    onUpgradePackages = {},
                    onToggleDynamicColor = {},
                    onOpenLicenses = {},
                    onResetConfirmed = {},
                    onOpenDiagnostics = {},
                )
            }
        }
        composeRule.onNodeWithText("设置").assertIsDisplayed()
        composeRule.onNodeWithText("软件更新").assertIsDisplayed()
        composeRule.onNodeWithText("外观").assertIsDisplayed()
        composeRule.onNodeWithText("语言").assertIsDisplayed()
        composeRule.onNodeWithText("简体中文").assertIsDisplayed()
        composeRule.onNodeWithText("繁體中文（香港）").assertIsDisplayed()
        composeRule.onNodeWithText("繁體中文（台灣）").assertIsDisplayed()
        composeRule.onNodeWithText("端侧 AI 窗口超分").assertExists()
        composeRule.onNodeWithText("开源许可证").assertExists()
    }

    @Test
    fun simplifiedChineseLicensesAndDialogsAndWindowChrome() {
        composeRule.setContent {
            CaracalExpressiveTheme {
                LicensesScreen(
                    adaptiveState = CaracalAdaptiveState(AdaptiveWidthClass.COMPACT, false, false),
                    initialEntryId = null,
                    onBack = {},
                )
            }
        }
        composeRule.onNodeWithText("开源许可证").assertIsDisplayed()
        assertTrue(composeRule.onNodeWithContentDescription("返回").fetchSemanticsNode().id > 0)
        verifyDebAndWindowChrome(
            expectedDebTitle = "安装 Debian 软件包",
            expectedButtons = listOf("键盘", "右键", "关闭"),
        )
    }

    @Test
    @Config(sdk = [35], qualifiers = "zh-rTW")
    fun traditionalChineseTaiwanTerminologyAndBrandPreserved() {
        assertEquals("Caracal", context.getString(R.string.app_name))
        assertEquals("歡迎使用 Caracal", context.getString(R.string.setup_welcome))
        assertEquals("應用程式", context.getString(R.string.nav_apps))
        assertEquals("解除安裝", context.getString(R.string.action_uninstall))
        assertEquals("設定", context.getString(R.string.settings_title))
        assertEquals("軟體更新", context.getString(R.string.settings_updates_header))
        assertEquals("網路 DNS", context.getString(R.string.settings_dns_label))
        assertEquals("硬體加速圖形", context.getString(R.string.setup_cap_gpu_title))
        assertEquals("Caracal 檔案", context.getString(R.string.files_root_title))
    }

    @Test
    @Config(sdk = [35], qualifiers = "zh-rHK")
    fun traditionalChineseHongKongTerminologyAndBrandPreserved() {
        assertEquals("Caracal", context.getString(R.string.app_name))
        assertEquals("歡迎使用 Caracal", context.getString(R.string.setup_welcome))
        assertEquals("應用程式商店", context.getString(R.string.store_title))
        assertEquals("軟件包", context.getString(R.string.store_detail_packages))
        assertEquals("設定", context.getString(R.string.settings_title))
        assertEquals("軟件更新", context.getString(R.string.settings_updates_header))
        assertEquals("網絡 DNS", context.getString(R.string.settings_dns_label))
        assertEquals("硬件加速圖像", context.getString(R.string.setup_cap_gpu_title))
        assertEquals("Caracal 檔案", context.getString(R.string.files_root_title))
    }

    @Test
    @Config(sdk = [35], qualifiers = "zh-rTW-w411dp-h914dp-port")
    fun traditionalChineseTaiwanWindowAndStoreRender() {
        composeRule.setContent {
            CaracalExpressiveTheme {
                AppsScreen(
                    adaptiveState = CaracalAdaptiveState(AdaptiveWidthClass.COMPACT, false, false),
                    hostArch = HostArchitecture.ARM64,
                    debianVersion = "13",
                    compatibleApps = sampleApps(),
                    installedPackages = setOf("foot"),
                    activeOperation = null,
                    onRefresh = {},
                    onOpenStore = {},
                    actions = AppActionCallbacks({}, {}, {}, {}),
                )
            }
        }
        composeRule.onNodeWithText("應用程式").assertIsDisplayed()
        composeRule.onNodeWithText("解除安裝").assertIsDisplayed()
        verifyDebAndWindowChrome(
            expectedDebTitle = "安裝 Debian 套件",
            expectedButtons = listOf("鍵盤", "右鍵", "關閉"),
        )
    }

    @Test
    @Config(sdk = [35], qualifiers = "zh-rHK-w1280dp-h800dp")
    fun traditionalChineseHongKongStoreRenders() {
        composeRule.setContent {
            CaracalExpressiveTheme {
                StoreScreen(
                    adaptiveState = CaracalAdaptiveState(AdaptiveWidthClass.EXPANDED, false, false),
                    hostArch = HostArchitecture.ARM64,
                    compatibleApps = sampleApps(),
                    hiddenCount = 1,
                    installedPackages = setOf("foot"),
                    activeOperation = null,
                    logLines = emptyList(),
                    actions = AppActionCallbacks({}, {}, {}, {}),
                )
            }
        }
        composeRule.onNodeWithText("應用程式商店").assertIsDisplayed()
        composeRule.onNodeWithText("軟件包").assertIsDisplayed()
    }

    @Test
    @Config(sdk = [35], qualifiers = "zh-rCN")
    fun simplifiedChineseCatalogLicensesDnsAndMigrationLocalized() {
        val catalog = CatalogManager.loadVerifiedCatalog(context)
        assertEquals(105, catalog.apps.size)
        for (app in catalog.apps) {
            val localized = localizedAppSummary(context, app)
            assertTrue("Missing zh-CN summary for ${app.id}", localized.isNotBlank())
            assertTrue("Expected translated zh-CN summary for ${app.id}", localized != app.summary)
        }
        for (entry in LicenseRepository.allEntries()) {
            val localized = localizedLicenseSummary(context, entry)
            assertTrue("Missing zh-CN license summary for ${entry.id}", localized.isNotBlank())
            assertTrue(
                "Expected translated zh-CN license summary for ${entry.id}",
                localized != entry.componentSummary,
            )
        }
        assertEquals("Caracal", context.getString(R.string.app_name))
        assertTrue(localizedDnsSummary(context, "Fallback: 8.8.8.8 (search: lan)").contains("备用：8.8.8.8"))
        assertTrue(localizedDnsSummary(context, "Fallback: 8.8.8.8 (search: lan)").contains("搜索域：lan"))
        assertEquals(
            "正在备份旧版 Caracal 运行时…",
            localizedMigrationMessage(context, "Backing up previous Caracal runtime..."),
        )
        assertEquals(
            "已将运行时迁移至 0.6.0（600）",
            localizedMigrationMessage(context, "Migrated runtime to 0.6.0 (600)"),
        )
        val kolourpaint = catalog.apps.first { it.id == "kolourpaint" }
        assertTrue(localizedAppSummary(context, kolourpaint).contains("图像"))
    }

    @Test
    @Config(sdk = [35], qualifiers = "zh-rHK")
    fun hongKongCatalogAndLicensesUseRegionalTerms() {
        val catalog = CatalogManager.loadVerifiedCatalog(context)
        assertEquals(105, catalog.apps.size)
        for (app in catalog.apps) {
            val localized = localizedAppSummary(context, app)
            assertTrue("Expected translated zh-HK summary for ${app.id}", localized != app.summary)
        }
        val kdenlive = catalog.apps.first { it.id == "kdenlive" }
        val krita = catalog.apps.first { it.id == "krita" }
        val dolphin = catalog.apps.first { it.id == "dolphin" }
        assertTrue(localizedAppSummary(context, kdenlive).contains("影片"))
        assertTrue(localizedAppSummary(context, krita).contains("軟件"))
        assertTrue(localizedAppSummary(context, dolphin).contains("網絡"))
        for (entry in LicenseRepository.allEntries()) {
            assertTrue(localizedLicenseSummary(context, entry) != entry.componentSummary)
        }
        assertTrue(localizedDnsSummary(context, "Fallback: 1.1.1.1 (search: hk)").contains("後備：1.1.1.1"))
    }

    @Test
    @Config(sdk = [35], qualifiers = "zh-rTW")
    fun taiwanCatalogAndLicensesUseRegionalTerms() {
        val catalog = CatalogManager.loadVerifiedCatalog(context)
        assertEquals(105, catalog.apps.size)
        for (app in catalog.apps) {
            val localized = localizedAppSummary(context, app)
            assertTrue("Expected translated zh-TW summary for ${app.id}", localized != app.summary)
        }
        val kdenlive = catalog.apps.first { it.id == "kdenlive" }
        val krita = catalog.apps.first { it.id == "krita" }
        val dolphin = catalog.apps.first { it.id == "dolphin" }
        assertTrue(localizedAppSummary(context, kdenlive).contains("影片"))
        assertTrue(localizedAppSummary(context, krita).contains("軟體"))
        assertTrue(localizedAppSummary(context, dolphin).contains("網路"))
        for (entry in LicenseRepository.allEntries()) {
            assertTrue(localizedLicenseSummary(context, entry) != entry.componentSummary)
        }
        assertTrue(localizedDnsSummary(context, "Fallback: 1.1.1.1 (search: tw)").contains("備用：1.1.1.1"))
    }

    @Test
    @Config(sdk = [35], qualifiers = "zh-rCN-w1280dp-h800dp")
    fun storeSearchMatchesLocalizedChineseSummary() {
        composeRule.setContent {
            CaracalExpressiveTheme {
                StoreScreen(
                    adaptiveState = CaracalAdaptiveState(AdaptiveWidthClass.EXPANDED, false, false),
                    hostArch = HostArchitecture.ARM64,
                    compatibleApps = sampleApps(),
                    hiddenCount = 0,
                    installedPackages = emptySet(),
                    activeOperation = null,
                    logLines = emptyList(),
                    actions = AppActionCallbacks({}, {}, {}, {}),
                )
            }
        }
        composeRule.onNodeWithText("搜索应用").performTextInput("视频")
        composeRule.onAllNodesWithText("VLC Media Player")[0].assertIsDisplayed()
        composeRule.onNodeWithText("Foot Terminal").assertDoesNotExist()
    }

    @Test
    fun resolveGuestLocaleEnvMapsChineseAndOtherLocalesSafely() {
        val zhCn = resolveGuestLocaleEnv(Locale.SIMPLIFIED_CHINESE)
        assertEquals("zh_CN.UTF-8", zhCn["CARACAL_LOCALE"])
        assertEquals("zh_CN:zh", zhCn["LANGUAGE"])
        assertEquals("C.UTF-8", zhCn["LANG"])
        assertEquals("wayland", zhCn["GTK_IM_MODULE"])
        assertEquals("wayland", zhCn["QT_IM_MODULE"])

        val zhHk = resolveGuestLocaleEnv(Locale.forLanguageTag("zh-HK"))
        assertEquals("zh_HK.UTF-8", zhHk["CARACAL_LOCALE"])
        assertEquals("zh_HK:zh_TW:zh", zhHk["LANGUAGE"])

        val zhTw = resolveGuestLocaleEnv(Locale.TRADITIONAL_CHINESE)
        assertEquals("zh_TW.UTF-8", zhTw["CARACAL_LOCALE"])
        assertEquals("zh_TW:zh_HK:zh", zhTw["LANGUAGE"])

        val enUs = resolveGuestLocaleEnv(Locale.US)
        assertEquals("en_US.UTF-8", enUs["CARACAL_LOCALE"])
        assertEquals("en_US:en", enUs["LANGUAGE"])

        val jaJp = resolveGuestLocaleEnv(Locale.JAPAN)
        assertEquals("ja_JP.UTF-8", jaJp["CARACAL_LOCALE"])
        assertEquals("ja_JP:ja", jaJp["LANGUAGE"])
    }

    private fun verifyDebAndWindowChrome(
        expectedDebTitle: String,
        expectedButtons: List<String>,
    ) {
        val debFile = File(context.cacheDir, "sample-zh.deb").apply { writeText("deb") }
        val debController =
            Robolectric.buildActivity(
                    DebInstallerActivity::class.java,
                    Intent(Intent.ACTION_VIEW, Uri.fromFile(debFile)),
                )
                .create()
        try {
            val dialog = ShadowAlertDialog.getLatestAlertDialog()
            assertNotNull(dialog)
            assertEquals(expectedDebTitle, context.getString(R.string.deb_title))
        } finally {
            debController.destroy()
            debFile.delete()
        }

        val winIntent =
            Intent(context, CaracalWindowActivity::class.java).apply {
                putExtra(CaracalWindowActivity.EXTRA_WINDOW_TITLE, "Foot Terminal")
            }
        val winController = Robolectric.buildActivity(CaracalWindowActivity::class.java, winIntent).create()
        try {
            val bar =
                winController
                    .get()
                    .window
                    .decorView
                    .findViewWithTag<LinearLayout>(
                        PhoneWindowChrome.PHONE_BAR_TAG,
                    )
            assertNotNull(bar)
            val labels =
                (0 until bar.childCount)
                    .mapNotNull { bar.getChildAt(it) as? Button }
                    .map { it.text.toString() }
            assertEquals(expectedButtons, labels)
        } finally {
            winController.destroy()
        }
    }

    private fun sampleSettingsState(): SettingsUiState =
        SettingsUiState(
            hostArch = HostArchitecture.ARM64,
            debianVersion = "13",
            schemaVersion = 4,
            compositorReady = true,
            dnsSummary = "8.8.8.8",
            landlockAbi = 5,
            updateInfo = null,
            isBusy = false,
            isCheckingUpdates = false,
            appVersionName = "0.5.0",
            dynamicColorEnabled = false,
        )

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
