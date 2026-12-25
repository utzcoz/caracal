package dev.caracal.app

import android.content.ActivityNotFoundException
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.OpenInNew
import androidx.compose.material.icons.rounded.Dns
import androidx.compose.material.icons.rounded.FolderOpen
import androidx.compose.material.icons.rounded.Keyboard
import androidx.compose.material.icons.rounded.Mouse
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Restore
import androidx.compose.material.icons.rounded.Security
import androidx.compose.material.icons.rounded.SystemUpdateAlt
import androidx.compose.material.icons.rounded.Terminal
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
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

@Composable
internal fun SettingsScreen(
    state: SettingsUiState,
    onCheckUpdates: () -> Unit,
    onUpgradePackages: () -> Unit,
    onResetConfirmed: () -> Unit,
    onOpenDiagnostics: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val context = LocalContext.current
    val phantom = remember(context) { PhantomProcessDetector.check(context) }
    var showResetDialog by remember { mutableStateOf(false) }

    if (showResetDialog) {
        AlertDialog(
            onDismissRequest = { showResetDialog = false },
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
                        "This deletes the local Debian 13 rootfs and all installed Linux packages. " +
                            "You will return to first-run setup.",
                )
            },
            dismissButton = {
                TextButton(onClick = { showResetDialog = false }) {
                    Text(text = "Cancel")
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
                    Text(text = "Reset")
                }
            },
        )
    }

    LazyColumn(
        modifier = modifier.fillMaxSize(),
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

        item(key = "env") {
            EnvironmentAndUpdatesCard(
                state = state,
                onCheckUpdates = onCheckUpdates,
                onUpgradePackages = onUpgradePackages,
                onRequestReset = { showResetDialog = true },
            )
        }

        item(key = "input-security") {
            DesktopInputSecurityCard(
                dnsSummary = state.dnsSummary,
                landlockAbi = state.landlockAbi,
            )
        }

        if (phantom.monitoringEnabled) {
            item(key = "phantom") {
                PhantomWarningCard(
                    summary = phantom.summary,
                    onOpenDevOptions = {
                        try {
                            context.startActivity(PhantomProcessDetector.devOptionsIntent())
                        } catch (_: ActivityNotFoundException) {
                            Unit
                        } catch (_: SecurityException) {
                            Unit
                        }
                    },
                )
            }
        }

        item(key = "files") {
            FilesAndPackagesCard()
        }

        item(key = "advanced") {
            AdvancedDiagnosticsCard(onOpenDiagnostics = onOpenDiagnostics)
        }
    }
}

@Composable
private fun EnvironmentAndUpdatesCard(
    state: SettingsUiState,
    onCheckUpdates: () -> Unit,
    onUpgradePackages: () -> Unit,
    onRequestReset: () -> Unit,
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
                    text = "LINUX ENVIRONMENT & UPDATES",
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.primary,
                )
                state.updateInfo?.let { info ->
                    val hasUpdates = info.upgradableCount > 0
                    StatusPill(
                        label =
                            if (hasUpdates) {
                                "${info.upgradableCount} update(s)"
                            } else {
                                "Up to date"
                            },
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

            KeyValueRow(label = "Distribution", value = "Debian ${state.debianVersion} (trixie/slim)")
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            KeyValueRow(
                label = "User",
                value = "${SubsystemMigrator.DEFAULT_USER} · uid ${SubsystemMigrator.DEFAULT_UID}",
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            KeyValueRow(label = "Schema Version", value = "v${state.schemaVersion}")
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            KeyValueRow(label = "Architecture", value = state.hostArch.displayLabel)
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            KeyValueRow(label = "Runtime", value = "Tracebox · untrusted_app")
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            KeyValueRow(
                label = "Wayland Compositor",
                value = if (state.compositorReady) "Ready" else "Missing",
            )

            state.updateInfo?.let { info ->
                Text(
                    text = info.summary,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }

            FlowRow(
                modifier = Modifier.padding(top = 4.dp),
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
                    Text(text = if (state.isCheckingUpdates) "Checking..." else "Check Updates")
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
                    Text(text = "Upgrade Packages")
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
                    Text(text = "Reset")
                }
            }
        }
    }
}

@Composable
private fun DesktopInputSecurityCard(
    dnsSummary: String,
    landlockAbi: Int,
) {
    val landlockText = if (landlockAbi > 0) "ABI $landlockAbi" else "Unavailable"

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
                text = "DESKTOP, INPUT & SECURITY",
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.primary,
            )
            KeyValueRow(
                label = "Keyboard",
                value = "XKB US-QWERTY + IME",
                icon = Icons.Rounded.Keyboard,
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            KeyValueRow(
                label = "Mouse",
                value = "Buttons, Hover & Wheel",
                icon = Icons.Rounded.Mouse,
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            KeyValueRow(
                label = "Dynamic DNS",
                value = dnsSummary,
                icon = Icons.Rounded.Dns,
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            KeyValueRow(
                label = "Kernel Landlock",
                value = landlockText,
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
                    "${SubsystemMigrator.DEFAULT_HOME} is exposed in the Android Files app via " +
                        "DocumentsProvider. Tap any .deb package to install it directly into Caracal.",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
private fun AdvancedDiagnosticsCard(onOpenDiagnostics: () -> Unit) {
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
                    text = "ADVANCED",
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.primary,
                )
            }
            Text(
                text =
                    "Run showcase checks, GPU slot isolation tests, host bridge tests, " +
                        "or an interactive guest PTY shell.",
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
                Text(text = "Open Developer Diagnostics")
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
