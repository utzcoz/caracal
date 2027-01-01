package dev.caracal.app

import android.content.Context
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.adaptive.currentWindowAdaptiveInfoV2
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.core.content.edit
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.window.core.layout.WindowSizeClass
import dev.caracal.backend.tracebox.DebianMirrorPreset
import dev.caracal.backend.tracebox.DebianMirrorSelection

internal enum class AdaptiveWidthClass {
    COMPACT,
    MEDIUM,
    EXPANDED,
}

internal data class CaracalAdaptiveState(
    val widthClass: AdaptiveWidthClass,
    val isCompactHeight: Boolean,
    val isTabletop: Boolean,
) {
    val usePermanentDrawer: Boolean
        get() = widthClass == AdaptiveWidthClass.EXPANDED && !isCompactHeight
}

internal data class ActiveAppOperation(
    val appId: String? = null,
    val message: String,
    val detail: String? = null,
    val buttonLabel: String = "",
)

internal data class AppActionCallbacks(
    val onInstall: (CatalogManager.CatalogApp) -> Unit,
    val onUninstall: (CatalogManager.CatalogApp) -> Unit,
    val onLaunch: (CatalogManager.CatalogApp) -> Unit,
    val onPin: (CatalogManager.CatalogApp) -> Unit,
)

internal fun classifyAdaptiveWidth(minWidthDp: Int): AdaptiveWidthClass =
    when {
        minWidthDp >= WindowSizeClass.WIDTH_DP_EXPANDED_LOWER_BOUND -> AdaptiveWidthClass.EXPANDED
        minWidthDp >= WindowSizeClass.WIDTH_DP_MEDIUM_LOWER_BOUND -> AdaptiveWidthClass.MEDIUM
        else -> AdaptiveWidthClass.COMPACT
    }

@Composable
internal fun rememberCaracalAdaptiveState(): CaracalAdaptiveState {
    val adaptiveInfo = currentWindowAdaptiveInfoV2()
    val sizeClass = adaptiveInfo.windowSizeClass
    val widthClass =
        when {
            sizeClass.isWidthAtLeastBreakpoint(WindowSizeClass.WIDTH_DP_EXPANDED_LOWER_BOUND) ->
                AdaptiveWidthClass.EXPANDED
            sizeClass.isWidthAtLeastBreakpoint(WindowSizeClass.WIDTH_DP_MEDIUM_LOWER_BOUND) ->
                AdaptiveWidthClass.MEDIUM
            else -> AdaptiveWidthClass.COMPACT
        }
    val isCompactHeight = !sizeClass.isHeightAtLeastBreakpoint(WindowSizeClass.HEIGHT_DP_MEDIUM_LOWER_BOUND)
    return CaracalAdaptiveState(
        widthClass = widthClass,
        isCompactHeight = isCompactHeight,
        isTabletop = adaptiveInfo.windowPosture.isTabletop,
    )
}

@Composable
internal fun rememberPhantomProcessStatus(): PhantomProcessDetector.Status {
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current
    var status by remember(context) { mutableStateOf(PhantomProcessDetector.check(context)) }
    DisposableEffect(lifecycleOwner, context) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_RESUME) {
                status = PhantomProcessDetector.check(context)
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
    }
    return status
}

internal fun formatCategoryLabel(raw: String): String =
    when (raw) {
        "AudioVideo" -> "Audio & Video"
        "TextEditor" -> "Text Editor"
        "TerminalEmulator" -> "Terminal"
        "WebBrowser" -> "Web Browser"
        "RasterGraphics" -> "Graphics"
        "3DGraphics" -> "3D Graphics"
        else -> raw
    }

internal fun formatAppCount(count: Int): String = if (count == 1) "1 app" else "$count apps"

internal fun formatUpdateCount(count: Int): String =
    when (count) {
        0 -> "Up to date"
        1 -> "1 update available"
        else -> "$count updates available"
    }

internal fun formatPackageSourceLabel(spec: CatalogManager.ResolvedAppSpec): String =
    when {
        spec.archiveUrl != null -> "Direct Archive"
        spec.npmPackage != null -> "npm Registry"
        spec.debUrl != null -> "Direct Package"
        else -> "Debian Repository"
    }

internal fun formatArchBadge(hostArch: HostArchitecture): String =
    when (hostArch) {
        HostArchitecture.ARM64 -> "ARM64"
        HostArchitecture.X86_64 -> "x86_64"
    }

internal object CaracalPreferences {
    private const val PREFS_NAME = "caracal_ui_prefs"
    private const val KEY_DYNAMIC_COLOR = "dynamic_color_enabled"
    private const val KEY_UPSCALE_ENABLED = "upscale_enabled"
    private const val KEY_THEME_MODE = "theme_mode"
    private const val KEY_MIRROR_PRESET = "mirror_preset"
    private const val KEY_MIRROR_CUSTOM_APT = "mirror_custom_apt"
    private const val KEY_MIRROR_CUSTOM_SECURITY = "mirror_custom_security"
    private const val KEY_MIRROR_CUSTOM_ROOTFS = "mirror_custom_rootfs"

