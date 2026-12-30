package dev.caracal.app

import android.content.Context
import dev.caracal.backend.api.BackendTier

internal object CapabilityPreferences {
    private const val PREFS_NAME = "caracal_ui_prefs"
    private const val KEY_CAMERA_BRIDGE = "camera_bridge_enabled"
    private const val KEY_USB_BRIDGE = "usb_bridge_enabled"
    private const val KEY_GUEST_NETWORK = "guest_network_enabled"
    private const val KEY_PREFERRED_BACKEND = "preferred_backend_tier"
    private const val KEY_SHARED_FOLDERS = "shared_folders_tsv"

    fun isCameraBridgeEnabled(context: Context): Boolean = prefs(context).getBoolean(KEY_CAMERA_BRIDGE, false)

    fun setCameraBridgeEnabled(context: Context, enabled: Boolean) {
        prefs(context).edit().putBoolean(KEY_CAMERA_BRIDGE, enabled).apply()
    }

    fun isUsbBridgeEnabled(context: Context): Boolean = prefs(context).getBoolean(KEY_USB_BRIDGE, false)

    fun setUsbBridgeEnabled(context: Context, enabled: Boolean) {
        prefs(context).edit().putBoolean(KEY_USB_BRIDGE, enabled).apply()
    }

    fun isGuestNetworkEnabled(context: Context): Boolean = prefs(context).getBoolean(KEY_GUEST_NETWORK, true)

    fun setGuestNetworkEnabled(context: Context, enabled: Boolean) {
        prefs(context).edit().putBoolean(KEY_GUEST_NETWORK, enabled).apply()
    }

    fun getPreferredBackendTier(context: Context): BackendTier {
        val raw = prefs(context).getString(KEY_PREFERRED_BACKEND, null)
        return BackendTier.entries.firstOrNull { it.name == raw } ?: BackendTier.TRACEBOX
    }

    fun setPreferredBackendTier(context: Context, tier: BackendTier) {
        prefs(context).edit().putString(KEY_PREFERRED_BACKEND, tier.name).apply()
    }

    fun getSharedFolders(context: Context): List<SharedFolderMount> {
        val raw = prefs(context).getString(KEY_SHARED_FOLDERS, "").orEmpty()
        return parseSharedFolders(raw)
    }

    fun saveSharedFolders(context: Context, mounts: List<SharedFolderMount>) {
        prefs(context).edit().putString(KEY_SHARED_FOLDERS, formatSharedFolders(mounts)).apply()
    }

    private fun prefs(context: Context) = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
}

internal fun parseSharedFolders(raw: String): List<SharedFolderMount> =
    raw.lineSequence()
        .filter { it.isNotBlank() }
        .mapNotNull { line ->
            val parts = line.split('\t')
            if (parts.size >= SHARED_FOLDER_FIELD_COUNT) {
                SharedFolderMount(
                    uriString = parts[0],
                    hostPath = parts[1],
                    guestName = SafMountManager.sanitizeGuestFolderName(parts[2]),
                    readOnly = parts[3] != "rw",
                )
            } else {
                null
            }
        }
        .toList()

internal fun formatSharedFolders(mounts: List<SharedFolderMount>): String =
    mounts.joinToString("\n") { mount ->
        val mode = if (mount.readOnly) "ro" else "rw"
        val safeUri = mount.uriString.replace('\t', ' ').replace('\n', ' ')
        val safeHost = mount.hostPath.replace('\t', ' ').replace('\n', ' ')
        val safeName = SafMountManager.sanitizeGuestFolderName(mount.guestName)
        "$safeUri\t$safeHost\t$safeName\t$mode"
    }

private const val SHARED_FOLDER_FIELD_COUNT = 4

internal data class SudoPolicyState(
    val enabled: Boolean = true,
    val confirmNonApt: Boolean = true,
)

internal object TerminalSudoPreferences {
    private const val PREFS_NAME = "caracal_ui_prefs"
    private const val KEY_TERMINAL_SUDO = "terminal_sudo_enabled"
    private const val KEY_TERMINAL_SUDO_CONFIRM = "terminal_sudo_confirm_non_apt"

    fun readPolicy(context: Context): SudoPolicyState =
        SudoPolicyState(enabled = isEnabled(context), confirmNonApt = isConfirmNonApt(context))

    fun isEnabled(context: Context): Boolean = prefs(context).getBoolean(KEY_TERMINAL_SUDO, true)

    fun setEnabled(context: Context, enabled: Boolean) {
        prefs(context).edit().putBoolean(KEY_TERMINAL_SUDO, enabled).apply()
    }

    fun isConfirmNonApt(context: Context): Boolean =
        prefs(context).getBoolean(KEY_TERMINAL_SUDO_CONFIRM, true)

    fun setConfirmNonApt(context: Context, enabled: Boolean) {
        prefs(context).edit().putBoolean(KEY_TERMINAL_SUDO_CONFIRM, enabled).apply()
    }

    private fun prefs(context: Context) = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
}
