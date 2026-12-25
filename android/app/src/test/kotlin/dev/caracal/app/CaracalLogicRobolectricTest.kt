package dev.caracal.app

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.Settings
import androidx.test.core.app.ApplicationProvider
import java.io.File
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
class CaracalLogicRobolectricTest {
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
        assertTrue(arm64Ids.contains("mousepad"))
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
}
