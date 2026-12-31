package dev.caracal.app

import android.content.Context
import android.os.Bundle
import androidx.test.core.app.ApplicationProvider
import dev.caracal.backend.tracebox.DebianMirrorPreset
import dev.caracal.backend.tracebox.DebianMirrorSelection
import dev.caracal.protocol.CaracalProto
import java.io.File
import java.util.Locale
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class EnterprisePolicyManagerTest {
    @Test
    fun parsesRestrictionsAndSanitizesUrls() {
        assertEquals(EnterprisePolicy(), EnterprisePolicyManager.fromBundle(null))

        val bundle =
            Bundle().apply {
                putBoolean(EnterprisePolicyManager.KEY_DISABLE_TERMINAL_SUDO, true)
                putBoolean(EnterprisePolicyManager.KEY_DISABLE_CAMERA_BRIDGE, true)
                putBoolean(EnterprisePolicyManager.KEY_DISABLE_USB_BRIDGE, false)
                putBoolean(EnterprisePolicyManager.KEY_DISABLE_EXTERNAL_DEB, true)
                putBoolean(EnterprisePolicyManager.KEY_REQUIRE_PINNED_DEB_SHA256, true)
                putBoolean(EnterprisePolicyManager.KEY_DISABLE_TURNIP, true)
                putString(
                    EnterprisePolicyManager.KEY_CUSTOM_CATALOG_URL,
                    "https://corp.example/catalog.json",
                )
                putString(
                    EnterprisePolicyManager.KEY_CUSTOM_UPDATE_URL,
                    "http://insecure.example/update.json",
                )
                putString(
                    EnterprisePolicyManager.KEY_CUSTOM_APT_MIRROR,
                    "https://apt.corp.example/debian",
                )
            }
        val policy = EnterprisePolicyManager.fromBundle(bundle)
        assertTrue(policy.disableTerminalSudo)
        assertTrue(policy.disableCameraBridge)
        assertFalse(policy.disableUsbBridge)
        assertTrue(policy.disableExternalDeb)
        assertTrue(policy.requirePinnedDebSha256)
        assertTrue(policy.disableTurnip)
        assertEquals("https://corp.example/catalog.json", policy.customCatalogUrl)
        assertEquals("", policy.customUpdateUrl)
        assertEquals("https://apt.corp.example/debian", policy.customAptMirror)
    }

    @Test
    fun elevationBrokerHonorsOrganizationDisablePolicy() {
        val ctx = ApplicationProvider.getApplicationContext<Context>()
        val broker =
            CaracalElevationBroker(
                context = ctx,
                policyEnabled = { true },
                orgPolicyDisabled = { true },
                confirmNonApt = { false },
            )
        val resp = broker.authorize(0, "/", arrayOf("apt", "update"), emptyArray())
        assertEquals("DENY", resp[0])
        assertEquals(CaracalProto.ELEVATE_STATUS_DISABLED.toString(), resp[1])
        assertTrue(resp[2].contains("organization policy"))
    }

    @Test
    fun manifestRegistersAppRestrictionsXml() {
        val manifest =
            listOf(File("src/main/AndroidManifest.xml"), File("android/app/src/main/AndroidManifest.xml"))
                .first { it.isFile }
                .readText()
        assertTrue(manifest.contains("android.content.APP_RESTRICTIONS"))
        assertTrue(manifest.contains("@xml/app_restrictions"))
        val xml =
            listOf(
                    File("src/main/res/xml/app_restrictions.xml"),
                    File("android/app/src/main/res/xml/app_restrictions.xml"),
                )
                .first { it.isFile }
                .readText()
        assertTrue(xml.contains("policy_disable_terminal_sudo"))
        assertTrue(xml.contains("policy_disable_external_deb"))
        assertTrue(xml.contains("policy_require_pinned_deb_sha256"))
        assertTrue(xml.contains("policy_disable_turnip"))
    }

    @Test
    fun applyMirrorPolicyOverridesCustomMirrorOnlyWhenConfigured() {
        val base = DebianMirrorSelection(preset = DebianMirrorPreset.TUNA)
        assertEquals(base, EnterprisePolicyManager.applyMirrorPolicy(base, EnterprisePolicy()))
        val managed =
            EnterprisePolicyManager.applyMirrorPolicy(
                base,
                EnterprisePolicy(customAptMirror = "https://apt.corp.example/debian"),
            )
        assertEquals(DebianMirrorPreset.CUSTOM, managed.preset)
        assertEquals("https://apt.corp.example/debian", managed.customAptUri)
    }

    @Test
    fun resolveCompositorXkbLayoutMapsSupportedCountries() {
        assertEquals("de", resolveCompositorXkbLayout(Locale.GERMANY))
        assertEquals("fr", resolveCompositorXkbLayout(Locale.FRANCE))
        assertNull(resolveCompositorXkbLayout(Locale.US))
        assertNull(resolveCompositorXkbLayout(Locale.SIMPLIFIED_CHINESE))
    }

    @Test
    fun policyCatalogAndUpdateHooksReturnNullWhenUnconfigured() {
        val ctx = ApplicationProvider.getApplicationContext<Context>()
        assertNull(
            RemoteCatalogUpdater.refreshFromPolicyIfConfigured(ctx, DebianMirrorSelection.DEFAULT),
        )
        assertNull(AppUpdateChecker.checkPolicyUpdate(ctx))
    }
}