    fun isDynamicColorEnabled(context: Context): Boolean =
        context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE).getBoolean(KEY_DYNAMIC_COLOR, false)

    fun setDynamicColorEnabled(context: Context, enabled: Boolean) {
        context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE).edit {
            putBoolean(KEY_DYNAMIC_COLOR, enabled)
        }
    }

    fun isUpscaleEnabled(context: Context): Boolean =
        context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE).getBoolean(KEY_UPSCALE_ENABLED, false)

    fun setUpscaleEnabled(context: Context, enabled: Boolean) {
        context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE).edit {
            putBoolean(KEY_UPSCALE_ENABLED, enabled)
        }
    }

    fun getThemeMode(context: Context): AppThemeMode =
        AppThemeMode.fromPref(
            context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE).getString(KEY_THEME_MODE, null),
        )

    fun setThemeMode(context: Context, mode: AppThemeMode) {
        context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE).edit {
            putString(KEY_THEME_MODE, mode.prefValue)
        }
    }

    fun getMirrorSelection(context: Context): DebianMirrorSelection {
        val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
        val base =
            DebianMirrorSelection(
                preset = DebianMirrorPreset.fromId(prefs.getString(KEY_MIRROR_PRESET, null)),
                customAptUri = prefs.getString(KEY_MIRROR_CUSTOM_APT, "").orEmpty(),
                customSecurityUri = prefs.getString(KEY_MIRROR_CUSTOM_SECURITY, "").orEmpty(),
                customRootfsMirror = prefs.getString(KEY_MIRROR_CUSTOM_ROOTFS, "").orEmpty(),
            )
        return EnterprisePolicyManager.applyMirrorPolicy(base, EnterprisePolicyManager.readPolicy(context))
    }

    fun setMirrorSelection(context: Context, selection: DebianMirrorSelection) {
        context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE).edit {
            putString(KEY_MIRROR_PRESET, selection.preset.id)
            putString(KEY_MIRROR_CUSTOM_APT, selection.customAptUri.trim())
            putString(KEY_MIRROR_CUSTOM_SECURITY, selection.customSecurityUri.trim())
            putString(KEY_MIRROR_CUSTOM_ROOTFS, selection.customRootfsMirror.trim())
        }
    }
}

private const val STACKED_KV_WIDTH_DP = 300
private const val STACKED_KV_FONT_SCALE = 1.3f

@Composable
internal fun ResponsiveKeyValueRow(
    label: String,
    value: String,
    modifier: Modifier = Modifier,
    icon: ImageVector? = null,
    labelStyle: TextStyle = MaterialTheme.typography.bodyMedium,
    valueStyle: TextStyle = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.SemiBold),
) {
    val fontScale = LocalDensity.current.fontScale
    BoxWithConstraints(modifier = modifier.fillMaxWidth()) {
        val stack = maxWidth < STACKED_KV_WIDTH_DP.dp || fontScale >= STACKED_KV_FONT_SCALE
        if (stack) {
            Column(
                modifier = Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    if (icon != null) {
                        Icon(
                            imageVector = icon,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.size(18.dp),
                        )
                    }
                    Text(
                        text = label,
                        style = labelStyle,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        softWrap = true,
                    )
                }
                Text(
                    text = value,
                    style = valueStyle,
                    color = MaterialTheme.colorScheme.onSurface,
                    textAlign = TextAlign.Start,
                    softWrap = true,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        } else {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Row(
                    modifier = Modifier.weight(0.45f),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    if (icon != null) {
                        Icon(
                            imageVector = icon,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.size(18.dp),
                        )
                    }
                    Text(
                        text = label,
                        style = labelStyle,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        softWrap = true,
                    )
                }
                Text(
                    text = value,
                    style = valueStyle,
                    color = MaterialTheme.colorScheme.onSurface,
                    textAlign = TextAlign.End,
                    softWrap = true,
                    modifier = Modifier.weight(0.55f),
                )
            }
        }
    }
}

@Composable
internal fun UninstallConfirmationDialog(
    app: CatalogManager.CatalogApp,
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        shape = RoundedCornerShape(28.dp),
        icon = {
            Icon(
                imageVector = Icons.Rounded.DeleteOutline,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.error,
            )
        },
        title = { Text(text = stringResource(R.string.uninstall_dialog_title, app.name)) },
        text = {
            Column(modifier = Modifier.verticalScroll(rememberScrollState())) {
                Text(text = stringResource(R.string.uninstall_dialog_body))
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text(text = stringResource(R.string.action_cancel))
            }
        },
        confirmButton = {
            Button(
                onClick = onConfirm,
                colors =
                    ButtonDefaults.buttonColors(
                        containerColor = MaterialTheme.colorScheme.error,
                        contentColor = MaterialTheme.colorScheme.onError,
                    ),
                shape = CircleShape,
            ) {
                Text(text = stringResource(R.string.action_uninstall))
            }
        },
    )
}
