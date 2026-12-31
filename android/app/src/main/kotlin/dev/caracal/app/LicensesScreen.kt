package dev.caracal.app

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowRight
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Link
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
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

@Composable
internal fun LicensesScreen(
    adaptiveState: CaracalAdaptiveState,
    initialEntryId: String?,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val context = LocalContext.current
    val allEntries = remember { LicenseRepository.allEntries() }
    var searchQuery by remember { mutableStateOf("") }
    var selectedCategory by remember { mutableStateOf(LicenseCategory.ALL) }
    var selectedId by remember(initialEntryId) { mutableStateOf(initialEntryId) }
    var compactDetailOpen by remember(initialEntryId) { mutableStateOf(initialEntryId != null) }

    val filtered =
        remember(allEntries, selectedCategory, searchQuery, context) {
            val needle = searchQuery.trim().lowercase()
            allEntries.filter { entry ->
                val categoryOk = selectedCategory == LicenseCategory.ALL || entry.category == selectedCategory
                val queryOk =
                    needle.isEmpty() ||
                        entry.name.lowercase().contains(needle) ||
                        entry.componentSummary.lowercase().contains(needle) ||
                        localizedLicenseSummary(context, entry).lowercase().contains(needle) ||
                        entry.spdxId.lowercase().contains(needle) ||
                        entry.copyright.lowercase().contains(needle)
                categoryOk && queryOk
            }
        }
    val useTwoPane = adaptiveState.widthClass != AdaptiveWidthClass.COMPACT
    val activeEntry =
        remember(filtered, selectedId, useTwoPane) {
            filtered.firstOrNull { it.id == selectedId } ?: if (useTwoPane) filtered.firstOrNull() else null
        }

    BackHandler(enabled = !useTwoPane && compactDetailOpen) {
        compactDetailOpen = false
    }

    Scaffold(
        modifier = modifier.fillMaxSize(),
        containerColor = MaterialTheme.colorScheme.background,
        contentWindowInsets = WindowInsets.safeDrawing,
    ) { innerPadding ->
        Column(
            modifier =
                Modifier.fillMaxSize()
                    .padding(innerPadding)
                    .consumeWindowInsets(innerPadding)
                    .padding(horizontal = 20.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            LicensesTopBar(
                title =
                    if (!useTwoPane && compactDetailOpen && activeEntry != null) {
                        activeEntry.name
                    } else {
                        stringResource(R.string.licenses_title)
                    },
                subtitle =
                    if (!useTwoPane && compactDetailOpen && activeEntry != null) {
                        activeEntry.spdxId
                    } else {
                        pluralStringResource(R.plurals.licenses_count, allEntries.size, allEntries.size)
                    },
                onBack = {
                    if (!useTwoPane && compactDetailOpen) {
                        compactDetailOpen = false
                    } else {
                        onBack()
                    }
                },
            )

            if (useTwoPane) {
                Row(
                    modifier =
                        Modifier.fillMaxSize().widthIn(max = 1240.dp).align(Alignment.CenterHorizontally),
                    horizontalArrangement = Arrangement.spacedBy(16.dp),
                ) {
                    LicenseListPane(
                        entries = filtered,
                        searchQuery = searchQuery,
                        onSearchChange = { searchQuery = it },
                        selectedCategory = selectedCategory,
                        onCategoryChange = { selectedCategory = it },
                        selectedId = activeEntry?.id,
                        onSelectEntry = { entry -> selectedId = entry.id },
                        showChevron = false,
                        modifier = Modifier.weight(0.42f).fillMaxHeight(),
                    )
                    LicenseDetailPane(
                        entry = activeEntry,
                        modifier = Modifier.weight(0.58f).fillMaxHeight(),
                    )
                }
            } else if (compactDetailOpen && activeEntry != null) {
                LicenseDetailPane(
                    entry = activeEntry,
                    modifier = Modifier.fillMaxSize(),
                )
            } else {
                LicenseListPane(
                    entries = filtered,
                    searchQuery = searchQuery,
                    onSearchChange = { searchQuery = it },
                    selectedCategory = selectedCategory,
                    onCategoryChange = { selectedCategory = it },
                    selectedId = null,
                    onSelectEntry = { entry ->
                        selectedId = entry.id
                        compactDetailOpen = true
                    },
                    showChevron = true,
                    modifier = Modifier.fillMaxSize(),
                )
            }
        }
    }
}

@Composable
private fun LicensesTopBar(
    title: String,
    subtitle: String,
    onBack: () -> Unit,
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        IconButton(onClick = onBack) {
            Icon(
                imageVector = Icons.AutoMirrored.Rounded.ArrowBack,
                contentDescription = stringResource(R.string.licenses_back_cd),
            )
        }
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = title,
                style = MaterialTheme.typography.titleLarge,
                color = MaterialTheme.colorScheme.onBackground,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                text = subtitle,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
private fun LicenseListPane(
    entries: List<LicenseEntry>,
    searchQuery: String,
    onSearchChange: (String) -> Unit,
    selectedCategory: LicenseCategory,
    onCategoryChange: (LicenseCategory) -> Unit,
    selectedId: String?,
    onSelectEntry: (LicenseEntry) -> Unit,
    showChevron: Boolean,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier = modifier,
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        OutlinedTextField(
            value = searchQuery,
            onValueChange = onSearchChange,
            modifier = Modifier.fillMaxWidth(),
            singleLine = true,
            shape = CircleShape,
            placeholder = {
                Text(
                    text = stringResource(R.string.licenses_search_placeholder),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            },
            leadingIcon = { Icon(imageVector = Icons.Rounded.Search, contentDescription = null) },
            trailingIcon = {
                if (searchQuery.isNotEmpty()) {
                    IconButton(onClick = { onSearchChange("") }) {
                        Icon(
                            imageVector = Icons.Rounded.Close,
                            contentDescription = stringResource(R.string.store_search_clear_cd),
                        )
                    }
                }
            },
        )

        LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            items(items = LicenseCategory.entries, key = { it.name }) { category ->
                FilterChip(
                    selected = category == selectedCategory,
                    onClick = { onCategoryChange(category) },
                    label = {
                        Text(
                            text = localizedLicenseCategoryLabel(category),
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    },
                    shape = CircleShape,
                )
            }
        }

        if (entries.isEmpty()) {
            Surface(
                modifier = Modifier.fillMaxWidth(),
                shape = RoundedCornerShape(20.dp),
                color = MaterialTheme.colorScheme.surfaceContainer,
            ) {
                Text(
                    text = stringResource(R.string.licenses_empty),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(20.dp),
                )
            }
        } else {
            LazyColumn(
                modifier = Modifier.weight(1f),
                contentPadding = PaddingValues(bottom = 16.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                items(items = entries, key = { it.id }) { entry ->
                    LicenseEntryRow(
                        entry = entry,
                        selected = entry.id == selectedId,
                        showChevron = showChevron,
                        onClick = { onSelectEntry(entry) },
                    )
                }
            }
        }
    }
}

@Composable
private fun LicenseEntryRow(
    entry: LicenseEntry,
    selected: Boolean,
    showChevron: Boolean,
    onClick: () -> Unit,
) {
    val containerColor =
        if (selected) {
            MaterialTheme.colorScheme.primaryContainer
        } else {
            MaterialTheme.colorScheme.surfaceContainer
        }
    val border =
        if (selected) {
            BorderStroke(1.dp, MaterialTheme.colorScheme.primary)
        } else {
            null
        }
    val titleColor =
        if (selected) {
            MaterialTheme.colorScheme.onPrimaryContainer
        } else {
            MaterialTheme.colorScheme.onSurface
        }
    val bodyColor =
        if (selected) {
            MaterialTheme.colorScheme.onPrimaryContainer.copy(alpha = 0.85f)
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
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Text(
                    text = entry.name,
                    style = MaterialTheme.typography.titleSmall,
                    color = titleColor,
                )
                Text(
                    text = localizedLicenseSummary(entry),
                    style = MaterialTheme.typography.bodySmall,
                    color = bodyColor,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    StatusPill(
                        label = entry.spdxId,
                        containerColor = MaterialTheme.colorScheme.surfaceContainerHighest,
                        contentColor = MaterialTheme.colorScheme.onSurface,
                    )
                    StatusPill(
                        label = localizedLicenseCategoryLabel(entry.category),
                        containerColor = MaterialTheme.colorScheme.secondaryContainer,
                        contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                    )
                }
            }
            if (showChevron) {
                Icon(
                    imageVector = Icons.AutoMirrored.Rounded.KeyboardArrowRight,
                    contentDescription = null,
                    tint = bodyColor,
                )
            }
        }
    }
}

@Composable
private fun LicenseDetailPane(
    entry: LicenseEntry?,
    modifier: Modifier = Modifier,
) {
    val context = LocalContext.current
    if (entry == null) {
        Surface(
            modifier = modifier,
            shape = RoundedCornerShape(24.dp),
            color = MaterialTheme.colorScheme.surfaceContainer,
        ) {
            Column(
                modifier = Modifier.padding(24.dp),
                verticalArrangement = Arrangement.Center,
            ) {
                Text(
                    text = stringResource(R.string.licenses_detail_empty),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        return
    }

    val licenseText =
        remember(entry.licenseTextId, context) {
            LicenseRepository.loadLicenseText(context, entry.licenseTextId)
        }

    Surface(
        modifier = modifier,
        shape = RoundedCornerShape(24.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
    ) {
        BoxWithConstraints(modifier = Modifier.fillMaxSize()) {
            val scrollEntirePane = maxHeight < COMPACT_DETAIL_HEIGHT_DP.dp
            val columnModifier =
                if (scrollEntirePane) {
                    Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(20.dp)
                } else {
                    Modifier.fillMaxSize().padding(20.dp)
                }
            Column(
                modifier = columnModifier,
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                val textBoxModifier =
                    if (scrollEntirePane) {
                        Modifier.fillMaxWidth().heightIn(min = COMPACT_LICENSE_MIN_HEIGHT_DP.dp)
                    } else {
                        Modifier.fillMaxWidth().weight(1f)
                    }
                Text(
                    text = entry.name,
                    style = MaterialTheme.typography.headlineSmall,
                    color = MaterialTheme.colorScheme.onSurface,
                )
                Text(
                    text = localizedLicenseSummary(entry),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    StatusPill(
                        label = entry.spdxId,
                        containerColor = MaterialTheme.colorScheme.primaryContainer,
                        contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
                    )
                    StatusPill(
                        label = localizedLicenseCategoryLabel(entry.category),
                        containerColor = MaterialTheme.colorScheme.secondaryContainer,
                        contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                    )
                }
                Text(
                    text = stringResource(R.string.licenses_copyright, entry.copyright),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.Link,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.size(16.dp),
                    )
                    SelectionContainer {
                        Text(
                            text = entry.homepageUrl,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.primary,
                        )
                    }
                }
                HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                Surface(
                    modifier = textBoxModifier,
                    shape = RoundedCornerShape(16.dp),
                    color = MaterialTheme.colorScheme.surfaceContainerLowest,
                ) {
                    SelectionContainer {
                        Text(
                            text = licenseText,
                            style =
                                MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier =
                                if (scrollEntirePane) {
                                    Modifier.padding(16.dp)
                                } else {
                                    Modifier.verticalScroll(rememberScrollState()).padding(16.dp)
                                },
                        )
                    }
                }
            }
        }
    }
}

private const val COMPACT_DETAIL_HEIGHT_DP = 460
private const val COMPACT_LICENSE_MIN_HEIGHT_DP = 220
