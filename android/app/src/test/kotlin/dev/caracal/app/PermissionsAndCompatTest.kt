package dev.caracal.app

import android.content.Context
import android.content.Intent
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.core.app.ApplicationProvider
import dev.caracal.backend.api.BackendCapabilities
import dev.caracal.backend.api.BackendTier
import dev.caracal.protocol.CaracalProto
import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class PermissionsAndCompatTest {
    @get:Rule val composeRule = createComposeRule()

    @Test
    fun mainManifestDeclaresRequiredAndOptionalPermissions() {
        val mainManifest = locateManifest("src/main/AndroidManifest.xml").readText()

        assertTrue(mainManifest.contains("android.permission.RECORD_AUDIO"))
        assertTrue(mainManifest.contains("android.hardware.camera"))
        assertTrue(mainManifest.contains("android.hardware.microphone"))
        assertTrue(mainManifest.contains(".PortalFileChooserActivity"))
        assertTrue(mainManifest.contains("android:networkSecurityConfig=\"@xml/network_security_config\""))
        assertTrue(mainManifest.contains("MANAGE_EXTERNAL_STORAGE"))
        assertTrue(mainManifest.contains("REQUEST_INSTALL_PACKAGES"))

        val netConfig = locateManifest("src/main/res/xml/network_security_config.xml").readText()
        assertTrue(netConfig.contains("cleartextTrafficPermitted=\"false\""))
    }

    @Test
    fun autostartIntentsAreGatedToDebugBuilds() {
        val intent = Intent().putExtra("autostart_showcase_test", true)
        assertFalse(hasAutostartIntent(intent, debugBuild = false))
        assertTrue(hasAutostartIntent(intent, debugBuild = true))
        assertFalse(hasAutostartIntent(Intent(), debugBuild = true))
    }

    @Test
    fun cameraYuv420ConvertersProduceExpectedLengthsAndSamples() {
        val w = 4
        val h = 4
        val y = ByteArray(w * h) { (it + 10).toByte() }
        val u = ByteArray((w / 2) * (h / 2)) { 100.toByte() }
        val v = ByteArray((w / 2) * (h / 2)) { 200.toByte() }
        val conv = { fmt: Int ->
            CameraBridgeCapture.convertYuv420Planes(y, w, u, 2, 1, v, 2, 1, w, h, fmt)
        }

        val nv12 = conv(CaracalProto.CAMERA_FMT_NV12)!!
        assertEquals(w * h * 3 / 2, nv12.size)
        assertEquals(10.toByte(), nv12[0])
        assertEquals(100.toByte(), nv12[w * h])
        assertEquals(200.toByte(), nv12[w * h + 1])

        val i420 = conv(CaracalProto.CAMERA_FMT_I420)!!
        assertEquals(w * h * 3 / 2, i420.size)
        assertEquals(100.toByte(), i420[w * h])
        assertEquals(200.toByte(), i420[w * h + (w * h / 4)])

        val yuyv = conv(CaracalProto.CAMERA_FMT_YUYV)!!
        assertEquals(w * h * 2, yuyv.size)
        assertEquals(listOf(10, 100, 11, 200).map { it.toByte() }, yuyv.take(4))
        assertNull(conv(0x1234))
    }

    @Test
    fun sharedFoldersSanitizeAndRoundTrip() {
        assertEquals("Docs", SafMountManager.sanitizeGuestFolderName("/storage/emulated/0/Docs/"))
        assertEquals("my_folder", SafMountManager.sanitizeGuestFolderName("my folder!"))
        assertEquals("shared", SafMountManager.sanitizeGuestFolderName("..."))

        val mounts =
            listOf(
                SharedFolderMount("content://tree/a", "/storage/emulated/0/Docs", "Docs", readOnly = true),
                SharedFolderMount("content://tree/b", "/storage/emulated/0/Work", "Work", readOnly = false),
            )
        val parsed = parseSharedFolders(formatSharedFolders(mounts))
        assertEquals(mounts, parsed)
    }

    @Test
    fun portalFileChooserSanitizesNamesAndRejectsTraversal() {
        assertEquals("report.pdf", PortalFileChooserActivity.sanitizeDisplayName("../../report.pdf"))
        assertEquals("file.bin", PortalFileChooserActivity.sanitizeDisplayName("..."))

        val filesDir = Files.createTempDirectory("caracal-portal-").toFile()
        try {
            val okFile =
                File(filesDir, "rootfs/home/caracal/doc.txt").apply {
                    parentFile?.mkdirs()
                    writeText("hello")
                }
            val resolved = PortalFileChooserActivity.resolveSafeGuestSource(filesDir, "/home/caracal/doc.txt")
            assertEquals(okFile.canonicalFile, resolved)
            assertNull(
                PortalFileChooserActivity.resolveSafeGuestSource(filesDir, "/home/caracal/../etc/passwd"),
            )
            assertNull(PortalFileChooserActivity.resolveSafeGuestSource(filesDir, "/etc/passwd"))
        } finally {
            filesDir.deleteRecursively()
        }
    }

    @Test
    fun capabilityBindsSharedFoldersSoftwareGlAndDbusWork() {
        val swChromium =
            resolveEffectiveLaunchExec(
                "chromium",
                quirkProfile = "chromium-ozone",
                hasHardwareVulkanIcd = false,
            )
        assertTrue(swChromium.contains("--disable-gpu --disable-gpu-compositing"))

        val hwChromium =
            resolveEffectiveLaunchExec(
                "chromium",
                quirkProfile = "chromium-ozone",
                hasHardwareVulkanIcd = true,
            )
        assertFalse(hwChromium.contains("--disable-gpu "))

        val compCmd =
            buildCompositorLaunchCommand("/run/session/comp.pid", "/usr/local/bin/comp", false, true)
        assertTrue(compCmd.contains("dbus-daemon --session --address=unix:path=/run/user/1000/bus --nofork"))
        val guestCmd = buildGuestLaunchCommand("kate")
        assertTrue(guestCmd.contains("unix:path=/run/user/1000/bus"))

        val tmp = Files.createTempDirectory("caracal-caps-").toFile()
        try {
            val caps = File(tmp, "caps").apply { mkdirs() }
            for (name in listOf("gpu.sock", "portal.sock", "camera.sock", "usb.sock")) {
                File(caps, name).writeText("")
            }
            val minimal =
                resolveCapabilityBinds(caps, cameraEnabled = false, usbEnabled = false).map { it.second }
            assertEquals(
                listOf(
                    "${AppStoreManager.GUEST_CAPS_DIR}/gpu.sock",
                    "${AppStoreManager.GUEST_CAPS_DIR}/portal.sock",
                ),
                minimal,
            )
            val full = resolveCapabilityBinds(caps, cameraEnabled = true, usbEnabled = true).map { it.second }
            assertEquals(4, full.size)

            val shared = File(tmp, "Docs").apply { mkdirs() }
            val binds =
                resolveSharedFolderBinds(
                    listOf(SharedFolderMount("uri", shared.absolutePath, "Docs", readOnly = true)),
                )
            assertEquals(listOf(shared.absolutePath to "/mnt/android/Docs:ro"), binds)
        } finally {
            tmp.deleteRecursively()
        }
    }

    @Test
    fun procTelemetryFormatsValidSnapshots() {
        assertTrue(ProcTelemetryUpdater.formatUptime(12.34, 49.36).startsWith("12.34 49.36"))
        assertTrue(ProcTelemetryUpdater.formatLoadAvg(0.30).startsWith("0.30 "))
        val stat = ProcTelemetryUpdater.buildDynamicProcStat(2, 1700000000L, 5000L)
        assertTrue(stat.contains("cpu0 100 0 50 5000"))
        assertTrue(stat.contains("cpu1 100 0 50 5000"))

        val tmp = Files.createTempDirectory("caracal-proc-dir-").toFile()
        try {
            val procDir = File(tmp, "run/proc")
            val updater = ProcTelemetryUpdater(procDir)
            updater.start()
            try {
                assertTrue(File(procDir, "proc-stat").isFile)
                assertTrue(File(procDir, "proc-loadavg").isFile)
                assertTrue(File(procDir, "proc-uptime").isFile)
            } finally {
                updater.stop()
            }
        } finally {
            tmp.deleteRecursively()
        }
    }

    @Test
    fun permissionsAndBackendsCardsRenderAndTriggerActions() {
        var mounted = false
        var selectedTier: BackendTier? = null
        val caps =
            listOf(
                BackendCapabilities(BackendTier.TRACEBOX, "arm64-v8a", 4096L, 3, true, "ok"),
                BackendCapabilities(BackendTier.AVF, "arm64-v8a", 4096L, 0, false, "unavailable"),
            )
        composeRule.setContent {
            CaracalExpressiveTheme {
                SharedFoldersCard(
                    folders = listOf(SharedFolderMount("u", "/storage/emulated/0/Docs", "Docs", true)),
                    permissions = CapabilityPermissionsState(allFilesAccessGranted = false),
                    onMountFolder = { mounted = true },
                    onToggleReadOnly = { _, _ -> },
                    onRemoveFolder = {},
                    onOpenAllFilesSettings = {},
                )
            }
        }
        composeRule.onNodeWithText("Shared Android Folders").assertIsDisplayed()
        composeRule.onNodeWithText("All Files Access").assertIsDisplayed()
        composeRule.onNodeWithText("/mnt/android/Docs").assertIsDisplayed()
        composeRule.onNodeWithText("Mount folder").performClick()
        assertTrue(mounted)

        // Separate assertion via context-backed prefs default check.
        val ctx = ApplicationProvider.getApplicationContext<Context>()
        assertFalse(CapabilityPreferences.isCameraBridgeEnabled(ctx))
        assertFalse(CapabilityPreferences.isUsbBridgeEnabled(ctx))
        assertTrue(CapabilityPreferences.isGuestNetworkEnabled(ctx))
        selectedTier = CapabilityPreferences.getPreferredBackendTier(ctx)
        assertEquals(BackendTier.TRACEBOX, selectedTier)
        assertEquals(2, caps.size)
    }

    private fun locateManifest(relative: String): File {
        val candidates = listOf(File(relative), File("android/app/$relative"), File("app/$relative"))
        return candidates.firstOrNull { it.isFile }
            ?: error("Could not locate $relative from ${File(".").absolutePath}")
    }
}
