package dev.caracal.app

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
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
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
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
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp

@Composable
internal fun AppsScreen(
    adaptiveState: CaracalAdaptiveState,
    hostArch: HostArchitecture,
    debianVersion: String,
    compatibleApps: List<CatalogManager.CatalogApp>,
    installedPackages: Set<String>,
    busyMessage: String?,
    onRefresh: () -> Unit,
    onOpenStore: () -> Unit,
    actions: AppActionCallbacks,
    modifier: Modifier = Modifier,
) {
    val installedApps = compatibleApps.filter { AppStoreManager.isInstalled(it, installedPackages, hostArch) }
    val starterApps = selectStarterApps(compatibleApps)
    val isBusy = busyMessage != null
    var pendingUninstall by remember { mutableStateOf<CatalogManager.CatalogApp?>(null) }

    pendingUninstall?.let { app ->
        UninstallConfirmationDialog(
            app = app,
            onDismiss = { pendingUninstall = null },
            onConfirm = {
                pendingUninstall = null
                actions.onUninstall(app)
            },
        )
    }

    val columns =
        when (adaptiveState.widthClass) {
            AdaptiveWidthClass.COMPACT -> GridCells.Fixed(1)
            AdaptiveWidthClass.MEDIUM,
            AdaptiveWidthClass.EXPANDED -> GridCells.Adaptive(minSize = 300.dp)
        }
    val maxGridWidth = if (adaptiveState.widthClass == AdaptiveWidthClass.EXPANDED) 1200.dp else 1000.dp

    Box(modifier = modifier.fillMaxSize(), contentAlignment = Alignment.TopCenter) {
        LazyVerticalGrid(
            columns = columns,
            modifier = Modifier.fillMaxSize().widthIn(max = maxGridWidth),
            contentPadding = PaddingValues(horizontal = 20.dp, vertical = 20.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
            horizontalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            item(key = "header", span = { GridItemSpan(maxLineSpan) }) {
                AppsHeader(
                    debianVersion = debianVersion,
                    archBadge = formatArchBadge(hostArch),
                    onRefresh = onRefresh,
                )
            }

            item(key = "busy", span = { GridItemSpan(maxLineSpan) }) {
                AnimatedVisibility(visible = busyMessage != null) {
                    busyMessage?.let { msg -> ActiveOperationCard(message = msg) }
                }
            }

            if (installedApps.isEmpty()) {
                item(key = "empty", span = { GridItemSpan(maxLineSpan) }) {
                    EmptyDesktopCard(onOpenStore = onOpenStore)
                }
                if (starterApps.isNotEmpty()) {
                    item(key = "starters-title", span = { GridItemSpan(maxLineSpan) }) {
                        SectionHeader(title = "Recommended Apps", count = starterApps.size)
                    }
                    items(items = starterApps, key = { "starter-${it.id}" }) { app ->
                        CatalogAppCard(
                            app = app,
                            hostArch = hostArch,
                            installed = false,
                            busy = isBusy,
                            onInstall = actions.onInstall,
                            onUninstall = { pendingUninstall = it },
                            onLaunch = actions.onLaunch,
                            onPin = actions.onPin,
                        )
                    }
                }
            } else {
                item(key = "installed-title", span = { GridItemSpan(maxLineSpan) }) {
                    SectionHeader(title = "Installed Apps", count = installedApps.size)
                }
                items(items = installedApps, key = { "installed-${it.id}" }) { app ->
                    CatalogAppCard(
                        app = app,
                        hostArch = hostArch,
                        installed = true,
                        busy = isBusy,
                        onInstall = actions.onInstall,
                        onUninstall = { pendingUninstall = it },
                        onLaunch = actions.onLaunch,
                        onPin = actions.onPin,
                    )
                }
            }
        }
    }
}

@Composable
private fun AppsHeader(
    debianVersion: String,
    archBadge: String,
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
                text = "Apps",
                style = MaterialTheme.typography.headlineSmall,
                color = MaterialTheme.colorScheme.onBackground,
            )
            StatusPill(
                label = "Debian $debianVersion · $archBadge",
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
                text = "Your workspace is ready",
                style = MaterialTheme.typography.titleLarge,
                color = MaterialTheme.colorScheme.onSurface,
            )
            Text(
                text = "Install a recommended app below or browse the Store to add Linux desktop software.",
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
                Text(text = "Open Store")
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
    selected: Boolean = false,
    onSelect: (() -> Unit)? = null,
) {
    val spec = app.resolveFor(hostArch)
    val categoriesText = app.categories.joinToString(" · ") { formatCategoryLabel(it) }
    val sourceText = formatPackageSourceLabel(spec)
    val containerColor =
        if (selected) {
            MaterialTheme.colorScheme.surfaceContainerHighest
        } else {
            MaterialTheme.colorScheme.surfaceContainer
        }
    val border =
        if (selected) {
            BorderStroke(1.5.dp, MaterialTheme.colorScheme.primary)
        } else {
            null
        }

    val cardContent: @Composable () -> Unit = {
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
                    label = formatArchBadge(hostArch),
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
                text = "$categoriesText · $sourceText",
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

    if (onSelect != null) {
        Surface(
            onClick = onSelect,
            modifier = modifier.fillMaxWidth(),
            shape = RoundedCornerShape(24.dp),
            color = containerColor,
            border = border,
            tonalElevation = if (selected) 3.dp else 1.dp,
        ) {
            cardContent()
        }
    } else {
        ElevatedCard(
            modifier = modifier.fillMaxWidth(),
            shape = RoundedCornerShape(24.dp),
            colors = CardDefaults.elevatedCardColors(containerColor = containerColor),
        ) {
            cardContent()
        }
    }
}
