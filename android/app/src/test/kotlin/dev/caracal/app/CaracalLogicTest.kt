package dev.caracal.app

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.Settings
import android.text.InputType
import android.view.Display
import android.view.View
import android.view.inputmethod.EditorInfo
import androidx.test.core.app.ApplicationProvider
import java.io.File
import java.nio.ByteBuffer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowAlertDialog

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class CaracalLogicTest {
    private val context: Context
        get() = ApplicationProvider.getApplicationContext()

    @Test
    fun phantomProcessDetectorRespectsAndroidGlobalSetting() {
        val resolver = context.contentResolver
        val key = "settings_enable_monitor_phantom_procs"

        Settings.Global.putString(resolver, key, "false")
        assertFalse(PhantomProcessDetector.check(context).monitoringEnabled)

        Settings.Global.putString(resolver, key, "0")
        assertFalse(PhantomProcessDetector.check(context).monitoringEnabled)

        Settings.Global.putString(resolver, key, "true")
        assertTrue(PhantomProcessDetector.check(context).monitoringEnabled)

        Settings.Global.putString(resolver, key, "1")
        assertTrue(PhantomProcessDetector.check(context).monitoringEnabled)

        Settings.Global.putString(resolver, key, "unexpected")
        assertFalse(PhantomProcessDetector.check(context).monitoringEnabled)

        Settings.Global.putString(resolver, key, null)
        assertTrue(PhantomProcessDetector.check(context).monitoringEnabled)
    }

    @Test
    fun caracalPreferencesPersistsDynamicColorSetting() {
        assertFalse(CaracalPreferences.isDynamicColorEnabled(context))
        CaracalPreferences.setDynamicColorEnabled(context, true)
        assertTrue(CaracalPreferences.isDynamicColorEnabled(context))
        CaracalPreferences.setDynamicColorEnabled(context, false)
        assertFalse(CaracalPreferences.isDynamicColorEnabled(context))
    }

    @Test
    fun catalogManagerVerifiesBundledEd25519Catalog() {
        val catalog = CatalogManager.loadVerifiedCatalog(context)
        assertTrue(catalog.apps.isNotEmpty())

        val arm64Ids = catalog.compatibleApps(HostArchitecture.ARM64).map { it.id }.toSet()
        val x64Ids = catalog.compatibleApps(HostArchitecture.X86_64).map { it.id }.toSet()

        assertTrue(arm64Ids.contains("foot"))
        assertTrue(arm64Ids.contains("kwrite"))
        assertTrue(arm64Ids.contains("box64"))
        assertFalse(arm64Ids.contains("wine"))

        assertTrue(x64Ids.contains("foot"))
        assertTrue(x64Ids.contains("wine"))
        assertFalse(x64Ids.contains("box64"))
    }

    @Test
    fun licenseRepositoryLoadsBundledApacheLicenseAsset() {
        val text = LicenseRepository.loadLicenseText(context, LicenseTextId.APACHE_2_0)
        assertTrue(text.contains("Apache License"))
        assertTrue(text.contains("Version 2.0, January 2004"))

        val notice = LicenseRepository.loadNoticeText(context)
        assertTrue(notice.contains("Caracal Desktop Runtime"))
        assertTrue(notice.contains("musl libc"))

        val combined = LicenseRepository.loadLicenseText(context, LicenseTextId.CARACAL_APACHE_WITH_NOTICE)
        assertTrue(combined.contains("Caracal Desktop Runtime"))
        assertTrue(combined.contains("musl libc"))
        assertTrue(combined.contains("Version 2.0, January 2004"))
    }

    @Test
    fun debInstallerActivityPresentsProductConfirmationDialog() {
        val debFile = File(context.cacheDir, "sample.deb").apply { writeText("deb") }
        val intent = Intent(Intent.ACTION_VIEW, Uri.fromFile(debFile))
        val controller = Robolectric.buildActivity(DebInstallerActivity::class.java, intent).create()
        try {
            val dialog = ShadowAlertDialog.getLatestAlertDialog()
            assertNotNull(dialog)
            assertTrue(dialog.isShowing)
            assertEquals(true, dialog.isShowing)
        } finally {
            controller.destroy()
            debFile.delete()
        }
    }

    @Test
    fun displayScalePolicyComputesExpectedHiDpiScaleAndLogicalSize() {
        assertEquals(1, DisplayScalePolicy.computeScaleFactor(1.0f))
        assertEquals(1, DisplayScalePolicy.computeScaleFactor(1.5f))
        assertEquals(2, DisplayScalePolicy.computeScaleFactor(1.75f))
        assertEquals(2, DisplayScalePolicy.computeScaleFactor(2.625f))
        assertEquals(2, DisplayScalePolicy.computeScaleFactor(3.0f))

        assertEquals(540, DisplayScalePolicy.logicalDimension(1080, 2))
        assertEquals(1200, DisplayScalePolicy.logicalDimension(2400, 2))
        assertEquals(1080, DisplayScalePolicy.logicalDimension(1080, 1))
        assertEquals(0, DisplayScalePolicy.logicalDimension(0, 2))

        assertEquals(DisplayScalePolicy.SCALE_1X_FIXED16, DisplayScalePolicy.scaleFixed16(1))
        assertEquals(DisplayScalePolicy.SCALE_1X_FIXED16 * 2, DisplayScalePolicy.scaleFixed16(2))
    }

    @Test
    fun resolveLaunchDisplayIdPrefersExplicitThenTargetThenDefault() {
        val prev = CaracalHostService.activeTargetDisplayId
        try {
            CaracalHostService.setTargetDisplayId(null)
            assertEquals(Display.DEFAULT_DISPLAY, resolveLaunchDisplayId(null))
            assertEquals(7, resolveLaunchDisplayId(7))

            CaracalHostService.setTargetDisplayId(3)
            assertEquals(3, resolveLaunchDisplayId())
            assertEquals(9, resolveLaunchDisplayId(9))
        } finally {
            CaracalHostService.setTargetDisplayId(prev)
        }
    }

    @Test
    @Config(qualifiers = "w411dp-h914dp-port")
    fun caracalWindowActivityShowsCompactBarOnPhone() {
        val intent =
            Intent(context, CaracalWindowActivity::class.java).apply {
                putExtra(CaracalWindowActivity.EXTRA_WINDOW_TITLE, "Foot Terminal")
            }
        val controller = Robolectric.buildActivity(CaracalWindowActivity::class.java, intent).create()
        try {
            val activity = controller.get()
            val bar = activity.window.decorView.findViewWithTag<View>(PhoneWindowChrome.PHONE_BAR_TAG)
            assertNotNull(bar)
            assertEquals(View.VISIBLE, bar.visibility)
        } finally {
            controller.destroy()
        }
    }

    @Test
    fun buildGuestLaunchCommandExportsGuestLinkerVarsInsideShell() {
        val withShim = buildGuestLaunchCommand("libreoffice", shimPresent = true)
        assertTrue(withShim.contains("cd '/home/caracal' 2>/dev/null || cd /; export PWD=$(pwd)"))
        assertTrue(withShim.contains("LD_LIBRARY_PATH=/usr/local/lib"))
        assertTrue(withShim.contains("LD_PRELOAD=/usr/local/lib/libcaracal_shim.so"))
        assertTrue(withShim.contains(". /etc/profile.d/caracal-locale.sh"))
        assertTrue(withShim.contains("exec dbus-run-session -- /bin/sh -c 'libreoffice'"))
        assertTrue(withShim.endsWith("; libreoffice"))

        val withoutShim = buildGuestLaunchCommand("libreoffice", shimPresent = false)
        assertTrue(withoutShim.contains("cd '/home/caracal' 2>/dev/null || cd /; export PWD=$(pwd)"))
        assertTrue(withoutShim.contains("LD_LIBRARY_PATH=/usr/local/lib"))
        assertFalse(withoutShim.contains("LD_PRELOAD"))
        assertTrue(withoutShim.contains(". /etc/profile.d/caracal-locale.sh"))
        assertTrue(withoutShim.contains("exec dbus-run-session -- /bin/sh -c 'libreoffice'"))
        assertTrue(withoutShim.endsWith("; libreoffice"))
    }

    @Test
    fun buildSyntheticProcStatIncludesAggregateAndPerCpuRows() {
        val stat = buildSyntheticProcStat(cpuCount = 4, bootEpochSec = 1_700_000_000L)
        assertTrue(stat.contains("cpu  "))
        assertTrue(stat.contains("cpu0 "))
        assertTrue(stat.contains("cpu3 "))
        assertFalse(stat.contains("cpu4 "))
        assertTrue(stat.contains("btime 1700000000\n"))
        assertTrue(stat.contains("procs_running 1\n"))
        assertTrue(stat.contains("softirq "))
    }

    @Test
    fun surfaceViewInputConnectionHandlesChineseComposingAndBackspaces() {
        val committed = mutableListOf<String>()
        var backspaces = 0
        val surface =
            CaracalSurfaceView(context).apply {
                imeCommitHandler = { committed.add(it) }
                backspaceHandler = { backspaces += 1 }
            }
        val attrs = EditorInfo()
        val ic = surface.onCreateInputConnection(attrs)
        assertEquals(0, attrs.inputType and InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS)
        assertTrue((attrs.imeOptions and EditorInfo.IME_FLAG_NO_FULLSCREEN) != 0)

        ic.setComposingText("nihao", 1)
        ic.commitText("你好", 1)
        assertEquals(listOf("你好"), committed)

        ic.setComposingText("test", 1)
        ic.finishComposingText()
        assertEquals(listOf("你好", "test"), committed)

        ic.setComposingText("ni", 1)
        ic.setComposingText("", 1)
        ic.finishComposingText()
        assertEquals(listOf("你好", "test"), committed)

        ic.deleteSurroundingText(2, 0)
        assertEquals(2, backspaces)
    }

    @Test
    fun upscalePreferenceAndTilePlannerAndLicenses() {
        assertFalse(CaracalPreferences.isUpscaleEnabled(context))
        CaracalPreferences.setUpscaleEnabled(context, true)
        assertTrue(CaracalPreferences.isUpscaleEnabled(context))
        CaracalPreferences.setUpscaleEnabled(context, false)
        assertFalse(CaracalPreferences.isUpscaleEnabled(context))

        val tiles = UpscaleTilePlanner.planTiles(300, 200, 600, 400)
        assertEquals(6, tiles.size)
        assertEquals(0, tiles.first().srcX0)
        assertEquals(0, tiles.first().dstY0)
        assertEquals(600, tiles.last().dstX0 + tiles.last().dstW)
        assertEquals(400, tiles.last().dstY0 + tiles.last().dstH)
        assertTrue(UpscaleTilePlanner.planTiles(0, 100, 200, 200).isEmpty())

        val entries = LicenseRepository.allEntries()
        assertTrue(entries.any { it.id == "google-litert" && it.spdxId == "Apache-2.0" })
        assertTrue(entries.any { it.id == "quicksrnet-small" && it.spdxId == "BSD-3-Clause" })
        assertTrue(
            LicenseRepository.loadLicenseText(context, LicenseTextId.BSD_3_CLAUSE)
                .contains("BSD 3-Clause License"),
        )
    }

    @Test
    fun bundledCatalogHasHundredDualArchAppsAndKdePlasma() {
        val loaded = CatalogManager.loadVerifiedCatalog(context).apps
        val dualArch = loaded.filter {
            it.architectures.contains(HostArchitecture.ARM64) &&
                it.architectures.contains(HostArchitecture.X86_64)
        }
        assertTrue("Expected >= 100 dual-arch apps, got ${dualArch.size}", dualArch.size >= 100)
        assertTrue(dualArch.any { it.id == "kde-plasma-desktop" })
        assertTrue(loaded.any { it.id == "box64" && it.supports(HostArchitecture.ARM64) })
        assertTrue(loaded.any { it.id == "wine" && it.supports(HostArchitecture.X86_64) })
    }

    @Test
    fun bulkRowHashAndBlitRespectPaddedStrides() {
        val srcStride = 24
        val dstStride = 32
        val src = ByteBuffer.allocateDirect(srcStride * 3)
        val dst = ByteBuffer.allocateDirect(dstStride * 3)
        val tile =
            TileRange(
                tx = 0,
                ty = 0,
                srcX0 = 1,
                srcY0 = 1,
                srcW = 2,
                srcH = 2,
                dstX0 = 2,
                dstY0 = 1,
                dstW = 2,
                dstH = 2,
            )
        val geom = UpscaleFrameGeom(4, 3, srcStride, 6, 3, dstStride)
        val scratch = ByteArray(UpscaleTilePlanner.INPUT_TILE_SIZE * UpscaleTilePlanner.RGBA_BYTES)
        val pixels = byteArrayOf(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16)
        src.position(srcStride + 4)
        src.put(pixels, 0, 8)
        src.position(srcStride * 2 + 4)
        src.put(pixels, 8, 8)
        val h1 = hashSourceTileBulk(src, geom, tile, scratch)
        assertTrue(h1 != 0L)
        src.put(srcStride + 4, 99.toByte())
        val h2 = hashSourceTileBulk(src, geom, tile, scratch)
        assertTrue(h1 != h2)

        blitCachedTileBulk(pixels, dst, geom, tile)
        assertEquals(1.toByte(), dst.get(dstStride + 8))
        assertEquals(8.toByte(), dst.get(dstStride + 15))
        assertEquals(9.toByte(), dst.get(dstStride * 2 + 8))
        assertEquals(16.toByte(), dst.get(dstStride * 2 + 15))
        assertEquals(0.toByte(), dst.get(dstStride + 7))
        assertEquals(0.toByte(), dst.get(dstStride + 16))
    }

    @Test
    fun stopCompositorRemovesStaleSocketAndLockFiles() {
        val sessionDir = CaracalHostService.sessionDir(context).apply { mkdirs() }
        val xdgDir = CaracalHostService.xdgDir(context).apply { mkdirs() }
        val pidFile = File(sessionDir, "compositor.pid").apply { writeText("stale") }
        val imeSock = File(sessionDir, "x11-ime.sock").apply { writeText("sock") }
        val wlSock = File(xdgDir, "wayland-0").apply { writeText("sock") }
        val wlLock = File(xdgDir, "wayland-0.lock").apply { writeText("lock") }

        AppStoreManager.stopCompositor(context)

        assertFalse(pidFile.exists())
        assertFalse(imeSock.exists())
        assertFalse(wlSock.exists())
        assertFalse(wlLock.exists())
    }

    @Test
    fun guestPathIncludesDebianGamesDirectories() {
        val entries = MainActivity.GUEST_PATH.split(":")
        assertTrue(entries.contains("/usr/bin"))
        assertTrue(entries.contains("/usr/local/games"))
        assertTrue(entries.contains("/usr/games"))
    }

    @Test
    fun scaleToContainSurfaceMapsFullBleedAndLetterboxedCoords() {
        // Full-bleed exact aspect match (1000x500 in 2000x1000).
        assertEquals(
            500 to 250,
            InputEventMapper.scaleToContainSurface(1000f, 500f, 2000, 1000, 1000, 500, 1000, 500),
        )
        // Wide content (1000x500) in square view (1000x1000): top/bottom letterbox of 250px.
        assertEquals(
            0 to 0,
            InputEventMapper.scaleToContainSurface(0f, 100f, 1000, 1000, 1000, 500, 1000, 500),
        )
        assertEquals(
            500 to 250,
            InputEventMapper.scaleToContainSurface(500f, 500f, 1000, 1000, 1000, 500, 1000, 500),
        )
        // Tall content (500x1000) in square view (1000x1000): left/right pillarbox of 250px.
        assertEquals(
            0 to 0,
            InputEventMapper.scaleToContainSurface(100f, 0f, 1000, 1000, 500, 1000, 500, 1000),
        )
        assertEquals(
            250 to 500,
            InputEventMapper.scaleToContainSurface(500f, 500f, 1000, 1000, 500, 1000, 500, 1000),
        )
        // HiDPI 2x content (2000x1000) maps back to logical coords (1000x500).
        assertEquals(
            500 to 250,
            InputEventMapper.scaleToContainSurface(500f, 500f, 1000, 1000, 2000, 1000, 1000, 500),
        )
    }

    @Test
    fun linuxAppIconResolverParsesMainEntryAndPrefersHighestResolutionPng() {
        val rootfs =
            File(context.cacheDir, "icon-resolver-test").apply {
                deleteRecursively()
                mkdirs()
            }
        try {
            val appsDir = File(rootfs, "usr/share/applications").apply { mkdirs() }
            val loDesktop =
                File(appsDir, "libreoffice-startcenter.desktop").apply {
                    writeText(
                        "[Desktop Entry]\nName=LibreOffice\nIcon=libreoffice-startcenter\n\n" +
                            "[Desktop Action NewDocument]\nName=New Document\nIcon=document-new\n",
                    )
                }
            assertEquals("libreoffice-startcenter", LinuxAppIconResolver.parseDesktopEntryIcon(loDesktop))
            File(appsDir, "org.kde.kcalc.desktop")
                .writeText(
                    "[Desktop Entry]\nName=KCalc\nIcon=accessories-calculator\n",
                )
            val icon48 = File(rootfs, "usr/share/icons/oxygen/base/48x48/apps/accessories-calculator.png")
            val icon256 = File(rootfs, "usr/share/icons/oxygen/base/256x256/apps/accessories-calculator.png")
            icon48.parentFile?.mkdirs()
            icon256.parentFile?.mkdirs()
            icon48.writeBytes(byteArrayOf(1, 2, 3))
            icon256.writeBytes(byteArrayOf(4, 5, 6))
            assertTrue(icon48.isFile)
            val kcalc = CatalogManager.CatalogApp("kcalc", "KCalc", "Calc", "kcalc", "latest", "kcalc")
            assertEquals(icon256, LinuxAppIconResolver.resolveIconFile(rootfs, kcalc))
            val missing = CatalogManager.CatalogApp("none", "None", "None", "none", "latest", "none")
            assertEquals(null, LinuxAppIconResolver.resolveIconFile(rootfs, missing))
        } finally {
            rootfs.deleteRecursively()
        }
    }
}
