package dev.caracal.app

import android.content.ActivityNotFoundException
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
import androidx.compose.material.icons.automirrored.rounded.OpenInNew
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.Description
import androidx.compose.material.icons.rounded.Dns
import androidx.compose.material.icons.rounded.FolderOpen
import androidx.compose.material.icons.rounded.Gavel
import androidx.compose.material.icons.rounded.Info
import androidx.compose.material.icons.rounded.Keyboard
import androidx.compose.material.icons.rounded.Mouse
import androidx.compose.material.icons.rounded.Palette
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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import dev.caracal.backend.tracebox.SubsystemMigrator

private enum class SettingsSection(
    val title: String,
    val subtitle: String,
    val icon: ImageVector,
) {
    GENERAL(
        title = "General & Updates",
        subtitle = "Debian updates and environment",
        icon = Icons.Rounded.Tune,
    ),
    INPUT_SECURITY(
        title = "Input & Security",
        subtitle = "Keyboard, mouse, DNS, isolation",
        icon = Icons.Rounded.Security,
    ),
    STORAGE_APPEARANCE(
        title = "Storage & Appearance",
        subtitle = "Files, packages, and theme",
        icon = Icons.Rounded.Palette,
    ),
    ABOUT_LEGAL(
        title = "About & Legal",
        subtitle = "Version, licenses, diagnostics",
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
) {
    val context = LocalContext.current
    val phantom = rememberPhantomProcessStatus()
    var showResetDialog by remember { mutableStateOf(false) }
    var selectedSection by remember { mutableStateOf(SettingsSection.GENERAL) }

    val openDevOptions: () -> Unit = {
        try {
            context.startActivity(PhantomProcessDetector.devOptionsIntent())
        } catch (_: ActivityNotFoundException) {
            Unit
        } catch (_: SecurityException) {
            Unit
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
            title = { Text(text = "Reset Linux Environment?") },
            text = {
                Text(
                    text =
                        "This permanently deletes the local Debian 13 environment, installed apps, " +
                            "and personal files inside Caracal. You will return to initial setup.",
                )
            },
            dismissButton = {
                TextButton(onClick = { showResetDialog = false }) { Text(text = "Cancel") }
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
                    Text(text = "Reset")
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
                        modifier = Modifier.width(272.dp).fillMaxHeight(),
                        verticalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Text(
                            text = "Settings",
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
                                SoftwareUpdatesCard(state, onCheckUpdates, onUpgradePackages)
                                LinuxEnvironmentCard(state) { showResetDialog = true }
                            }
                            SettingsSection.INPUT_SECURITY -> {
                                InputAndSecurityCard(state.dnsSummary, state.landlockAbi)
                                if (phantom.monitoringEnabled) {
                                    BackgroundProcessCard(
                                        summary = phantom.summary,
                                        onOpenDevOptions = openDevOptions,
                                    )
                                }
                            }
                            SettingsSection.STORAGE_APPEARANCE -> {
                                AppearanceCard(
                                    dynamicColorEnabled = state.dynamicColorEnabled,
                                    upscaleEnabled = state.upscaleEnabled,
                                    onToggleDynamicColor = onToggleDynamicColor,
                                    onToggleUpscale = onToggleUpscale,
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
                            text = "Settings",
                            style = MaterialTheme.typography.headlineSmall,
                            color = MaterialTheme.colorScheme.onBackground,
                        )
                    }
                    item(key = "updates") {
                        SoftwareUpdatesCard(state, onCheckUpdates, onUpgradePackages)
                    }
                    item(key = "env") {
                        LinuxEnvironmentCard(state) { showResetDialog = true }
                    }
                    item(key = "appearance") {
                        AppearanceCard(
                            dynamicColorEnabled = state.dynamicColorEnabled,
                            upscaleEnabled = state.upscaleEnabled,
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
                                summary = phantom.summary,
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
                    text = section.title,
                    style = MaterialTheme.typography.titleSmall,
                    color = titleColor,
                )
                Text(
                    text = section.subtitle,
                    style = MaterialTheme.typography.bodySmall,
                    color = subtitleColor,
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
) {
    val updateCount = state.updateInfo?.upgradableCount ?: 0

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
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Text(
                    text = "SOFTWARE UPDATES",
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.primary,
                )
                state.updateInfo?.let { info ->
                    val hasUpdates = info.upgradableCount > 0
                    StatusPill(
                        label = formatUpdateCount(info.upgradableCount),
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
                text =
                    "Debian system packages update independently of Caracal app releases " +
                        "and do not interrupt your saved files.",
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
                    Text(text = if (state.isCheckingUpdates) "Checking\u2026" else "Check for Updates")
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
                    Text(text = "Install Updates")
                }
            }
        }
    }
}

@Composable
private fun LinuxEnvironmentCard(
    state: SettingsUiState,
    onRequestReset: () -> Unit,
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
                text = "LINUX ENVIRONMENT",
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.primary,
            )
            KeyValueRow(label = "Operating System", value = "Debian ${state.debianVersion}")
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            KeyValueRow(label = "Desktop Environment", value = "KDE Plasma 6")
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            KeyValueRow(
                label = "Account",
                value = "${SubsystemMigrator.DEFAULT_USER} (Standard User)",
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            KeyValueRow(label = "Architecture", value = state.hostArch.displayLabel)
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            KeyValueRow(
                label = "Display Service",
                value = if (state.compositorReady) "Ready" else "Unavailable",
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            KeyValueRow(label = "Environment Schema", value = "Version ${state.schemaVersion}")

            OutlinedButton(
                onClick = onRequestReset,
                enabled = !state.isBusy,
                shape = CircleShape,
                colors =
                    ButtonDefaults.outlinedButtonColors(
                        contentColor = MaterialTheme.colorScheme.error,
                    ),
                modifier = Modifier.padding(top = 4.dp),
            ) {
                Icon(
                    imageVector = Icons.Rounded.Restore,
                    contentDescription = null,
                    modifier = Modifier.size(18.dp),
                )
                Spacer(modifier = Modifier.width(6.dp))
                Text(text = "Reset Environment")
            }
        }
    }
}

@Composable
private fun AppearanceCard(
    dynamicColorEnabled: Boolean,
    upscaleEnabled: Boolean,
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
                text = "APPEARANCE",
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.primary,
            )
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = "Match wallpaper colors",
                        style = MaterialTheme.typography.bodyLarge,
                        color = MaterialTheme.colorScheme.onSurface,
                    )
                    Text(
                        text = "Use Android dynamic color instead of Caracal's default theme.",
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
                        text = "On-device AI window upscaling",
                        style = MaterialTheme.typography.bodyLarge,
                        color = MaterialTheme.colorScheme.onSurface,
                    )
                    Text(
                        text =
                            "Use LiteRT (QuickSRNet) to upscale Linux windows to native display sharpness.",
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
    val isolationText = if (landlockAbi > 0) "Kernel Landlock (ABI $landlockAbi)" else "Standard sandbox"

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
                text = "INPUT & SECURITY",
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.primary,
            )
            KeyValueRow(
                label = "Keyboard",
                value = "Hardware keyboard & IME",
                icon = Icons.Rounded.Keyboard,
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            KeyValueRow(
                label = "Pointer & Scroll",
                value = "Buttons, hover & wheel",
                icon = Icons.Rounded.Mouse,
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            KeyValueRow(
                label = "Network DNS",
                value = dnsSummary,
                icon = Icons.Rounded.Dns,
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            KeyValueRow(
                label = "Workspace Isolation",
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
                    text = "FILES & PACKAGES",
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.primary,
                )
            }
            Text(
                text =
                    "Your Linux home directory is available in the Android Files app as " +
                        "\"Caracal Files\". Opening a .deb package from any file manager installs " +
                        "it directly into Caracal.",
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
                text = "ABOUT & LEGAL",
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.primary,
            )
            KeyValueRow(label = "Caracal Version", value = appVersionName)
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            ActionLinkRow(
                title = "Caracal License",
                subtitle = "Apache License 2.0",
                icon = Icons.Rounded.Gavel,
                onClick = { onOpenLicenses(LicenseRepository.CARACAL_ID) },
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            ActionLinkRow(
                title = "Open-Source Licenses",
                subtitle = "Third-party libraries, runtime crates, and Linux notices",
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
                imageVector = Icons.Rounded.ChevronRight,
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
                    text = "DEVELOPER TOOLS",
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.primary,
                )
            }
            Text(
                text =
                    "Run runtime verification checks, inspect graphics and host bridges, " +
                        "or open a guest shell session.",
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
                Text(text = "Diagnostics & Shell")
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
    Row(
        modifier = Modifier.fillMaxWidth(),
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
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.weight(1f),
        )
        Text(
            text = value,
            style = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.SemiBold),
            color = MaterialTheme.colorScheme.onSurface,
        )
    }
}
