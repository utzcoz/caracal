package dev.caracal.app

import android.content.ActivityNotFoundException
import androidx.annotation.StringRes
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowRight
import androidx.compose.material.icons.automirrored.rounded.OpenInNew
import androidx.compose.material.icons.rounded.BatteryAlert
import androidx.compose.material.icons.rounded.Build
import androidx.compose.material.icons.rounded.Description
import androidx.compose.material.icons.rounded.Dns
import androidx.compose.material.icons.rounded.FolderOpen
import androidx.compose.material.icons.rounded.Gavel
import androidx.compose.material.icons.rounded.Info
import androidx.compose.material.icons.rounded.Keyboard
import androidx.compose.material.icons.rounded.Mouse
import androidx.compose.material.icons.rounded.Palette
import androidx.compose.material.icons.rounded.Public
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Restore
import androidx.compose.material.icons.rounded.Security
import androidx.compose.material.icons.rounded.SystemUpdateAlt
import androidx.compose.material.icons.rounded.Terminal
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.caracal.backend.api.BackendTier
import dev.caracal.backend.tracebox.SubsystemMigrator

private enum class SettingsSection(
    @get:StringRes val titleRes: Int,
    @get:StringRes val subtitleRes: Int,
    val icon: ImageVector,
) {
    GENERAL(
        titleRes = R.string.settings_cat_general_title,
        subtitleRes = R.string.settings_cat_general_subtitle,
        icon = Icons.Rounded.Tune,
    ),
    INPUT_SECURITY(
        titleRes = R.string.settings_cat_input_title,
        subtitleRes = R.string.settings_cat_input_subtitle,
        icon = Icons.Rounded.Security,
    ),
    STORAGE_APPEARANCE(
        titleRes = R.string.settings_cat_storage_title,
        subtitleRes = R.string.settings_cat_storage_subtitle,
        icon = Icons.Rounded.Palette,
    ),
    ABOUT_LEGAL(
        titleRes = R.string.settings_cat_about_title,
        subtitleRes = R.string.settings_cat_about_subtitle,
        icon = Icons.Rounded.Info,
    ),
}

