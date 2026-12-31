package dev.caracal.app

import android.content.Context
import java.io.File

internal fun resolveOrgCapabilityBinds(
    context: Context,
    capsDir: File,
    orgPolicy: EnterprisePolicy,
): List<Pair<String, String>> =
    resolveCapabilityBinds(
        capsDir = capsDir,
        cameraEnabled =
            !orgPolicy.disableCameraBridge && CapabilityPreferences.isCameraBridgeEnabled(context),
        usbEnabled = !orgPolicy.disableUsbBridge && CapabilityPreferences.isUsbBridgeEnabled(context),
        elevateEnabled = !orgPolicy.disableTerminalSudo && TerminalSudoPreferences.isEnabled(context),
    )
