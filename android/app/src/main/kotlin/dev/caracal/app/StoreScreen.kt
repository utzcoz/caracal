package dev.caracal.app

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.ExpandLess
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.VerifiedUser
import androidx.compose.material3.AssistChip
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp

private const val CATEGORY_ALL = "All"
private const val CATEGORY_INSTALLED = "Installed"
private val STORE_CATEGORIES =
    listOf(
        CATEGORY_ALL,
        CATEGORY_INSTALLED,
        "Development",
        "Network",
        "Office",
        "Graphics",
        "AudioVideo",
        "System",
    )

@Composable
internal fun StoreScreen(
    hostArch: HostArchitecture,
    compatibleApps: List<CatalogManager.CatalogApp>,
    hiddenCount: Int,
    installedPackages: Set<String>,
    busyMessage: String?,
    logLines: List<String>,
    onInstall: (CatalogManager.CatalogApp) -> Unit,
    onUninstall: (CatalogManager.CatalogApp) -> Unit,
    onLaunch: (CatalogManager.CatalogApp) -> Unit,
    onPin: (CatalogManager.CatalogApp) -> Unit,
    modifier: Modifier = Modifier,
) {
    var searchQuery by remember { mutableStateOf("") }
    var selectedCategory by remember { mutableStateOf(CATEGORY_ALL) }
    var showLog by remember { mutableStateOf(false) }

    val filteredApps =
        remember(compatibleApps, installedPackages, hostArch, selectedCategory, searchQuery) {
            filterCatalogApps(compatibleApps, installedPackages, hostArch, selectedCategory, searchQuery)
        }
    val isBusy = busyMessage != null

    LazyColumn(
        modifier = modifier.fillMaxSize(),
        contentPadding = PaddingValues(horizontal = 20.dp, vertical = 20.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        item(key = "header") {
            StoreHeader(
                hostArchLabel = hostArch.displayLabel,
                compatibleCount = compatibleApps.size,
                hiddenCount = hiddenCount,
            )
        }

        item(key = "busy") {
            AnimatedVisibility(visible = busyMessage != null) {
                busyMessage?.let { msg -> ActiveOperationCard(message = msg) }
            }
        }

        item(key = "search") {
            OutlinedTextField(
                value = searchQuery,
                onValueChange = { searchQuery = it },
                modifier = Modifier.fillMaxWidth(),
                singleLine = true,
                shape = CircleShape,
                placeholder = { Text(text = "Search compatible Linux apps...") },
                leadingIcon = {
                    Icon(imageVector = Icons.Rounded.Search, contentDescription = null)
                },
                trailingIcon = {
                    if (searchQuery.isNotEmpty()) {
                        IconButton(onClick = { searchQuery = "" }) {
                            Icon(imageVector = Icons.Rounded.Close, contentDescription = "Clear search")
                        }
                    }
                },
            )
        }

        item(key = "categories") {
            LazyRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                items(items = STORE_CATEGORIES, key = { it }) { category ->
                    FilterChip(
                        selected = category == selectedCategory,
                        onClick = { selectedCategory = category },
                        label = { Text(text = category) },
                        shape = CircleShape,
                    )
                }
            }
        }

        item(key = "meta") {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = "${filteredApps.size} app(s) shown",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.weight(1f),
                )
                AssistChip(
                    onClick = { showLog = !showLog },
                    label = { Text(text = if (showLog) "Hide Log" else "Details") },
                    trailingIcon = {
                        Icon(
                            imageVector = if (showLog) Icons.Rounded.ExpandLess else Icons.Rounded.ExpandMore,
                            contentDescription = null,
                            modifier = Modifier.size(18.dp),
                        )
                    },
                    shape = CircleShape,
                )
            }
        }

        item(key = "log-panel") {
            AnimatedVisibility(visible = showLog) {
                StoreLogPanel(logLines = logLines)
            }
        }

        if (filteredApps.isEmpty()) {
            item(key = "empty") {
                Surface(
                    modifier = Modifier.fillMaxWidth(),
                    shape = RoundedCornerShape(24.dp),
                    color = MaterialTheme.colorScheme.surfaceContainer,
                ) {
                    Text(
                        text = "No matching ${hostArch.catalogArch} apps found.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(24.dp),
                    )
                }
            }
        } else {
            items(items = filteredApps, key = { it.id }) { app ->
                val installed = AppStoreManager.isInstalled(app, installedPackages, hostArch)
                CatalogAppCard(
                    app = app,
                    hostArch = hostArch,
                    installed = installed,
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
private fun StoreHeader(
    hostArchLabel: String,
    compatibleCount: Int,
    hiddenCount: Int,
) {
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Surface(
                shape = RoundedCornerShape(16.dp),
                color = MaterialTheme.colorScheme.surfaceContainerHigh,
            ) {
                CaracalBrandIcon(modifier = Modifier.padding(6.dp).size(40.dp))
            }
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    text = "Caracal App Store",
                    style = MaterialTheme.typography.headlineSmall,
                    color = MaterialTheme.colorScheme.onBackground,
                )
                Text(
                    text = "$compatibleCount compatible · $hiddenCount other-arch hidden",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            StatusPill(
                label = "Host: $hostArchLabel",
                containerColor = MaterialTheme.colorScheme.surfaceContainerHighest,
                contentColor = MaterialTheme.colorScheme.onSurface,
            )
            StatusPill(
                label = "Ed25519 Verified",
                icon = Icons.Rounded.VerifiedUser,
                containerColor = MaterialTheme.colorScheme.tertiaryContainer,
                contentColor = MaterialTheme.colorScheme.onTertiaryContainer,
            )
        }
    }
}

@Composable
private fun StoreLogPanel(logLines: List<String>) {
    Surface(
        modifier = Modifier.fillMaxWidth().heightIn(min = 110.dp, max = 220.dp),
        shape = RoundedCornerShape(16.dp),
        color = MaterialTheme.colorScheme.surfaceContainerLowest,
    ) {
        SelectionContainer {
            Text(
                text =
                    if (logLines.isEmpty()) {
                        "Live APT output appears here during installs and updates."
                    } else {
                        logLines.joinToString("\n")
                    },
                style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.verticalScroll(rememberScrollState()).padding(14.dp),
            )
        }
    }
}

private fun filterCatalogApps(
    apps: List<CatalogManager.CatalogApp>,
    installedPackages: Set<String>,
    hostArch: HostArchitecture,
    selectedCategory: String,
    searchQuery: String,
): List<CatalogManager.CatalogApp> {
    val needle = searchQuery.trim().lowercase()
    return apps.filter { app ->
        val categoryMatches =
            when (selectedCategory) {
                CATEGORY_ALL -> true
                CATEGORY_INSTALLED -> AppStoreManager.isInstalled(app, installedPackages, hostArch)
                else -> app.categories.any { it.equals(selectedCategory, ignoreCase = true) }
            }
        val queryMatches =
            needle.isEmpty() ||
                app.name.lowercase().contains(needle) ||
                app.summary.lowercase().contains(needle) ||
                app.packages.any { it.lowercase().contains(needle) }
        categoryMatches && queryMatches
    }
}
