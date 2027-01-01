package dev.caracal.app

import android.content.Context
import androidx.compose.animation.AnimatedVisibility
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
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.ExpandLess
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.PushPin
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.VerifiedUser
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.AssistChip
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearWavyProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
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
        "Science",
        "Education",
        "Game",
        "Utility",
        "System",
    )

@Composable
internal fun StoreScreen(
    adaptiveState: CaracalAdaptiveState,
    hostArch: HostArchitecture,
    compatibleApps: List<CatalogManager.CatalogApp>,
    hiddenCount: Int,
    installedPackages: Set<String>,
    activeOperation: ActiveAppOperation?,
    logLines: List<String>,
    actions: AppActionCallbacks,
    modifier: Modifier = Modifier,
) {
    var searchQuery by remember { mutableStateOf("") }
    var selectedCategory by remember { mutableStateOf(CATEGORY_ALL) }
    var showLog by remember { mutableStateOf(false) }
    var selectedAppId by remember { mutableStateOf<String?>(null) }
    var dialogApp by remember { mutableStateOf<CatalogManager.CatalogApp?>(null) }
    var pendingUninstall by remember { mutableStateOf<CatalogManager.CatalogApp?>(null) }
    var pendingExternalInstall by remember { mutableStateOf<Pair<CatalogManager.CatalogApp, String>?>(null) }

    val context = LocalContext.current
    val filteredApps =
        remember(compatibleApps, installedPackages, hostArch, selectedCategory, searchQuery, context) {
            filterCatalogApps(
                context,
                compatibleApps,
                installedPackages,
                hostArch,
                selectedCategory,
                searchQuery,
            )
        }
    val isBusy = activeOperation != null
    val useTwoPane = adaptiveState.widthClass == AdaptiveWidthClass.EXPANDED
    val activeApp =
        remember(filteredApps, selectedAppId, activeOperation?.appId, useTwoPane) {
            if (useTwoPane) {
                filteredApps.firstOrNull { it.id == selectedAppId }
                    ?: filteredApps.firstOrNull { it.id == activeOperation?.appId }
                    ?: filteredApps.firstOrNull()
            } else {
                null
            }
        }

    val wrappedActions =
        AppActionCallbacks(
            onInstall = { app ->
                selectedAppId = app.id
                val spec = if (app.supports(hostArch)) app.resolveFor(hostArch) else null
                when {
                    spec?.archiveUrl != null ->
                        pendingExternalInstall = app to DebUrlResolver.extractVendorHost(spec.archiveUrl)
                    spec?.debUrl != null ->
                        pendingExternalInstall = app to DebUrlResolver.extractVendorHost(spec.debUrl)
                    spec?.npmPackage != null -> pendingExternalInstall = app to "registry.npmjs.org"
                    else -> actions.onInstall(app)
                }
            },
            onUninstall = { app ->
                selectedAppId = app.id
                pendingUninstall = app
            },
            onLaunch = { app ->
                selectedAppId = app.id
                actions.onLaunch(app)
            },
            onPin = actions.onPin,
        )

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

    pendingExternalInstall?.let { (app, vendorHost) ->
        ExternalDebInstallConfirmationDialog(
            app = app,
            vendorHost = vendorHost,
            hasPinnedSha256 = !app.resolveFor(hostArch).debSha256.isNullOrBlank(),
            onDismiss = { pendingExternalInstall = null },
            onConfirm = {
                pendingExternalInstall = null
                actions.onInstall(app)
            },
        )
    }

    if (!useTwoPane) {
        dialogApp?.let { app ->
            StoreAppDetailDialog(
                app = app,
                hostArch = hostArch,
                installed = AppStoreManager.isInstalled(app, installedPackages, hostArch),
                busy = isBusy,
                onDismiss = { dialogApp = null },
                actions = wrappedActions,
                onRequestUninstall = {
                    dialogApp = null
                    pendingUninstall = it
                },
            )
        }
    }

    Column(
        modifier = modifier.fillMaxSize(),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        AnimatedVisibility(visible = activeOperation != null) {
            activeOperation?.let { op ->
                ActiveOperationCard(
                    message = op.message,
                    detail = op.detail,
                    actionLabel =
                        stringResource(
                            if (showLog) R.string.store_log_hide else R.string.store_log_short,
                        ),
                    onAction = { showLog = !showLog },
                    modifier =
                        Modifier.widthIn(max = if (useTwoPane) 1280.dp else 1000.dp)
                            .padding(start = 20.dp, end = 20.dp, top = 16.dp),
                )
            }
        }
        Box(modifier = Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.TopCenter) {
            if (useTwoPane) {
                Row(
                    modifier = Modifier.fillMaxSize().widthIn(max = 1280.dp).padding(20.dp),
                    horizontalArrangement = Arrangement.spacedBy(20.dp),
                ) {
                    LazyColumn(
                        modifier = Modifier.weight(0.56f).fillMaxHeight(),
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                        contentPadding = PaddingValues(bottom = 16.dp),
                    ) {
                        item(key = "header") {
                            StoreHeader(
                                hostArch = hostArch,
                                compatibleCount = compatibleApps.size,
                                hiddenCount = hiddenCount,
                            )
                        }
                        item(key = "search") {
                            StoreSearchField(query = searchQuery, onQueryChange = { searchQuery = it })
                        }
                        item(key = "categories") {
                            StoreCategoryStrip(
                                selectedCategory = selectedCategory,
                                onSelectCategory = { selectedCategory = it },
                            )
                        }
                        item(key = "meta") {
                            StoreResultMetaRow(
                                count = filteredApps.size,
                                showLog = showLog,
                                onToggleLog = { showLog = !showLog },
                            )
                        }
                        if (filteredApps.isEmpty()) {
                            item(key = "empty") { StoreEmptyCard() }
                        } else {
                            items(items = filteredApps, key = { it.id }) { app ->
                                val installed = AppStoreManager.isInstalled(app, installedPackages, hostArch)
                                CatalogAppCard(
                                    app = app,
                                    hostArch = hostArch,
                                    installed = installed,
                                    busy = isBusy,
                                    activeOperation = activeOperation,
                                    selected = activeApp?.id == app.id,
                                    onSelect = { selectedAppId = app.id },
                                    onInstall = wrappedActions.onInstall,
                                    onUninstall = wrappedActions.onUninstall,
                                    onLaunch = wrappedActions.onLaunch,
                                    onPin = wrappedActions.onPin,
                                )
                            }
                        }
                    }

                    Column(
                        modifier = Modifier.weight(0.44f).fillMaxHeight(),
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        StoreAppDetailPane(
                            app = activeApp,
                            hostArch = hostArch,
                            installed =
                                activeApp != null &&
                                    AppStoreManager.isInstalled(activeApp, installedPackages, hostArch),
                            busy = isBusy,
                            activeOperation = activeOperation,
                            onInstall = wrappedActions.onInstall,
                            onUninstall = wrappedActions.onUninstall,
                            onLaunch = wrappedActions.onLaunch,
                            onPin = wrappedActions.onPin,
                            modifier = Modifier.fillMaxWidth().weight(1f),
                        )
                        AnimatedVisibility(visible = showLog) {
                            StoreLogPanel(logLines = logLines)
                        }
                    }
                }
            } else {
                val columns =
                    if (adaptiveState.widthClass == AdaptiveWidthClass.MEDIUM) {
                        GridCells.Adaptive(minSize = 300.dp)
                    } else {
                        GridCells.Fixed(1)
                    }
                LazyVerticalGrid(
                    columns = columns,
                    modifier = Modifier.fillMaxSize().widthIn(max = 1000.dp),
                    contentPadding = PaddingValues(horizontal = 20.dp, vertical = 20.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    item(key = "header", span = { GridItemSpan(maxLineSpan) }) {
                        StoreHeader(
                            hostArch = hostArch,
                            compatibleCount = compatibleApps.size,
                            hiddenCount = hiddenCount,
                        )
                    }
                    item(key = "search", span = { GridItemSpan(maxLineSpan) }) {
                        StoreSearchField(query = searchQuery, onQueryChange = { searchQuery = it })
                    }
                    item(key = "categories", span = { GridItemSpan(maxLineSpan) }) {
                        StoreCategoryStrip(
                            selectedCategory = selectedCategory,
                            onSelectCategory = { selectedCategory = it },
                        )
                    }
                    item(key = "meta", span = { GridItemSpan(maxLineSpan) }) {
                        StoreResultMetaRow(
                            count = filteredApps.size,
                            showLog = showLog,
                            onToggleLog = { showLog = !showLog },
                        )
                    }
                    item(key = "log-panel", span = { GridItemSpan(maxLineSpan) }) {
                        if (showLog) {
                            StoreLogPanel(logLines = logLines)
                        }
                    }
                    if (filteredApps.isEmpty()) {
                        item(key = "empty", span = { GridItemSpan(maxLineSpan) }) { StoreEmptyCard() }
                    } else {
                        items(items = filteredApps, key = { it.id }) { app ->
                            val installed = AppStoreManager.isInstalled(app, installedPackages, hostArch)
                            CatalogAppCard(
                                app = app,
                                hostArch = hostArch,
                                installed = installed,
                                busy = isBusy,
                                activeOperation = activeOperation,
                                onSelect = { dialogApp = app },
                                onInstall = wrappedActions.onInstall,
                                onUninstall = wrappedActions.onUninstall,
                                onLaunch = wrappedActions.onLaunch,
                                onPin = wrappedActions.onPin,
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun StoreHeader(
    hostArch: HostArchitecture,
    compatibleCount: Int,
    hiddenCount: Int,
) {
    val archLabel = formatArchBadge(hostArch)
    val subtitle =
        if (hiddenCount > 0) {
            pluralStringResource(
                R.plurals.store_subtitle_hidden,
                hiddenCount,
                localizedAppCount(compatibleCount),
                archLabel,
                hiddenCount,
            )
        } else {
            stringResource(R.string.store_subtitle, localizedAppCount(compatibleCount), archLabel)
        }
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
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = stringResource(R.string.store_title),
                    style = MaterialTheme.typography.headlineSmall,
                    color = MaterialTheme.colorScheme.onBackground,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = subtitle,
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
                label = hostArch.displayLabel,
                containerColor = MaterialTheme.colorScheme.surfaceContainerHighest,
                contentColor = MaterialTheme.colorScheme.onSurface,
            )
            StatusPill(
                label = stringResource(R.string.store_verified_catalog),
                icon = Icons.Rounded.VerifiedUser,
                containerColor = MaterialTheme.colorScheme.tertiaryContainer,
                contentColor = MaterialTheme.colorScheme.onTertiaryContainer,
            )
        }
    }
}

@Composable
private fun StoreSearchField(
    query: String,
    onQueryChange: (String) -> Unit,
) {
    OutlinedTextField(
        value = query,
        onValueChange = onQueryChange,
        modifier = Modifier.fillMaxWidth(),
        singleLine = true,
        shape = CircleShape,
        placeholder = {
            Text(
                text = stringResource(R.string.store_search_placeholder),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        },
        leadingIcon = { Icon(imageVector = Icons.Rounded.Search, contentDescription = null) },
        trailingIcon = {
            if (query.isNotEmpty()) {
                IconButton(onClick = { onQueryChange("") }) {
                    Icon(
                        imageVector = Icons.Rounded.Close,
                        contentDescription = stringResource(R.string.store_search_clear_cd),
                    )
                }
            }
        },
    )
}

@Composable
private fun StoreCategoryStrip(
    selectedCategory: String,
    onSelectCategory: (String) -> Unit,
) {
    LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        items(items = STORE_CATEGORIES, key = { it }) { rawCategory ->
            val label = localizedCategoryLabel(rawCategory)
            FilterChip(
                selected = rawCategory == selectedCategory,
                onClick = { onSelectCategory(rawCategory) },
                label = {
                    Text(
                        text = label,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                },
                shape = CircleShape,
            )
        }
    }
}

@Composable
private fun StoreResultMetaRow(
    count: Int,
    showLog: Boolean,
    onToggleLog: () -> Unit,
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            text = localizedAppCount(count),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        AssistChip(
            onClick = onToggleLog,
            label = {
                Text(
                    text =
                        stringResource(
                            if (showLog) R.string.store_log_hide else R.string.store_log_activity,
                        ),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            },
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

@Composable
private fun StoreEmptyCard() {
    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(24.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
    ) {
        Text(
            text = stringResource(R.string.store_empty),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(24.dp),
        )
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun StoreAppDetailPane(
    app: CatalogManager.CatalogApp?,
    hostArch: HostArchitecture,
    installed: Boolean,
    busy: Boolean,
    activeOperation: ActiveAppOperation?,
    onInstall: (CatalogManager.CatalogApp) -> Unit,
    onUninstall: (CatalogManager.CatalogApp) -> Unit,
    onLaunch: (CatalogManager.CatalogApp) -> Unit,
    onPin: (CatalogManager.CatalogApp) -> Unit,
    modifier: Modifier = Modifier,
) {
    if (app == null) {
        Surface(
            modifier = modifier,
            shape = RoundedCornerShape(28.dp),
            color = MaterialTheme.colorScheme.surfaceContainer,
        ) {
            Column(
                modifier = Modifier.padding(24.dp),
                verticalArrangement = Arrangement.Center,
            ) {
                Text(
                    text = stringResource(R.string.store_detail_empty),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        return
    }

    val spec = app.resolveFor(hostArch)
    val activeAppOp = activeOperation?.takeIf { it.appId == app.id }
    Surface(
        modifier = modifier,
        shape = RoundedCornerShape(28.dp),
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        tonalElevation = 2.dp,
    ) {
        Column(
            modifier = Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(24.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Column(
                modifier = Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text(
                    text = app.name,
                    style = MaterialTheme.typography.headlineSmall,
                    color = MaterialTheme.colorScheme.onSurface,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    if (installed) {
                        StatusPill(
                            label = stringResource(R.string.badge_installed),
                            icon = Icons.Rounded.CheckCircle,
                            containerColor = MaterialTheme.colorScheme.tertiaryContainer,
                            contentColor = MaterialTheme.colorScheme.onTertiaryContainer,
                        )
                    }
                    app.categories.forEach { rawCat ->
                        StatusPill(
                            label = localizedCategoryLabel(rawCat),
                            containerColor = MaterialTheme.colorScheme.secondaryContainer,
                            contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                        )
                    }
                }
            }

            Text(
                text = localizedAppSummary(app),
                style = MaterialTheme.typography.bodyLarge,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )

            if (activeAppOp != null) {
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    LinearWavyProgressIndicator(
                        modifier = Modifier.fillMaxWidth(),
                        color = MaterialTheme.colorScheme.primary,
                        trackColor = MaterialTheme.colorScheme.surfaceContainer,
                    )
                    Text(
                        text = activeAppOp.detail ?: activeAppOp.message,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.primary,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }

            Surface(
                modifier = Modifier.fillMaxWidth(),
                shape = RoundedCornerShape(20.dp),
                color = MaterialTheme.colorScheme.surfaceContainer,
            ) {
                Column(
                    modifier = Modifier.padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    ResponsiveKeyValueRow(
                        label = stringResource(R.string.store_detail_arch),
                        value = hostArch.displayLabel,
                        labelStyle = MaterialTheme.typography.bodySmall,
                    )
                    HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                    ResponsiveKeyValueRow(
                        label = stringResource(R.string.store_detail_source),
                        value = localizedPackageSourceLabel(spec),
                        labelStyle = MaterialTheme.typography.bodySmall,
                    )
                    HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                    ResponsiveKeyValueRow(
                        label = stringResource(R.string.store_detail_packages),
                        value = spec.packages.joinToString(", "),
                        labelStyle = MaterialTheme.typography.bodySmall,
                    )
                    HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                    ResponsiveKeyValueRow(
                        label = stringResource(R.string.store_detail_profile),
                        value = app.quirkProfile.ifEmpty { "wayland-native" },
                        labelStyle = MaterialTheme.typography.bodySmall,
                    )
                }
            }

            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (installed) {
                    Button(
                        onClick = { onLaunch(app) },
                        enabled = !busy,
                        shape = CircleShape,
                    ) {
                        if (activeAppOp != null) {
                            CircularProgressIndicator(
                                modifier = Modifier.size(16.dp),
                                strokeWidth = 2.dp,
                            )
                            Spacer(modifier = Modifier.width(6.dp))
                            Text(
                                text =
                                    activeAppOp.buttonLabel.ifBlank { stringResource(R.string.op_working) },
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        } else {
                            Icon(
                                imageVector = Icons.Rounded.PlayArrow,
                                contentDescription = null,
                                modifier = Modifier.size(18.dp),
                            )
                            Spacer(modifier = Modifier.width(6.dp))
                            Text(
                                text = stringResource(R.string.action_launch),
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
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
                        Text(
                            text = stringResource(R.string.action_add_to_home),
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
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
                        Text(
                            text = stringResource(R.string.action_uninstall),
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                } else {
                    Button(
                        onClick = { onInstall(app) },
                        enabled = !busy,
                        shape = CircleShape,
                    ) {
                        if (activeAppOp != null) {
                            CircularProgressIndicator(
                                modifier = Modifier.size(16.dp),
                                strokeWidth = 2.dp,
                            )
                            Spacer(modifier = Modifier.width(6.dp))
                            Text(
                                text =
                                    activeAppOp.buttonLabel.ifBlank { stringResource(R.string.op_working) },
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        } else {
                            Icon(
                                imageVector = Icons.Rounded.Download,
                                contentDescription = null,
                                modifier = Modifier.size(18.dp),
                            )
                            Spacer(modifier = Modifier.width(6.dp))
                            Text(
                                text = stringResource(R.string.action_install),
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun StoreAppDetailDialog(
    app: CatalogManager.CatalogApp,
    hostArch: HostArchitecture,
    installed: Boolean,
    busy: Boolean,
    onDismiss: () -> Unit,
    actions: AppActionCallbacks,
    onRequestUninstall: (CatalogManager.CatalogApp) -> Unit,
) {
    val spec = app.resolveFor(hostArch)
    AlertDialog(
        onDismissRequest = onDismiss,
        shape = RoundedCornerShape(28.dp),
        title = { Text(text = app.name) },
        text = {
            Column(
                modifier = Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Text(
                    text = localizedAppSummary(app),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                ResponsiveKeyValueRow(
                    label = stringResource(R.string.store_detail_arch),
                    value = hostArch.displayLabel,
                    labelStyle = MaterialTheme.typography.bodySmall,
                )
                ResponsiveKeyValueRow(
                    label = stringResource(R.string.store_detail_source),
                    value = localizedPackageSourceLabel(spec),
                    labelStyle = MaterialTheme.typography.bodySmall,
                )
                ResponsiveKeyValueRow(
                    label = stringResource(R.string.store_detail_packages),
                    value = spec.packages.joinToString(", "),
                    labelStyle = MaterialTheme.typography.bodySmall,
                )
                ResponsiveKeyValueRow(
                    label = stringResource(R.string.store_detail_profile),
                    value = app.quirkProfile.ifEmpty { "wayland-native" },
                    labelStyle = MaterialTheme.typography.bodySmall,
                )
            }
        },
        dismissButton = {
            if (installed) {
                TextButton(
                    onClick = { onRequestUninstall(app) },
                    enabled = !busy,
                ) {
                    Text(text = stringResource(R.string.action_uninstall))
                }
            } else {
                TextButton(onClick = onDismiss) { Text(text = stringResource(R.string.action_close)) }
            }
        },
        confirmButton = {
            Button(
                onClick = {
                    onDismiss()
                    if (installed) actions.onLaunch(app) else actions.onInstall(app)
                },
                enabled = !busy,
                shape = CircleShape,
            ) {
                Text(
                    text = stringResource(if (installed) R.string.action_launch else R.string.action_install),
                )
            }
        },
    )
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
                        stringResource(R.string.store_log_empty)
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
    context: Context,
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
                localizedAppSummary(context, app).lowercase().contains(needle) ||
                app.categories.any { localizedCategoryLabel(context, it).lowercase().contains(needle) } ||
                app.packages.any { it.lowercase().contains(needle) }
        categoryMatches && queryMatches
    }
}
