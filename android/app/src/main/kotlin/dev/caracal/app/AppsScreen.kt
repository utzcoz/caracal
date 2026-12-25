package dev.caracal.app

import androidx.compose.animation.AnimatedVisibility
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
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.PushPin
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Storefront
import androidx.compose.material3.Button
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.ElevatedCard
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearWavyProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.caracal.backend.tracebox.SubsystemMigrator

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun AppsScreen(
    hostArch: HostArchitecture,
    debianVersion: String,
    compatibleApps: List<CatalogManager.CatalogApp>,
    installedPackages: Set<String>,
    busyMessage: String?,
    onRefresh: () -> Unit,
    onOpenStore: () -> Unit,
    onInstall: (CatalogManager.CatalogApp) -> Unit,
    onUninstall: (CatalogManager.CatalogApp) -> Unit,
    onLaunch: (CatalogManager.CatalogApp) -> Unit,
    onPin: (CatalogManager.CatalogApp) -> Unit,
    modifier: Modifier = Modifier,
) {
    val installedApps = compatibleApps.filter { AppStoreManager.isInstalled(it, installedPackages, hostArch) }
    val starterApps = selectStarterApps(compatibleApps)
    val isBusy = busyMessage != null

    LazyColumn(
        modifier = modifier.fillMaxSize(),
        contentPadding = PaddingValues(horizontal = 20.dp, vertical = 20.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        item(key = "header") {
            AppsHeader(
                debianVersion = debianVersion,
                catalogArch = hostArch.catalogArch,
                onRefresh = onRefresh,
            )
        }

        item(key = "busy") {
            AnimatedVisibility(visible = busyMessage != null) {
                busyMessage?.let { msg -> ActiveOperationCard(message = msg) }
            }
        }

        if (installedApps.isEmpty()) {
            item(key = "empty") {
                EmptyDesktopCard(onOpenStore = onOpenStore)
            }
            if (starterApps.isNotEmpty()) {
                item(key = "starters-title") {
                    SectionHeader(title = "Starter Apps", count = starterApps.size)
                }
                items(items = starterApps, key = { "starter-${it.id}" }) { app ->
                    CatalogAppCard(
                        app = app,
                        hostArch = hostArch,
                        installed = false,
                        busy = isBusy,
                        onInstall = onInstall,
                        onUninstall = onUninstall,
                        onLaunch = onLaunch,
                        onPin = onPin,
                    )
                }
            }
        } else {
            item(key = "installed-title") {
                SectionHeader(title = "Installed Apps", count = installedApps.size)
            }
            items(items = installedApps, key = { "installed-${it.id}" }) { app ->
                CatalogAppCard(
                    app = app,
                    hostArch = hostArch,
                    installed = true,
                    busy = isBusy,
                    onInstall = onInstall,
                    onUninstall = onUninstall,
                    onLaunch = onLaunch,
                    onPin = onPin,
                )
            }
        }
    }
}

@Composable
private fun AppsHeader(
    debianVersion: String,
    catalogArch: String,
    onRefresh: () -> Unit,
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Surface(
            shape = RoundedCornerShape(16.dp),
            color = MaterialTheme.colorScheme.surfaceContainerHigh,
        ) {
            CaracalBrandIcon(modifier = Modifier.padding(6.dp).size(40.dp))
        }
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Text(
                text = "Caracal",
                style = MaterialTheme.typography.headlineSmall,
                color = MaterialTheme.colorScheme.onBackground,
            )
            StatusPill(
                label = "Debian $debianVersion · ${SubsystemMigrator.DEFAULT_USER}@$catalogArch",
                containerColor = MaterialTheme.colorScheme.tertiaryContainer,
                contentColor = MaterialTheme.colorScheme.onTertiaryContainer,
            )
        }
        FilledTonalIconButton(onClick = onRefresh) {
            Icon(
                imageVector = Icons.Rounded.Refresh,
                contentDescription = "Refresh apps",
            )
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun ActiveOperationCard(
    message: String,
    modifier: Modifier = Modifier,
) {
    Surface(
        modifier = modifier.fillMaxWidth(),
        shape = RoundedCornerShape(20.dp),
        color = MaterialTheme.colorScheme.primaryContainer,
    ) {
        Column(
            modifier = Modifier.padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Text(
                text = message,
                style = MaterialTheme.typography.titleSmall,
                color = MaterialTheme.colorScheme.onPrimaryContainer,
            )
            LinearWavyProgressIndicator(
                modifier = Modifier.fillMaxWidth(),
                color = MaterialTheme.colorScheme.primary,
                trackColor = MaterialTheme.colorScheme.surfaceContainerHighest,
            )
        }
    }
}

@Composable
private fun EmptyDesktopCard(onOpenStore: () -> Unit) {
    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(28.dp),
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        tonalElevation = 2.dp,
    ) {
        Column(
            modifier = Modifier.padding(24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = "Your Linux desktop is ready",
                style = MaterialTheme.typography.titleLarge,
                color = MaterialTheme.colorScheme.onSurface,
            )
            Text(
                text = "Install a starter app below or browse the App Store to add desktop apps.",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Button(
                onClick = onOpenStore,
                shape = CircleShape,
            ) {
                Icon(
                    imageVector = Icons.Rounded.Storefront,
                    contentDescription = null,
                    modifier = Modifier.size(18.dp),
                )
                Spacer(modifier = Modifier.width(8.dp))
                Text(text = "Browse App Store")
            }
        }
    }
}

@Composable
internal fun SectionHeader(
    title: String,
    count: Int? = null,
    modifier: Modifier = Modifier,
) {
    Row(
        modifier = modifier.fillMaxWidth().padding(top = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            text = title.uppercase(),
            style = MaterialTheme.typography.labelMedium,
            color = MaterialTheme.colorScheme.primary,
        )
        if (count != null) {
            StatusPill(
                label = count.toString(),
                containerColor = MaterialTheme.colorScheme.surfaceContainerHighest,
                contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
internal fun CatalogAppCard(
    app: CatalogManager.CatalogApp,
    hostArch: HostArchitecture,
    installed: Boolean,
    busy: Boolean,
    onInstall: (CatalogManager.CatalogApp) -> Unit,
    onUninstall: (CatalogManager.CatalogApp) -> Unit,
    onLaunch: (CatalogManager.CatalogApp) -> Unit,
    onPin: (CatalogManager.CatalogApp) -> Unit,
    modifier: Modifier = Modifier,
) {
    val spec = app.resolveFor(hostArch)
    val sourceLine =
        if (spec.debUrl != null) {
            "deb (${hostArch.catalogArch}): ${spec.packages.joinToString(", ")}"
        } else {
            "apt (${hostArch.debianArch}): ${spec.packages.joinToString(", ")}"
        }

    ElevatedCard(
        modifier = modifier.fillMaxWidth(),
        shape = RoundedCornerShape(24.dp),
        colors =
            CardDefaults.elevatedCardColors(
                containerColor = MaterialTheme.colorScheme.surfaceContainer,
            ),
    ) {
        Column(
            modifier = Modifier.padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text(
                    text = app.name,
                    style = MaterialTheme.typography.titleMedium,
                    color = MaterialTheme.colorScheme.onSurface,
                    modifier = Modifier.weight(1f),
                )
                StatusPill(
                    label = hostArch.catalogArch,
                    containerColor = MaterialTheme.colorScheme.surfaceContainerHighest,
                    contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                if (installed) {
                    StatusPill(
                        label = "Installed",
                        icon = Icons.Rounded.CheckCircle,
                        containerColor = MaterialTheme.colorScheme.tertiaryContainer,
                        contentColor = MaterialTheme.colorScheme.onTertiaryContainer,
                    )
                }
            }

            Text(
                text = app.summary,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )

            Text(
                text = "${app.categories.joinToString(" · ")}  •  $sourceLine",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )

            FlowRow(
                modifier = Modifier.padding(top = 4.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (installed) {
                    Button(
                        onClick = { onLaunch(app) },
                        enabled = !busy,
                        shape = CircleShape,
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.PlayArrow,
                            contentDescription = null,
                            modifier = Modifier.size(18.dp),
                        )
                        Spacer(modifier = Modifier.width(6.dp))
                        Text(text = "Launch")
                    }
                    FilledTonalButton(
                        onClick = { onPin(app) },
                        enabled = !busy,
                        shape = CircleShape,
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.PushPin,
                            contentDescription = null,
                            modifier = Modifier.size(16.dp),
                        )
                        Spacer(modifier = Modifier.width(6.dp))
                        Text(text = "Pin")
                    }
                    OutlinedButton(
                        onClick = { onUninstall(app) },
                        enabled = !busy,
                        shape = CircleShape,
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Delete,
                            contentDescription = null,
                            modifier = Modifier.size(16.dp),
                        )
                        Spacer(modifier = Modifier.width(6.dp))
                        Text(text = "Uninstall")
                    }
                } else {
                    Button(
                        onClick = { onInstall(app) },
                        enabled = !busy,
                        shape = CircleShape,
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Download,
                            contentDescription = null,
                            modifier = Modifier.size(18.dp),
                        )
                        Spacer(modifier = Modifier.width(6.dp))
                        Text(text = "Install")
                    }
                }
            }
        }
    }
}