@Composable
internal fun SettingsScreen(
    adaptiveState: CaracalAdaptiveState,
    state: SettingsUiState,
    onCheckUpdates: () -> Unit,
    onUpgradePackages: () -> Unit,
    onToggleDynamicColor: (Boolean) -> Unit,
    onOpenLicenses: (String?) -> Unit,
    onResetConfirmed: () -> Unit,
    onOpenDiagnostics: () -> Unit,
    modifier: Modifier = Modifier,
    onToggleUpscale: (Boolean) -> Unit = {},
    onSelectLanguage: (AppLanguage) -> Unit = {},
    onSelectThemeMode: (AppThemeMode) -> Unit = {},
    onOpenMirrors: () -> Unit = {},
    permissionsCallbacks: PermissionsCardCallbacks = PermissionsCardCallbacks(),
    onMountSharedFolder: () -> Unit = {},
    onToggleSharedFolderReadOnly: (String, Boolean) -> Unit = { _, _ -> },
    onRemoveSharedFolder: (String) -> Unit = {},
    onSelectBackend: (BackendTier) -> Unit = {},
    onToggleTurnip: (Boolean) -> Unit = {},
    subsystemCallbacks: SubsystemActionCallbacks = SubsystemActionCallbacks(),
) {
    val context = LocalContext.current
    val phantom = rememberPhantomProcessStatus()
    val recentExit = rememberRecentAbnormalExit()
    var exitBannerDismissed by remember { mutableStateOf(false) }
    var showResetDialog by remember { mutableStateOf(false) }
    var selectedSection by remember { mutableStateOf(SettingsSection.GENERAL) }

    val openDevOptions: () -> Unit = {
        try {
            context.startActivity(PhantomProcessDetector.devOptionsIntent())
        } catch (_: ActivityNotFoundException) {
            // Developer Options activity unavailable on this device.
        } catch (_: SecurityException) {
            // Device policy blocks launching Developer Options directly.
        }
    }

    if (showResetDialog) {
        AlertDialog(
            onDismissRequest = { showResetDialog = false },
            shape = RoundedCornerShape(28.dp),
            icon = {
                Icon(
                    imageVector = Icons.Rounded.Restore,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.error,
                )
            },
            title = { Text(text = stringResource(R.string.settings_reset_title)) },
            text = {
                Column(modifier = Modifier.verticalScroll(rememberScrollState())) {
                    Text(text = stringResource(R.string.settings_reset_body))
                }
            },
            dismissButton = {
                TextButton(onClick = { showResetDialog = false }) {
                    Text(text = stringResource(R.string.action_cancel))
                }
            },
            confirmButton = {
                Button(
                    onClick = {
                        showResetDialog = false
                        onResetConfirmed()
                    },
                    colors =
                        ButtonDefaults.buttonColors(
                            containerColor = MaterialTheme.colorScheme.error,
                            contentColor = MaterialTheme.colorScheme.onError,
                        ),
                    shape = CircleShape,
                ) {
                    Text(text = stringResource(R.string.action_reset))
                }
            },
        )
    }

    val useTwoPane = adaptiveState.usePermanentDrawer
    Column(
        modifier = modifier.fillMaxSize(),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        AnimatedVisibility(visible = state.activeOperation != null) {
            state.activeOperation?.let { op ->
                ActiveOperationCard(
                    message = op.message,
                    detail = op.detail,
                    modifier =
                        Modifier.widthIn(max = if (useTwoPane) 1180.dp else 720.dp)
                            .padding(start = 20.dp, end = 20.dp, top = 16.dp),
                )
            }
        }
        Box(modifier = Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.TopCenter) {
            if (useTwoPane) {
                Row(
                    modifier = Modifier.fillMaxSize().widthIn(max = 1180.dp).padding(20.dp),
                    horizontalArrangement = Arrangement.spacedBy(20.dp),
                ) {
                    Column(
                        modifier =
                            Modifier.width(272.dp).fillMaxHeight().verticalScroll(rememberScrollState()),
                        verticalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Text(
                            text = stringResource(R.string.settings_title),
                            style = MaterialTheme.typography.headlineSmall,
                            color = MaterialTheme.colorScheme.onBackground,
                            modifier = Modifier.padding(horizontal = 4.dp, vertical = 4.dp),
                        )
                        SettingsSection.entries.forEach { section ->
                            SettingsCategoryItem(
                                section = section,
                                selected = section == selectedSection,
                                hasUpdateBadge =
                                    section == SettingsSection.GENERAL &&
                                        (state.updateInfo?.upgradableCount ?: 0) > 0,
                                onClick = { selectedSection = section },
                            )
                        }
                    }

                    Column(
                        modifier = Modifier.weight(1f).fillMaxHeight().verticalScroll(rememberScrollState()),
                        verticalArrangement = Arrangement.spacedBy(16.dp),
                    ) {
                        when (selectedSection) {
                            SettingsSection.GENERAL -> {
                                if (recentExit != null && !exitBannerDismissed) {
                                    AbnormalExitRecoveryCard(
                                        record = recentExit,
                                        onOpenBatterySettings = subsystemCallbacks.onOpenBatterySettings,
                                        onRepairSubsystem = subsystemCallbacks.onRepairSubsystem,
                                        onDismiss = { exitBannerDismissed = true },
                                    )
                                }
                                SoftwareUpdatesCard(
                                    state = state,
                                    onCheckUpdates = onCheckUpdates,
                                    onUpgradePackages = onUpgradePackages,
                                    onInstallAppUpdate = subsystemCallbacks.onInstallAppUpdate,
                                )
                                LinuxEnvironmentCard(
                                    state = state,
                                    onOpenMirrors = onOpenMirrors,
                                    onRequestReset = { showResetDialog = true },
                                    onRollbackSlot = subsystemCallbacks.onRollbackOsSlot,
                                    onDeleteInactiveSlot = subsystemCallbacks.onDeleteInactiveOsSlot,
                                    onRepairSubsystem = subsystemCallbacks.onRepairSubsystem,
                                    onOpenBatterySettings = subsystemCallbacks.onOpenBatterySettings,
                                )
                            }
                            SettingsSection.INPUT_SECURITY -> {
                                InputAndSecurityCard(state.dnsSummary, state.landlockAbi)
                                PermissionsAndCapabilitiesCard(state, permissionsCallbacks)
                                RuntimeBackendCard(
                                    preferredBackend = state.preferredBackend,
                                    capabilities = state.backendCapabilities,
                                    experimentalTurnipEnabled = state.experimentalTurnipEnabled,
                                    onSelectBackend = onSelectBackend,
                                    onToggleTurnip = onToggleTurnip,
                                    mesaPackStatus = state.mesaPackStatus,
                                    subsystemCallbacks = subsystemCallbacks,
                                )
                                if (phantom.monitoringEnabled) {
                                    BackgroundProcessCard(
                                        summary = localizedPhantomSummary(phantom),
                                        onOpenDevOptions = openDevOptions,
                                    )
                                }
                            }
                            SettingsSection.STORAGE_APPEARANCE -> {
                                AppearanceCard(
                                    selectedLanguage = state.selectedLanguage,
                                    selectedThemeMode = state.selectedThemeMode,
                                    dynamicColorEnabled = state.dynamicColorEnabled,
                                    upscaleEnabled = state.upscaleEnabled,
                                    onSelectLanguage = onSelectLanguage,
                                    onSelectThemeMode = onSelectThemeMode,
                                    onToggleDynamicColor = onToggleDynamicColor,
                                    onToggleUpscale = onToggleUpscale,
                                )
                                DisplayAndWindowCard(
                                    selectedDisplayPref = state.displayLaunchPreference,
                                    savedBoundsCount = state.savedWindowBoundsCount,
                                    onSelectDisplayPref = subsystemCallbacks.onSelectDisplayPreference,
                                    onResetWindowBounds = subsystemCallbacks.onResetWindowBounds,
                                )
                                SharedFoldersCard(
                                    folders = state.sharedFolders,
                                    permissions = state.permissions,
                                    onMountFolder = onMountSharedFolder,
                                    onToggleReadOnly = onToggleSharedFolderReadOnly,
                                    onRemoveFolder = onRemoveSharedFolder,
                                    onOpenAllFilesSettings = permissionsCallbacks.onOpenAllFilesSettings,
                                )
                                WorkspaceBackupCard(
                                    lastBackupSummary = state.lastBackupSummary,
                                    isBusy = state.isBusy,
                                    onExport = subsystemCallbacks.onExportWorkspace,
                                    onRestore = subsystemCallbacks.onRestoreWorkspace,
                                )
                                FilesAndPackagesCard()
                            }
                            SettingsSection.ABOUT_LEGAL -> {
                                AboutAndLegalCard(
                                    appVersionName = state.appVersionName,
                                    onOpenLicenses = onOpenLicenses,
                                )
                                DeveloperToolsCard(onOpenDiagnostics = onOpenDiagnostics)
                            }
                        }
                    }
                }
            } else {
                LazyColumn(
                    modifier = Modifier.fillMaxSize().widthIn(max = 720.dp),
                    contentPadding = PaddingValues(horizontal = 20.dp, vertical = 20.dp),
                    verticalArrangement = Arrangement.spacedBy(16.dp),
                ) {
                    item(key = "title") {
                        Text(
                            text = stringResource(R.string.settings_title),
                            style = MaterialTheme.typography.headlineSmall,
                            color = MaterialTheme.colorScheme.onBackground,
                        )
                    }
                    if (recentExit != null && !exitBannerDismissed) {
                        item(key = "exit-recovery") {
                            AbnormalExitRecoveryCard(
                                record = recentExit,
                                onOpenBatterySettings = subsystemCallbacks.onOpenBatterySettings,
                                onRepairSubsystem = subsystemCallbacks.onRepairSubsystem,
                                onDismiss = { exitBannerDismissed = true },
                            )
                        }
                    }
                    item(key = "updates") {
                        SoftwareUpdatesCard(
                            state = state,
                            onCheckUpdates = onCheckUpdates,
                            onUpgradePackages = onUpgradePackages,
                            onInstallAppUpdate = subsystemCallbacks.onInstallAppUpdate,
                        )
                    }
                    item(key = "env") {
                        LinuxEnvironmentCard(
                            state = state,
                            onOpenMirrors = onOpenMirrors,
                            onRequestReset = { showResetDialog = true },
                            onRollbackSlot = subsystemCallbacks.onRollbackOsSlot,
                            onDeleteInactiveSlot = subsystemCallbacks.onDeleteInactiveOsSlot,
                            onRepairSubsystem = subsystemCallbacks.onRepairSubsystem,
                            onOpenBatterySettings = subsystemCallbacks.onOpenBatterySettings,
                        )
                    }
                    item(key = "appearance") {
                        AppearanceCard(
                            selectedLanguage = state.selectedLanguage,
                            selectedThemeMode = state.selectedThemeMode,
                            dynamicColorEnabled = state.dynamicColorEnabled,
                            upscaleEnabled = state.upscaleEnabled,
                            onSelectLanguage = onSelectLanguage,
                            onSelectThemeMode = onSelectThemeMode,
                            onToggleDynamicColor = onToggleDynamicColor,
                            onToggleUpscale = onToggleUpscale,
                        )
                    }
                    item(key = "input-security") {
                        InputAndSecurityCard(state.dnsSummary, state.landlockAbi)
                    }
                    if (phantom.monitoringEnabled) {
                        item(key = "phantom") {
                            BackgroundProcessCard(
                                summary = localizedPhantomSummary(phantom),
                                onOpenDevOptions = openDevOptions,
                            )
                        }
                    }
                    item(key = "files") { FilesAndPackagesCard() }
                    item(key = "about") {
                        AboutAndLegalCard(
                            appVersionName = state.appVersionName,
                            onOpenLicenses = onOpenLicenses,
                        )
                    }
                    item(key = "permissions") {
                        PermissionsAndCapabilitiesCard(state, permissionsCallbacks)
                    }
                    item(key = "shared-folders") {
                        SharedFoldersCard(
                            folders = state.sharedFolders,
                            permissions = state.permissions,
                            onMountFolder = onMountSharedFolder,
                            onToggleReadOnly = onToggleSharedFolderReadOnly,
                            onRemoveFolder = onRemoveSharedFolder,
                            onOpenAllFilesSettings = permissionsCallbacks.onOpenAllFilesSettings,
                        )
                    }
                    item(key = "backup") {
                        WorkspaceBackupCard(
                            lastBackupSummary = state.lastBackupSummary,
                            isBusy = state.isBusy,
                            onExport = subsystemCallbacks.onExportWorkspace,
                            onRestore = subsystemCallbacks.onRestoreWorkspace,
                        )
                    }
                    item(key = "display-window") {
                        DisplayAndWindowCard(
                            selectedDisplayPref = state.displayLaunchPreference,
                            savedBoundsCount = state.savedWindowBoundsCount,
                            onSelectDisplayPref = subsystemCallbacks.onSelectDisplayPreference,
                            onResetWindowBounds = subsystemCallbacks.onResetWindowBounds,
                        )
                    }
                    item(key = "backends") {
                        RuntimeBackendCard(
                            preferredBackend = state.preferredBackend,
                            capabilities = state.backendCapabilities,
                            experimentalTurnipEnabled = state.experimentalTurnipEnabled,
                            onSelectBackend = onSelectBackend,
                            onToggleTurnip = onToggleTurnip,
                            mesaPackStatus = state.mesaPackStatus,
                            subsystemCallbacks = subsystemCallbacks,
                        )
                    }
                    item(key = "advanced") {
                        DeveloperToolsCard(onOpenDiagnostics = onOpenDiagnostics)
                    }
                }
            }
        }
    }
}

