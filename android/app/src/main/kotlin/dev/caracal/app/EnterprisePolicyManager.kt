package dev.caracal.app

import android.content.Context
import android.content.RestrictionsManager
import android.os.Bundle
import dev.caracal.backend.tracebox.DebianMirrorConfig
import dev.caracal.backend.tracebox.DebianMirrorPreset
import dev.caracal.backend.tracebox.DebianMirrorSelection
import java.net.URI
import java.util.Locale

internal data class EnterprisePolicy(
    val disableTerminalSudo: Boolean = false,
    val disableCameraBridge: Boolean = false,
    val disableUsbBridge: Boolean = false,
    val disableExternalDeb: Boolean = false,
    val requirePinnedDebSha256: Boolean = false,
    val disableTurnip: Boolean = false,
    val customCatalogUrl: String = "",
    val customUpdateUrl: String = "",
    val customAptMirror: String = "",
)

internal object EnterprisePolicyManager {
    const val KEY_DISABLE_TERMINAL_SUDO = "policy_disable_terminal_sudo"
    const val KEY_DISABLE_CAMERA_BRIDGE = "policy_disable_camera_bridge"
    const val KEY_DISABLE_USB_BRIDGE = "policy_disable_usb_bridge"
    const val KEY_DISABLE_EXTERNAL_DEB = "policy_disable_external_deb"
    const val KEY_REQUIRE_PINNED_DEB_SHA256 = "policy_require_pinned_deb_sha256"
    const val KEY_DISABLE_TURNIP = "policy_disable_turnip"
    const val KEY_CUSTOM_CATALOG_URL = "policy_custom_catalog_url"
    const val KEY_CUSTOM_UPDATE_URL = "policy_custom_update_url"
    const val KEY_CUSTOM_APT_MIRROR = "policy_custom_apt_mirror"

    fun readPolicy(context: Context): EnterprisePolicy = runCatching {
        val rm = context.getSystemService(RestrictionsManager::class.java)
        fromBundle(rm?.applicationRestrictions)
    }
        .getOrDefault(EnterprisePolicy())

    fun fromBundle(bundle: Bundle?): EnterprisePolicy =
        if (bundle == null) {
            EnterprisePolicy()
        } else {
            val catalog = sanitizeHttpsUrl(bundle.getString(KEY_CUSTOM_CATALOG_URL))
            val update = sanitizeHttpsUrl(bundle.getString(KEY_CUSTOM_UPDATE_URL))
            val rawMirror = bundle.getString(KEY_CUSTOM_APT_MIRROR)?.trim().orEmpty()
            val mirror = if (DebianMirrorConfig.isValidHttpUrl(rawMirror)) rawMirror else ""
            EnterprisePolicy(
                disableTerminalSudo = bundle.getBoolean(KEY_DISABLE_TERMINAL_SUDO, false),
                disableCameraBridge = bundle.getBoolean(KEY_DISABLE_CAMERA_BRIDGE, false),
                disableUsbBridge = bundle.getBoolean(KEY_DISABLE_USB_BRIDGE, false),
                disableExternalDeb = bundle.getBoolean(KEY_DISABLE_EXTERNAL_DEB, false),
                requirePinnedDebSha256 = bundle.getBoolean(KEY_REQUIRE_PINNED_DEB_SHA256, false),
                disableTurnip = bundle.getBoolean(KEY_DISABLE_TURNIP, false),
                customCatalogUrl = catalog,
                customUpdateUrl = update,
                customAptMirror = mirror,
            )
        }

    fun applyMirrorPolicy(
        base: DebianMirrorSelection,
        policy: EnterprisePolicy,
    ): DebianMirrorSelection =
        if (policy.customAptMirror.isNotEmpty()) {
            base.copy(preset = DebianMirrorPreset.CUSTOM, customAptUri = policy.customAptMirror)
        } else {
            base
        }

    private fun sanitizeHttpsUrl(raw: String?): String {
        val trimmed = raw?.trim().orEmpty()
        val uri = if (trimmed.isNotEmpty()) runCatching { URI(trimmed) }.getOrNull() else null
        return if (uri?.scheme?.lowercase(Locale.ROOT) == "https" && !uri.host.isNullOrBlank()) {
            trimmed
        } else {
            ""
        }
    }
}
