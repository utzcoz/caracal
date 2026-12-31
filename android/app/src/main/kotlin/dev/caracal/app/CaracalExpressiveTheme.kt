package dev.caracal.app

import android.content.Context
import android.content.res.Configuration
import android.graphics.Color as AndroidColor
import android.widget.ImageView
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.MaterialExpressiveTheme
import androidx.compose.material3.MotionScheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import dev.caracal.backend.api.BackendCapabilities
import dev.caracal.backend.api.BackendTier
import dev.caracal.backend.tracebox.RootfsSlotState

private val CaracalDarkColorScheme =
    darkColorScheme(
        primary = Color(0xFFE87435),
        onPrimary = Color(0xFF1F0E05),
        primaryContainer = Color(0xFF5A2A10),
        onPrimaryContainer = Color(0xFFFFDBC9),
        secondary = Color(0xFFF0B48A),
        onSecondary = Color(0xFF47250C),
        secondaryContainer = Color(0xFF3A291C),
        onSecondaryContainer = Color(0xFFFFDCC4),
        tertiary = Color(0xFF66BB6A),
        onTertiary = Color(0xFF0A2E0D),
        tertiaryContainer = Color(0xFF2E7D32),
        onTertiaryContainer = Color(0xFFE8F5E9),
        background = Color(0xFF141A24),
        onBackground = Color(0xFFF3F6FA),
        surface = Color(0xFF141A24),
        onSurface = Color(0xFFF3F6FA),
        surfaceVariant = Color(0xFF253044),
        onSurfaceVariant = Color(0xFFA9B5C9),
        surfaceContainerLowest = Color(0xFF10161F),
        surfaceContainerLow = Color(0xFF18202D),
        surfaceContainer = Color(0xFF1E2636),
        surfaceContainerHigh = Color(0xFF253044),
        surfaceContainerHighest = Color(0xFF2F3C53),
        outline = Color(0xFF41506B),
        outlineVariant = Color(0xFF2A3549),
        error = Color(0xFFFFB4AB),
        onError = Color(0xFF690005),
        errorContainer = Color(0xFF93000A),
        onErrorContainer = Color(0xFFFFDAD6),
    )

private val CaracalLightColorScheme =
    lightColorScheme(
        primary = Color(0xFFC85A1E),
        onPrimary = Color(0xFFFFFFFF),
        primaryContainer = Color(0xFFFFDBC9),
        onPrimaryContainer = Color(0xFF3A1604),
        secondary = Color(0xFF775743),
        onSecondary = Color(0xFFFFFFFF),
        secondaryContainer = Color(0xFFFFDCC4),
        onSecondaryContainer = Color(0xFF2C1606),
        tertiary = Color(0xFF2E7D32),
        onTertiary = Color(0xFFFFFFFF),
        tertiaryContainer = Color(0xFFC8E6C9),
        onTertiaryContainer = Color(0xFF0A2E0D),
        background = Color(0xFFF8F9FC),
        onBackground = Color(0xFF141A24),
        surface = Color(0xFFF8F9FC),
        onSurface = Color(0xFF141A24),
        surfaceVariant = Color(0xFFE7ECF4),
        onSurfaceVariant = Color(0xFF4A566B),
        surfaceContainerLowest = Color(0xFFFFFFFF),
        surfaceContainerLow = Color(0xFFF2F5FA),
        surfaceContainer = Color(0xFFECEFF6),
        surfaceContainerHigh = Color(0xFFE5EAF2),
        surfaceContainerHighest = Color(0xFFDDE3EE),
        outline = Color(0xFF75829A),
        outlineVariant = Color(0xFFC9D2E1),
        error = Color(0xFFBA1A1A),
        onError = Color(0xFFFFFFFF),
        errorContainer = Color(0xFFFFDAD6),
        onErrorContainer = Color(0xFF410002),
    )

private val CaracalShapes =
    Shapes(
        extraSmall = RoundedCornerShape(8.dp),
        small = RoundedCornerShape(12.dp),
        medium = RoundedCornerShape(16.dp),
        large = RoundedCornerShape(24.dp),
        extraLarge = RoundedCornerShape(28.dp),
    )

