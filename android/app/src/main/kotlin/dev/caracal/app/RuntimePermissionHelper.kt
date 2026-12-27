package dev.caracal.app

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Environment
import android.provider.Settings

internal data class CapabilityPermissionsState(
    val notificationsGranted: Boolean = false,
    val microphoneGranted: Boolean = false,
    val cameraGranted: Boolean = false,
    val isFossFlavor: Boolean = false,
    val allFilesAccessGranted: Boolean = false,
)

internal object RuntimePermissionHelper {
    const val PERM_NOTIFICATIONS = Manifest.permission.POST_NOTIFICATIONS
    const val PERM_RECORD_AUDIO = Manifest.permission.RECORD_AUDIO
    const val PERM_CAMERA = Manifest.permission.CAMERA

    fun queryPermissions(context: Context): CapabilityPermissionsState {
        val isFoss = BuildConfig.IS_FOSS
        val allFiles =
            if (isFoss) {
                try {
                    Environment.isExternalStorageManager()
                } catch (_: SecurityException) {
                    false
                }
            } else {
                false
            }
        return CapabilityPermissionsState(
            notificationsGranted = isGranted(context, PERM_NOTIFICATIONS),
            microphoneGranted = isGranted(context, PERM_RECORD_AUDIO),
            cameraGranted = isGranted(context, PERM_CAMERA),
            isFossFlavor = isFoss,
            allFilesAccessGranted = allFiles,
        )
    }

    fun isGranted(context: Context, permission: String): Boolean =
        try {
            context.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED
        } catch (_: SecurityException) {
            false
        }

    fun createAllFilesSettingsIntent(context: Context): Intent =
        Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION).apply {
            data = Uri.fromParts("package", context.packageName, null)
        }

    fun createAllFilesFallbackIntent(): Intent = Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION)
}
