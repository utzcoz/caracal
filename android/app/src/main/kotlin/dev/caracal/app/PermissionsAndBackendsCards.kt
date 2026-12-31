package dev.caracal.app

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.CreateNewFolder
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.FolderOpen
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.caracal.backend.api.BackendCapabilities
import dev.caracal.backend.api.BackendTier

@Composable
internal fun PermissionsAndCapabilitiesCard(
    state: SettingsUiState,
    callbacks: PermissionsCardCallbacks,
    modifier: Modifier = Modifier,
) {
    Surface(
        modifier = modifier.fillMaxWidth(),
        shape = RoundedCornerShape(24.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
        tonalElevation = 1.dp,
    ) {
        Column(
            modifier = Modifier.padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = stringResource(R.string.settings_perms_header),
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.primary,
            )
            PermissionGrantRow(
                label = stringResource(R.string.settings_perm_notifications),
                granted = state.permissions.notificationsGranted,
                onGrant = { callbacks.onRequestPermission(RuntimePermissionHelper.PERM_NOTIFICATIONS) },
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            PermissionGrantRow(
                label = stringResource(R.string.settings_perm_microphone),
                granted = state.permissions.microphoneGranted,
                onGrant = { callbacks.onRequestPermission(RuntimePermissionHelper.PERM_RECORD_AUDIO) },
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            PermissionGrantRow(
                label = stringResource(R.string.settings_perm_camera),
                granted = state.permissions.cameraGranted,
                onGrant = { callbacks.onRequestPermission(RuntimePermissionHelper.PERM_CAMERA) },
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            CapabilitySwitchRow(
                title = stringResource(R.string.settings_cap_camera_title),
                subtitle = stringResource(R.string.settings_cap_camera_subtitle),
                checked = state.cameraBridgeEnabled,
                onCheckedChange = callbacks.onToggleCameraBridge,
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            CapabilitySwitchRow(
                title = stringResource(R.string.settings_cap_usb_title),
                subtitle = stringResource(R.string.settings_cap_usb_subtitle),
                checked = state.usbBridgeEnabled,
                onCheckedChange = callbacks.onToggleUsbBridge,
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            CapabilitySwitchRow(
                title = stringResource(R.string.settings_cap_network_title),
                subtitle = stringResource(R.string.settings_cap_network_subtitle),
                checked = state.guestNetworkEnabled,
                onCheckedChange = callbacks.onToggleGuestNetwork,
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            CapabilitySwitchRow(
                title = stringResource(R.string.settings_cap_sudo_title),
                subtitle = stringResource(R.string.settings_cap_sudo_subtitle),
                checked = state.terminalSudoEnabled,
                onCheckedChange = callbacks.onToggleTerminalSudo,
            )
            if (state.terminalSudoEnabled) {
                HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                CapabilitySwitchRow(
                    title = stringResource(R.string.settings_cap_sudo_confirm_title),
                    subtitle = stringResource(R.string.settings_cap_sudo_confirm_subtitle),
                    checked = state.terminalSudoConfirmNonApt,
                    onCheckedChange = callbacks.onToggleTerminalSudoConfirm,
                )
            }
        }
    }
}

@Composable
internal fun SharedFoldersCard(
    folders: List<SharedFolderMount>,
    permissions: CapabilityPermissionsState,
    onMountFolder: () -> Unit,
    onToggleReadOnly: (String, Boolean) -> Unit,
    onRemoveFolder: (String) -> Unit,
    onOpenAllFilesSettings: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Surface(
        modifier = modifier.fillMaxWidth(),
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
                    imageVector = Icons.Rounded.FolderOpen,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.size(20.dp),
                )
                Text(
                    text = stringResource(R.string.settings_folders_header),
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.primary,
                )
            }
            PermissionGrantRow(
                label = stringResource(R.string.settings_perm_all_files),
                granted = permissions.allFilesAccessGranted,
                onGrant = onOpenAllFilesSettings,
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            if (folders.isEmpty()) {
                Text(
                    text = stringResource(R.string.settings_folders_empty),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            } else {
                folders.forEach { mount ->
                    SharedFolderRow(
                        mount = mount,
                        onToggleReadOnly = { onToggleReadOnly(mount.uriString, !mount.readOnly) },
                        onRemove = { onRemoveFolder(mount.uriString) },
                    )
                }
            }
            FilledTonalButton(onClick = onMountFolder, shape = CircleShape) {
                Icon(
                    imageVector = Icons.Rounded.CreateNewFolder,
                    contentDescription = null,
                    modifier = Modifier.size(18.dp),
                )
                Spacer(modifier = Modifier.width(8.dp))
                Text(text = stringResource(R.string.settings_folders_mount))
            }
        }
    }
}

@Composable
internal fun RuntimeBackendCard(
    preferredBackend: BackendTier,
    capabilities: List<BackendCapabilities>,
    modifier: Modifier = Modifier,
    gpuDriverConfig: GpuDriverConfig = GpuDriverConfig(),
    onSelectBackend: (BackendTier) -> Unit = {},
    onSelectGpuDriver: (GpuDriverPreference) -> Unit = {},
    mesaPackStatus: MesaPackStatus = MesaPackStatus(false, "", false, false, 0L),
    subsystemCallbacks: SubsystemActionCallbacks = SubsystemActionCallbacks(),
) {
    Surface(
        modifier = modifier.fillMaxWidth(),
        shape = RoundedCornerShape(24.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
        tonalElevation = 1.dp,
    ) {
        Column(
            modifier = Modifier.padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = stringResource(R.string.settings_backend_header),
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.primary,
            )
            Text(
                text = stringResource(R.string.settings_backend_subtitle),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                BackendTier.entries.forEach { tier ->
                    val cap = capabilities.firstOrNull { it.tier == tier }
                    val available = cap?.available ?: (tier == BackendTier.TRACEBOX)
                    val isExperimental = tier == BackendTier.AVF || tier == BackendTier.ROOT_NS
                    val label =
                        when {
                            !available ->
                                "${tier.name} · ${stringResource(R.string.settings_backend_unavailable)}"
                            isExperimental ->
                                "${tier.name} · ${stringResource(R.string.settings_backend_experimental)}"
                            else -> tier.name
                        }
                    FilterChip(
                        selected = preferredBackend == tier,
                        enabled = available,
                        onClick = { onSelectBackend(tier) },
                        label = { Text(text = label, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                        shape = CircleShape,
                    )
                }
            }
            val notes = capabilities.filter { it.note.isNotBlank() && it.tier != BackendTier.TRACEBOX }
            if (notes.isNotEmpty()) {
                Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    notes.forEach { cap ->
                        Text(
                            text = "${cap.tier.name}: ${cap.note}",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
            val shizukuAvailable = capabilities.any { it.tier == BackendTier.SHIZUKU && it.available }
            if (shizukuAvailable) {
                OutlinedButton(
                    onClick = subsystemCallbacks.onApplyShizukuPhantomRelief,
                    shape = CircleShape,
                ) {
                    Text(text = stringResource(R.string.settings_shizuku_phantom_relief))
                }
            }
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            MesaGpuPackRow(
                status = mesaPackStatus,
                onDownload = subsystemCallbacks.onDownloadMesaPack,
                onImport = subsystemCallbacks.onImportMesaPack,
                onRemove = subsystemCallbacks.onRemoveMesaPack,
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            GpuDriverPrioritySection(
                config = gpuDriverConfig,
                onSelect = onSelectGpuDriver,
            )
        }
    }
}

@Composable
private fun GpuDriverPrioritySection(
    config: GpuDriverConfig,
    onSelect: (GpuDriverPreference) -> Unit,
) {
    val effectivePref =
        if (config.disabledByPolicy && config.preference == GpuDriverPreference.TURNIP) {
            GpuDriverPreference.VENUS
        } else {
            config.preference
        }
    val subtitleRes =
        if (config.disabledByPolicy) {
            R.string.settings_gpu_driver_mdm_locked
        } else {
            R.string.settings_gpu_driver_subtitle
        }
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(
            text = stringResource(R.string.settings_gpu_driver_title),
            style = MaterialTheme.typography.titleSmall,
        )
        Text(
            text = stringResource(subtitleRes),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            GpuDriverPreference.entries.forEach { pref ->
                val labelRes =
                    when (pref) {
                        GpuDriverPreference.AUTO -> R.string.settings_gpu_driver_auto
                        GpuDriverPreference.VENUS -> R.string.settings_gpu_driver_venus
                        GpuDriverPreference.TURNIP -> R.string.settings_gpu_driver_turnip
                    }
                val enabled = !config.disabledByPolicy || pref != GpuDriverPreference.TURNIP
                FilterChip(
                    selected = effectivePref == pref,
                    enabled = enabled,
                    onClick = { onSelect(pref) },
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
}

@Composable
private fun MesaGpuPackRow(
    status: MesaPackStatus,
    onDownload: () -> Unit,
    onImport: () -> Unit,
    onRemove: () -> Unit,
) {
    val drivers = buildList {
        if (status.hasVirtioIcd) add("Venus")
        if (status.hasTurnipIcd) add("Turnip")
    }
        .joinToString(" + ")
    val subtitle =
        if (status.installed) {
            val ver = status.version.ifBlank { stringResource(R.string.settings_mesa_custom_version) }
            val mb = formatBytesMb(status.sizeBytes)
            stringResource(R.string.settings_mesa_installed_summary, ver, drivers.ifBlank { "Vulkan" }, mb)
        } else if (status.bundledAvailable) {
            val ver = status.bundledVersion.ifBlank { stringResource(R.string.settings_mesa_custom_version) }
            stringResource(R.string.settings_mesa_bundled_ready, ver)
        } else {
            stringResource(R.string.settings_mesa_not_installed)
        }
    val primaryActionRes =
        if (status.bundledAvailable) {
            R.string.settings_mesa_install_bundled
        } else {
            R.string.settings_mesa_download
        }
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(
            text = stringResource(R.string.settings_mesa_title),
            style = MaterialTheme.typography.bodyLarge,
            color = MaterialTheme.colorScheme.onSurface,
        )
        Text(
            text = subtitle,
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            FilledTonalButton(onClick = onDownload, shape = CircleShape) {
                Text(text = stringResource(primaryActionRes))
            }
            OutlinedButton(onClick = onImport, shape = CircleShape) {
                Text(text = stringResource(R.string.settings_mesa_import_local))
            }
            if (status.installed) {
                OutlinedButton(onClick = onRemove, shape = CircleShape) {
                    Text(text = stringResource(R.string.settings_mesa_remove))
                }
            }
        }
    }
}

@Composable
internal fun WorkspaceBackupCard(
    lastBackupSummary: String,
    isBusy: Boolean,
    onExport: () -> Unit,
    onRestore: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Surface(
        modifier = modifier.fillMaxWidth(),
        shape = RoundedCornerShape(24.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
        tonalElevation = 1.dp,
    ) {
        Column(
            modifier = Modifier.padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = stringResource(R.string.settings_backup_header),
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.primary,
            )
            Text(
                text = stringResource(R.string.settings_backup_subtitle),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            if (lastBackupSummary.isNotBlank()) {
                Text(
                    text = lastBackupSummary,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurface,
                )
            }
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                FilledTonalButton(onClick = onExport, enabled = !isBusy, shape = CircleShape) {
                    Text(text = stringResource(R.string.settings_backup_export))
                }
                OutlinedButton(onClick = onRestore, enabled = !isBusy, shape = CircleShape) {
                    Text(text = stringResource(R.string.settings_backup_restore))
                }
            }
        }
    }
}

@Composable
internal fun RestoreAppsPromptDialog(
    apps: List<CatalogManager.CatalogApp>,
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
) {
    val names = apps.joinToString(", ") { it.name }
    AlertDialog(
        onDismissRequest = onDismiss,
        shape = RoundedCornerShape(28.dp),
        title = { Text(text = stringResource(R.string.settings_backup_reinstall_title)) },
        text = {
            Text(
                text =
                    pluralStringResource(
                        R.plurals.settings_backup_reinstall_body,
                        apps.size,
                        apps.size,
                        names,
                    ),
            )
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text(text = stringResource(R.string.settings_backup_reinstall_later))
            }
        },
        confirmButton = {
            FilledTonalButton(onClick = onConfirm, shape = CircleShape) {
                Text(text = stringResource(R.string.settings_backup_reinstall_confirm))
            }
        },
    )
}

@Composable
private fun PermissionGrantRow(
    label: String,
    granted: Boolean,
    onGrant: () -> Unit,
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.bodyLarge,
            color = MaterialTheme.colorScheme.onSurface,
            modifier = Modifier.weight(1f),
        )
        if (granted) {
            StatusPill(
                label = stringResource(R.string.settings_perm_granted),
                containerColor = MaterialTheme.colorScheme.primaryContainer,
                contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
            )
        } else {
            OutlinedButton(onClick = onGrant, shape = CircleShape) {
                Text(text = stringResource(R.string.settings_perm_grant))
            }
        }
    }
}

@Composable
private fun CapabilitySwitchRow(
    title: String,
    subtitle: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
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
        Switch(checked = checked, onCheckedChange = onCheckedChange)
    }
}

@Composable
private fun SharedFolderRow(
    mount: SharedFolderMount,
    onToggleReadOnly: () -> Unit,
    onRemove: () -> Unit,
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = "/mnt/android/${mount.guestName}",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurface,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                text = mount.hostPath,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        FilterChip(
            selected = mount.readOnly,
            onClick = onToggleReadOnly,
            label = {
                Text(
                    text =
                        stringResource(
                            if (mount.readOnly) R.string.settings_folders_ro
                            else R.string.settings_folders_rw,
                        ),
                )
            },
            shape = CircleShape,
        )
        IconButton(onClick = onRemove) {
            Icon(
                imageVector = Icons.Rounded.DeleteOutline,
                contentDescription = stringResource(R.string.settings_folders_remove),
            )
        }
    }
}