private val CaracalTypography =
    Typography(
        displaySmall =
            TextStyle(
                fontWeight = FontWeight.Bold,
                fontSize = 34.sp,
                lineHeight = 40.sp,
                letterSpacing = 0.sp,
            ),
        headlineLarge =
            TextStyle(
                fontWeight = FontWeight.Bold,
                fontSize = 30.sp,
                lineHeight = 38.sp,
                letterSpacing = 0.sp,
            ),
        headlineSmall =
            TextStyle(
                fontWeight = FontWeight.Bold,
                fontSize = 22.sp,
                lineHeight = 30.sp,
                letterSpacing = 0.sp,
            ),
        titleLarge =
            TextStyle(
                fontWeight = FontWeight.Bold,
                fontSize = 20.sp,
                lineHeight = 26.sp,
            ),
        titleMedium =
            TextStyle(
                fontWeight = FontWeight.SemiBold,
                fontSize = 16.sp,
                lineHeight = 22.sp,
            ),
        titleSmall =
            TextStyle(
                fontWeight = FontWeight.SemiBold,
                fontSize = 14.sp,
                lineHeight = 20.sp,
            ),
        bodyLarge =
            TextStyle(
                fontWeight = FontWeight.Normal,
                fontSize = 15.sp,
                lineHeight = 22.sp,
            ),
        bodyMedium =
            TextStyle(
                fontWeight = FontWeight.Normal,
                fontSize = 14.sp,
                lineHeight = 20.sp,
            ),
        bodySmall =
            TextStyle(
                fontWeight = FontWeight.Normal,
                fontSize = 12.sp,
                lineHeight = 18.sp,
            ),
        labelLarge =
            TextStyle(
                fontWeight = FontWeight.SemiBold,
                fontSize = 14.sp,
                lineHeight = 20.sp,
            ),
        labelMedium =
            TextStyle(
                fontWeight = FontWeight.SemiBold,
                fontSize = 12.sp,
                lineHeight = 18.sp,
            ),
    )

enum class AppThemeMode(val prefValue: String) {
    SYSTEM("system"),
    LIGHT("light"),
    DARK("dark");

    companion object {
        fun fromPref(raw: String?): AppThemeMode = entries.firstOrNull { it.prefValue == raw } ?: SYSTEM
    }
}

internal fun resolveDarkTheme(themeMode: AppThemeMode, isSystemDark: Boolean): Boolean =
    when (themeMode) {
        AppThemeMode.SYSTEM -> isSystemDark
        AppThemeMode.LIGHT -> false
        AppThemeMode.DARK -> true
    }

internal fun isDarkThemeActive(context: Context): Boolean {
    val systemDark =
        (context.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) ==
            Configuration.UI_MODE_NIGHT_YES
    return resolveDarkTheme(CaracalPreferences.getThemeMode(context), systemDark)
}