@Composable
private fun SettingsCategoryItem(
    section: SettingsSection,
    selected: Boolean,
    hasUpdateBadge: Boolean,
    onClick: () -> Unit,
) {
    val containerColor =
        if (selected) {
            MaterialTheme.colorScheme.primaryContainer
        } else {
            MaterialTheme.colorScheme.surfaceContainer
        }
    val border = if (selected) BorderStroke(1.dp, MaterialTheme.colorScheme.primary) else null
    val titleColor =
        if (selected) {
            MaterialTheme.colorScheme.onPrimaryContainer
        } else {
            MaterialTheme.colorScheme.onSurface
        }
    val subtitleColor =
        if (selected) {
            MaterialTheme.colorScheme.onPrimaryContainer.copy(alpha = 0.8f)
        } else {
            MaterialTheme.colorScheme.onSurfaceVariant
        }

    Surface(
        onClick = onClick,
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(20.dp),
        color = containerColor,
        border = border,
    ) {
        Row(
            modifier = Modifier.padding(16.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Icon(
                imageVector = section.icon,
                contentDescription = null,
                tint = titleColor,
                modifier = Modifier.size(20.dp),
            )
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = stringResource(section.titleRes),
                    style = MaterialTheme.typography.titleSmall,
                    color = titleColor,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = stringResource(section.subtitleRes),
                    style = MaterialTheme.typography.bodySmall,
                    color = subtitleColor,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            if (hasUpdateBadge) {
                Surface(
                    modifier = Modifier.size(10.dp),
                    shape = CircleShape,
                    color = MaterialTheme.colorScheme.primary,
                ) {}
            }
        }
    }
}

@Composable
private fun SoftwareUpdatesCard(
    state: SettingsUiState,
    onCheckUpdates: () -> Unit,
    onUpgradePackages: () -> Unit,
    onInstallAppUpdate: (AppUpdateManifest) -> Unit = {},
) {
    val updateCount = state.updateInfo?.upgradableCount ?: 0
    val appUpdate = state.updateInfo?.availableAppUpdate

    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(24.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
        tonalElevation = 1.dp,
    ) {
        Column(
            modifier = Modifier.padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
                itemVerticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = stringResource(R.string.settings_updates_header),
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.primary,
                )
                state.updateInfo?.let { info ->
                    val hasUpdates = info.upgradableCount > 0
                    StatusPill(
                        label = localizedUpdateCount(info.upgradableCount),
                        containerColor =
                            if (hasUpdates) {
                                MaterialTheme.colorScheme.primaryContainer
                            } else {
                                MaterialTheme.colorScheme.tertiaryContainer
                            },
                        contentColor =
                            if (hasUpdates) {
                                MaterialTheme.colorScheme.onPrimaryContainer
                            } else {
                                MaterialTheme.colorScheme.onTertiaryContainer
                            },
                    )
                }
            }
            Text(
                text = stringResource(R.string.settings_updates_desc),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            state.updateInfo?.let { info ->
                Text(
                    text = info.summary,
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurface,
                )
            }
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                FilledTonalButton(
                    onClick = onCheckUpdates,
                    enabled = !state.isBusy && !state.isCheckingUpdates,
                    shape = CircleShape,
                ) {
                    Icon(
                        imageVector = Icons.Rounded.Refresh,
                        contentDescription = null,
                        modifier = Modifier.size(18.dp),
                    )
                    Spacer(modifier = Modifier.width(6.dp))
                    Text(
                        text =
                            stringResource(
                                if (state.isCheckingUpdates) {
                                    R.string.settings_updates_checking
                                } else {
                                    R.string.settings_updates_check
                                },
                            ),
                    )
                }
                Button(
                    onClick = onUpgradePackages,
                    enabled = !state.isBusy && !state.isCheckingUpdates && updateCount > 0,
                    shape = CircleShape,
                ) {
                    Icon(
                        imageVector = Icons.Rounded.SystemUpdateAlt,
                        contentDescription = null,
                        modifier = Modifier.size(18.dp),
                    )
                    Spacer(modifier = Modifier.width(6.dp))
                    Text(text = stringResource(R.string.settings_updates_install))
                }
                if (appUpdate != null) {
                    FilledTonalButton(
                        onClick = { onInstallAppUpdate(appUpdate) },
                        enabled = !state.isBusy && !state.isCheckingUpdates,
                        shape = CircleShape,
                    ) {
                        Text(
                            text =
                                stringResource(
                                    R.string.settings_updates_install_app,
                                    appUpdate.versionName,
                                ),
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun LinuxEnvironmentCard(
    state: SettingsUiState,
    onOpenMirrors: () -> Unit,
    onRequestReset: () -> Unit,
    onRollbackSlot: () -> Unit = {},
    onDeleteInactiveSlot: (String) -> Unit = {},
    onRepairSubsystem: () -> Unit = {},
    onOpenBatterySettings: () -> Unit = {},
) {
    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(24.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
        tonalElevation = 1.dp,
    ) {
        Column(
            modifier = Modifier.padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = stringResource(R.string.settings_env_header),
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.primary,
            )
            KeyValueRow(
                label = stringResource(R.string.settings_env_os),
                value = stringResource(R.string.settings_env_os_val, state.debianVersion),
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            KeyValueRow(label = stringResource(R.string.settings_env_de), value = "KDE Plasma 6")
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            KeyValueRow(
                label = stringResource(R.string.settings_env_account),
                value = stringResource(R.string.settings_env_account_val, SubsystemMigrator.DEFAULT_USER),
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            KeyValueRow(
                label = stringResource(R.string.settings_env_arch),
                value = state.hostArch.displayLabel,
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            KeyValueRow(
                label = stringResource(R.string.settings_env_display),
                value =
                    stringResource(
                        if (state.compositorReady) {
                            R.string.settings_env_ready
                        } else {
                            R.string.settings_env_unavailable
                        },
                    ),
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            KeyValueRow(
                label = stringResource(R.string.settings_env_schema),
                value = stringResource(R.string.settings_env_schema_val, state.schemaVersion),
            )
            val slotState = state.rootfsSlotState
            if (slotState.activeSlot.isNotBlank()) {
                HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                KeyValueRow(
                    label = stringResource(R.string.settings_env_slot),
                    value =
                        stringResource(
                            R.string.settings_env_slot_val,
                            slotState.activeSlot,
                            stringResource(
                                if (slotState.externalHomeEnabled) {
                                    R.string.settings_env_slot_home_shared
                                } else {
                                    R.string.settings_env_slot_home_embedded
                                },
                            ),
                        ),
                )
            }
            val prevSlot = slotState.previousSlot
            if (prevSlot != null) {
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    FilledTonalButton(
                        onClick = onRollbackSlot,
                        enabled = !state.isBusy,
                        shape = CircleShape,
                    ) {
                        Text(text = stringResource(R.string.settings_env_slot_rollback, prevSlot))
                    }
                    OutlinedButton(
                        onClick = { onDeleteInactiveSlot(prevSlot) },
                        enabled = !state.isBusy,
                        shape = CircleShape,
                    ) {
                        Text(text = stringResource(R.string.settings_env_slot_delete, prevSlot))
                    }
                }
            }
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            ActionLinkRow(
                title = stringResource(R.string.settings_mirrors_title),
                subtitle = state.mirrorLabel.ifBlank { stringResource(R.string.mirror_preset_official) },
                icon = Icons.Rounded.Public,
                onClick = onOpenMirrors,
            )

            if (!state.batteryUnrestricted) {
                HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                ActionLinkRow(
                    title = stringResource(R.string.settings_battery_title),
                    subtitle = stringResource(R.string.settings_battery_subtitle),
                    icon = Icons.Rounded.BatteryAlert,
                    onClick = onOpenBatterySettings,
                )
            }
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
                modifier = Modifier.padding(top = 4.dp),
            ) {
                FilledTonalButton(
                    onClick = onRepairSubsystem,
                    enabled = !state.isBusy,
                    shape = CircleShape,
                ) {
                    Icon(
                        imageVector = Icons.Rounded.Build,
                        contentDescription = null,
                        modifier = Modifier.size(18.dp),
                    )
                    Spacer(modifier = Modifier.width(6.dp))
                    Text(text = stringResource(R.string.settings_env_repair))
                }
                OutlinedButton(
                    onClick = onRequestReset,
                    enabled = !state.isBusy,
                    shape = CircleShape,
                    colors =
                        ButtonDefaults.outlinedButtonColors(
                            contentColor = MaterialTheme.colorScheme.error,
                        ),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.Restore,
                        contentDescription = null,
                        modifier = Modifier.size(18.dp),
                    )
                    Spacer(modifier = Modifier.width(6.dp))
                    Text(text = stringResource(R.string.settings_env_reset))
                }
            }
        }
    }
}

@Composable
private fun AppearanceCard(
    selectedLanguage: AppLanguage,
    selectedThemeMode: AppThemeMode,
    dynamicColorEnabled: Boolean,
    upscaleEnabled: Boolean,
    onSelectLanguage: (AppLanguage) -> Unit,
    onSelectThemeMode: (AppThemeMode) -> Unit,
    onToggleDynamicColor: (Boolean) -> Unit,
    onToggleUpscale: (Boolean) -> Unit,
) {
    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(24.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
        tonalElevation = 1.dp,
    ) {
        Column(
            modifier = Modifier.padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Text(
                text = stringResource(R.string.settings_appearance_header),
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.primary,
            )
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(
                    text = stringResource(R.string.settings_theme_title),
                    style = MaterialTheme.typography.bodyLarge,
                    color = MaterialTheme.colorScheme.onSurface,
                )
                Text(
                    text = stringResource(R.string.settings_theme_subtitle),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    val themeOptions =
                        listOf(
                            AppThemeMode.SYSTEM to R.string.settings_theme_system,
                            AppThemeMode.LIGHT to R.string.settings_theme_light,
                            AppThemeMode.DARK to R.string.settings_theme_dark,
                        )
                    themeOptions.forEach { (mode, labelRes) ->
                        FilterChip(
                            selected = selectedThemeMode == mode,
                            onClick = { onSelectThemeMode(mode) },
                            label = {
                                Text(
                                    text = stringResource(labelRes),
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            },
                            shape = CircleShape,
                        )
                    }
                }
            }
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(
                    text = stringResource(R.string.settings_lang_title),
                    style = MaterialTheme.typography.bodyLarge,
                    color = MaterialTheme.colorScheme.onSurface,
                )
                Text(
                    text = stringResource(R.string.settings_lang_subtitle),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    val options =
                        listOf(
                            AppLanguage.SYSTEM to R.string.settings_lang_system,
                            AppLanguage.ENGLISH to R.string.settings_lang_en,
                            AppLanguage.CHINESE_SIMPLIFIED to R.string.settings_lang_zh_cn,
                            AppLanguage.CHINESE_HK to R.string.settings_lang_zh_hk,
                            AppLanguage.CHINESE_TW to R.string.settings_lang_zh_tw,
                        )
                    options.forEach { (lang, labelRes) ->
                        FilterChip(
                            selected = selectedLanguage == lang,
                            onClick = { onSelectLanguage(lang) },
                            label = {
                                Text(
                                    text = stringResource(labelRes),
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            },
                            shape = CircleShape,
                        )
                    }
                }
            }
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = stringResource(R.string.settings_dynamic_color_title),
                        style = MaterialTheme.typography.bodyLarge,
                        color = MaterialTheme.colorScheme.onSurface,
                    )
                    Text(
                        text = stringResource(R.string.settings_dynamic_color_subtitle),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                Switch(
                    checked = dynamicColorEnabled,
                    onCheckedChange = onToggleDynamicColor,
                )
            }
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = stringResource(R.string.settings_upscale_title),
                        style = MaterialTheme.typography.bodyLarge,
                        color = MaterialTheme.colorScheme.onSurface,
                    )
                    Text(
                        text = stringResource(R.string.settings_upscale_subtitle),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                Switch(
                    checked = upscaleEnabled,
                    onCheckedChange = onToggleUpscale,
                )
            }
        }
    }
}

@Composable
private fun InputAndSecurityCard(
    dnsSummary: String,
    landlockAbi: Int,
) {
    val isolationText =
        if (landlockAbi > 0) {
            stringResource(R.string.settings_isolation_landlock, landlockAbi)
        } else {
            stringResource(R.string.settings_isolation_sandbox)
        }

    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(24.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
        tonalElevation = 1.dp,
    ) {
        Column(
            modifier = Modifier.padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = stringResource(R.string.settings_input_header),
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.primary,
            )
            KeyValueRow(
                label = stringResource(R.string.settings_keyboard_label),
                value = stringResource(R.string.settings_keyboard_val),
                icon = Icons.Rounded.Keyboard,
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            KeyValueRow(
                label = stringResource(R.string.settings_pointer_label),
                value = stringResource(R.string.settings_pointer_val),
                icon = Icons.Rounded.Mouse,
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            KeyValueRow(
                label = stringResource(R.string.settings_dns_label),
                value = dnsSummary,
                icon = Icons.Rounded.Dns,
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            KeyValueRow(
                label = stringResource(R.string.settings_isolation_label),
                value = isolationText,
                icon = Icons.Rounded.Security,
            )
        }
    }
}

@Composable
private fun FilesAndPackagesCard() {
    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(24.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
        tonalElevation = 1.dp,
    ) {
        Column(
            modifier = Modifier.padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Icon(
                    imageVector = Icons.Rounded.FolderOpen,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.size(20.dp),
                )
                Text(
                    text = stringResource(R.string.settings_files_header),
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.primary,
                )
            }
            Text(
                text = stringResource(R.string.settings_files_body),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
private fun AboutAndLegalCard(
    appVersionName: String,
    onOpenLicenses: (String?) -> Unit,
) {
    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(24.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
        tonalElevation = 1.dp,
    ) {
        Column(
            modifier = Modifier.padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                text = stringResource(R.string.settings_about_header),
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.primary,
            )
            KeyValueRow(label = stringResource(R.string.settings_about_version), value = appVersionName)
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            ActionLinkRow(
                title = stringResource(R.string.settings_about_license_title),
                subtitle = stringResource(R.string.settings_about_license_subtitle),
                icon = Icons.Rounded.Gavel,
                onClick = { onOpenLicenses(LicenseRepository.CARACAL_ID) },
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            ActionLinkRow(
                title = stringResource(R.string.settings_about_oss_title),
                subtitle = stringResource(R.string.settings_about_oss_subtitle),
                icon = Icons.Rounded.Description,
                onClick = { onOpenLicenses(null) },
            )
        }
    }
}

@Composable
private fun ActionLinkRow(
    title: String,
    subtitle: String,
    icon: ImageVector,
    onClick: () -> Unit,
) {
    Surface(
        onClick = onClick,
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(14.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
    ) {
        Row(
            modifier = Modifier.padding(vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.size(20.dp),
            )
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = title,
                    style = MaterialTheme.typography.bodyLarge,
                    color = MaterialTheme.colorScheme.onSurface,
                )
                Text(
                    text = subtitle,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            Icon(
                imageVector = Icons.AutoMirrored.Rounded.KeyboardArrowRight,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
private fun DeveloperToolsCard(onOpenDiagnostics: () -> Unit) {
    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(24.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
        tonalElevation = 1.dp,
    ) {
        Column(
            modifier = Modifier.padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Icon(
                    imageVector = Icons.Rounded.Terminal,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.size(20.dp),
                )
                Text(
                    text = stringResource(R.string.settings_dev_header),
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.primary,
                )
            }
            Text(
                text = stringResource(R.string.settings_dev_body),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            FilledTonalButton(
                onClick = onOpenDiagnostics,
                shape = CircleShape,
            ) {
                Icon(
                    imageVector = Icons.AutoMirrored.Rounded.OpenInNew,
                    contentDescription = null,
                    modifier = Modifier.size(18.dp),
                )
                Spacer(modifier = Modifier.width(8.dp))
                Text(text = stringResource(R.string.settings_dev_button))
            }
        }
    }
}

@Composable
private fun KeyValueRow(
    label: String,
    value: String,
    icon: ImageVector? = null,
) {
    ResponsiveKeyValueRow(label = label, value = value, icon = icon)
}