@Composable
internal fun SyncSystemBars(activity: ComponentActivity, darkTheme: Boolean) {
    SideEffect {
        val barStyle =
            if (darkTheme) {
                SystemBarStyle.dark(AndroidColor.TRANSPARENT)
            } else {
                SystemBarStyle.light(AndroidColor.TRANSPARENT, AndroidColor.TRANSPARENT)
            }
        activity.enableEdgeToEdge(statusBarStyle = barStyle, navigationBarStyle = barStyle)
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun CaracalExpressiveTheme(
    darkTheme: Boolean = isSystemInDarkTheme(),
    dynamicColor: Boolean = false,
    content: @Composable () -> Unit,
) {
    val colorScheme =
        when {
            dynamicColor -> {
                val context = LocalContext.current
                if (darkTheme) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
            }
            darkTheme -> CaracalDarkColorScheme
            else -> CaracalLightColorScheme
        }
    MaterialExpressiveTheme(
        colorScheme = colorScheme,
        motionScheme = MotionScheme.expressive(),
        shapes = CaracalShapes,
        typography = CaracalTypography,
        content = content,
    )
}

@Composable
internal fun CaracalBrandIcon(modifier: Modifier = Modifier) {
    AndroidView(
        modifier = modifier,
        factory = { context ->
            ImageView(context).apply {
                setImageResource(R.mipmap.ic_launcher)
                scaleType = ImageView.ScaleType.FIT_CENTER
                contentDescription = "Caracal"
            }
        },
    )
}

internal data class SetupUiState(
    val isRunning: Boolean = false,
    val progress: Float = 0f,
    val statusMessage: String = "",
    val errorMessage: String? = null,
)

internal data class SettingsUiState(
    val hostArch: HostArchitecture,
    val debianVersion: String,
    val schemaVersion: Int,
    val compositorReady: Boolean,
    val dnsSummary: String,
    val landlockAbi: Int,
    val updateInfo: SystemUpdateInfo?,
    val isBusy: Boolean,
    val isCheckingUpdates: Boolean,
    val appVersionName: String,
    val dynamicColorEnabled: Boolean,
    val upscaleEnabled: Boolean = false,
    val selectedLanguage: AppLanguage = AppLanguage.SYSTEM,
    val selectedThemeMode: AppThemeMode = AppThemeMode.SYSTEM,
    val mirrorLabel: String = "",
    val activeOperation: ActiveAppOperation? = null,
    val permissions: CapabilityPermissionsState = CapabilityPermissionsState(),
    val cameraBridgeEnabled: Boolean = false,
    val usbBridgeEnabled: Boolean = false,
    val guestNetworkEnabled: Boolean = true,
    val terminalSudoEnabled: Boolean = true,
    val terminalSudoConfirmNonApt: Boolean = true,
    val sharedFolders: List<SharedFolderMount> = emptyList(),
    val preferredBackend: BackendTier = BackendTier.TRACEBOX,
    val backendCapabilities: List<BackendCapabilities> = emptyList(),
    val gpuDriverConfig: GpuDriverConfig = GpuDriverConfig(),
    val mesaPackStatus: MesaPackStatus = MesaPackStatus(false, "", false, false, 0L),
    val lastBackupSummary: String = "",
    val displayLaunchPreference: DisplayLaunchPreference = DisplayLaunchPreference.AUTO,
    val savedWindowBoundsCount: Int = 0,
    val rootfsSlotState: RootfsSlotState = RootfsSlotState(),
    val batteryUnrestricted: Boolean = true,
)

internal data class GpuDriverConfig(
    val preference: GpuDriverPreference = GpuDriverPreference.AUTO,
    val disabledByPolicy: Boolean = false,
)

internal data class PermissionsCardCallbacks(
    val onRequestPermission: (String) -> Unit = {},
    val onToggleCameraBridge: (Boolean) -> Unit = {},
    val onToggleUsbBridge: (Boolean) -> Unit = {},
    val onToggleGuestNetwork: (Boolean) -> Unit = {},
    val onToggleTerminalSudo: (Boolean) -> Unit = {},
    val onToggleTerminalSudoConfirm: (Boolean) -> Unit = {},
    val onOpenAllFilesSettings: () -> Unit = {},
)

internal data class SubsystemActionCallbacks(
    val onDownloadMesaPack: () -> Unit = {},
    val onImportMesaPack: () -> Unit = {},
    val onRemoveMesaPack: () -> Unit = {},
    val onExportWorkspace: () -> Unit = {},
    val onRestoreWorkspace: () -> Unit = {},
    val onApplyShizukuPhantomRelief: () -> Unit = {},
    val onSelectDisplayPreference: (DisplayLaunchPreference) -> Unit = {},
    val onResetWindowBounds: () -> Unit = {},
    val onRollbackOsSlot: () -> Unit = {},
    val onDeleteInactiveOsSlot: (String) -> Unit = {},
    val onRepairSubsystem: () -> Unit = {},
    val onOpenBatterySettings: () -> Unit = {},
    val onInstallAppUpdate: (AppUpdateManifest) -> Unit = {},
)
