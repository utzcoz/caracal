package dev.caracal.app

import android.content.Context
import androidx.annotation.StringRes
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.Public
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Save
import androidx.compose.material.icons.rounded.Speed
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.caracal.backend.tracebox.DebianMirrorConfig
import dev.caracal.backend.tracebox.DebianMirrorPreset
import dev.caracal.backend.tracebox.DebianMirrorSelection

@StringRes
internal fun mirrorPresetLabelRes(preset: DebianMirrorPreset): Int =
    when (preset) {
        DebianMirrorPreset.OFFICIAL -> R.string.mirror_preset_official
        DebianMirrorPreset.TUNA -> R.string.mirror_preset_tuna
        DebianMirrorPreset.USTC -> R.string.mirror_preset_ustc
        DebianMirrorPreset.ALIYUN -> R.string.mirror_preset_aliyun
        DebianMirrorPreset.BFSU -> R.string.mirror_preset_bfsu
        DebianMirrorPreset.TENCENT -> R.string.mirror_preset_tencent
        DebianMirrorPreset.NJU -> R.string.mirror_preset_nju
        DebianMirrorPreset.CUSTOM -> R.string.mirror_preset_custom
    }

@StringRes
private fun mirrorPresetDescRes(preset: DebianMirrorPreset): Int =
    when (preset) {
        DebianMirrorPreset.OFFICIAL -> R.string.mirror_desc_official
        DebianMirrorPreset.TUNA -> R.string.mirror_desc_tuna
        DebianMirrorPreset.USTC -> R.string.mirror_desc_ustc
        DebianMirrorPreset.ALIYUN -> R.string.mirror_desc_aliyun
        DebianMirrorPreset.BFSU -> R.string.mirror_desc_bfsu
        DebianMirrorPreset.TENCENT -> R.string.mirror_desc_tencent
        DebianMirrorPreset.NJU -> R.string.mirror_desc_nju
        DebianMirrorPreset.CUSTOM -> R.string.mirror_desc_custom
    }

internal fun mirrorPresetLabel(context: Context, preset: DebianMirrorPreset): String =
    context.getString(mirrorPresetLabelRes(preset))

internal fun isMirrorSelectionValid(selection: DebianMirrorSelection): Boolean {
    if (selection.preset != DebianMirrorPreset.CUSTOM) return true
    val aptValid = DebianMirrorConfig.isValidHttpUrl(selection.customAptUri)
    val secValid =
        selection.customSecurityUri.isBlank() ||
            DebianMirrorConfig.isValidHttpUrl(selection.customSecurityUri)
    val rootfsValid =
        selection.customRootfsMirror.isBlank() ||
            DebianMirrorConfig.isValidHttpUrl(selection.customRootfsMirror)
    return aptValid && secValid && rootfsValid
}

@Composable
internal fun MirrorSettingsScreen(
    adaptiveState: CaracalAdaptiveState,
    selection: DebianMirrorSelection,
    isRootfsReady: Boolean,
    isProbing: Boolean,
    latencyMsByPreset: Map<DebianMirrorPreset, Long?>,
    probedPresets: Map<DebianMirrorPreset, Boolean>,
    onSelectionChange: (DebianMirrorSelection) -> Unit,
    onTestSpeed: () -> Unit,
    onSave: (Boolean) -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val canSave = isMirrorSelectionValid(selection)
    val useTwoPane = adaptiveState.widthClass == AdaptiveWidthClass.EXPANDED

    Scaffold(
        modifier = modifier,
        containerColor = MaterialTheme.colorScheme.background,
        contentWindowInsets = WindowInsets.safeDrawing,
    ) { innerPadding ->
        Column(
            modifier =
                Modifier.fillMaxSize()
                    .padding(innerPadding)
                    .consumeWindowInsets(innerPadding)
                    .padding(horizontal = 20.dp, vertical = 16.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            MirrorTopBar(
                isProbing = isProbing,
                onBack = onBack,
                onTestSpeed = onTestSpeed,
            )

            if (useTwoPane) {
                Row(
                    modifier =
                        Modifier.weight(1f)
                            .fillMaxWidth()
                            .widthIn(max = 1200.dp)
                            .align(Alignment.CenterHorizontally),
                    horizontalArrangement = Arrangement.spacedBy(20.dp),
                ) {
                    Column(
                        modifier =
                            Modifier.weight(0.54f).fillMaxHeight().verticalScroll(rememberScrollState()),
                        verticalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        MirrorPresetList(
                            selection = selection,
                            latencyMsByPreset = latencyMsByPreset,
                            probedPresets = probedPresets,
                            onSelectPreset = { preset -> onSelectionChange(selection.copy(preset = preset)) },
                        )
                    }
                    Column(
                        modifier =
                            Modifier.weight(0.46f).fillMaxHeight().verticalScroll(rememberScrollState()),
                        verticalArrangement = Arrangement.spacedBy(14.dp),
                    ) {
                        MirrorDetailsCard(
                            selection = selection,
                            onSelectionChange = onSelectionChange,
                        )
                        MirrorActionBar(
                            canSave = canSave,
                            isRootfsReady = isRootfsReady,
                            onSave = onSave,
                        )
                    }
                }
            } else {
                Column(
                    modifier =
                        Modifier.weight(1f)
                            .fillMaxWidth()
                            .widthIn(max = 680.dp)
                            .align(Alignment.CenterHorizontally)
                            .verticalScroll(rememberScrollState()),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Text(
                        text = stringResource(R.string.mirror_subtitle),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    MirrorPresetList(
                        selection = selection,
                        latencyMsByPreset = latencyMsByPreset,
                        probedPresets = probedPresets,
                        onSelectPreset = { preset -> onSelectionChange(selection.copy(preset = preset)) },
                    )
                    MirrorDetailsCard(
                        selection = selection,
                        onSelectionChange = onSelectionChange,
                    )
                    MirrorActionBar(
                        canSave = canSave,
                        isRootfsReady = isRootfsReady,
                        onSave = onSave,
                    )
                }
            }
        }
    }
}

@Composable
private fun MirrorTopBar(
    isProbing: Boolean,
    onBack: () -> Unit,
    onTestSpeed: () -> Unit,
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
        Text(
            text = stringResource(R.string.mirror_title),
            style = MaterialTheme.typography.titleLarge,
            color = MaterialTheme.colorScheme.onBackground,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        FilledTonalButton(
            onClick = onTestSpeed,
            enabled = !isProbing,
            shape = CircleShape,
        ) {
            Icon(
                imageVector = Icons.Rounded.Speed,
                contentDescription = null,
                modifier = Modifier.size(18.dp),
            )
            Spacer(modifier = Modifier.width(6.dp))
            Text(
                text =
                    stringResource(
                        if (isProbing) R.string.mirror_testing else R.string.mirror_test_speed,
                    ),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
private fun MirrorPresetList(
    selection: DebianMirrorSelection,
    latencyMsByPreset: Map<DebianMirrorPreset, Long?>,
    probedPresets: Map<DebianMirrorPreset, Boolean>,
    onSelectPreset: (DebianMirrorPreset) -> Unit,
) {
    DebianMirrorPreset.entries.forEach { preset ->
        val selected = selection.preset == preset
        val probed = probedPresets[preset] == true
        val latencyMs = latencyMsByPreset[preset]
        val border = if (selected) BorderStroke(1.5.dp, MaterialTheme.colorScheme.primary) else null
        val container =
            if (selected) {
                MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.55f)
            } else {
                MaterialTheme.colorScheme.surfaceContainer
            }

        Surface(
            onClick = { onSelectPreset(preset) },
            modifier = Modifier.fillMaxWidth(),
            shape = RoundedCornerShape(20.dp),
            color = container,
            border = border,
        ) {
            Row(
                modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                RadioButton(selected = selected, onClick = { onSelectPreset(preset) })
                Icon(
                    imageVector =
                        if (preset == DebianMirrorPreset.CUSTOM) Icons.Rounded.Tune else Icons.Rounded.Public,
                    contentDescription = null,
                    tint =
                        if (selected) {
                            MaterialTheme.colorScheme.primary
                        } else {
                            MaterialTheme.colorScheme.onSurfaceVariant
                        },
                    modifier = Modifier.size(20.dp),
                )
                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        text = stringResource(mirrorPresetLabelRes(preset)),
                        style = MaterialTheme.typography.titleSmall,
                        color = MaterialTheme.colorScheme.onSurface,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        text = stringResource(mirrorPresetDescRes(preset)),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                if (probed) {
                    val label =
                        if (latencyMs != null) {
                            stringResource(R.string.mirror_latency_ms, latencyMs)
                        } else {
                            stringResource(R.string.mirror_latency_timeout)
                        }
                    StatusPill(
                        label = label,
                        containerColor =
                            if (latencyMs != null) {
                                MaterialTheme.colorScheme.tertiaryContainer
                            } else {
                                MaterialTheme.colorScheme.errorContainer
                            },
                        contentColor =
                            if (latencyMs != null) {
                                MaterialTheme.colorScheme.onTertiaryContainer
                            } else {
                                MaterialTheme.colorScheme.onErrorContainer
                            },
                    )
                }
            }
        }
    }
}

@Composable
private fun MirrorDetailsCard(
    selection: DebianMirrorSelection,
    onSelectionChange: (DebianMirrorSelection) -> Unit,
) {
    val aptUri = DebianMirrorConfig.effectiveAptUri(selection)
    val securityUri = DebianMirrorConfig.effectiveSecurityUri(selection)
    val isCustom = selection.preset == DebianMirrorPreset.CUSTOM
    val rootfsStatus =
        when {
            isCustom && selection.customRootfsMirror.isNotBlank() -> selection.customRootfsMirror.trim()
            selection.preset.rootfsProxyPrefixes.isNotEmpty() ->
                stringResource(R.string.mirror_rootfs_accelerated)
            else -> stringResource(R.string.mirror_rootfs_official)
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
                text = stringResource(R.string.mirror_details_header),
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.primary,
            )
            if (isCustom) {
                val aptErr =
                    selection.customAptUri.isNotBlank() &&
                        !DebianMirrorConfig.isValidHttpUrl(selection.customAptUri)
                val secErr =
                    selection.customSecurityUri.isNotBlank() &&
                        !DebianMirrorConfig.isValidHttpUrl(selection.customSecurityUri)
                val rootfsErr =
                    selection.customRootfsMirror.isNotBlank() &&
                        !DebianMirrorConfig.isValidHttpUrl(selection.customRootfsMirror)

                OutlinedTextField(
                    value = selection.customAptUri,
                    onValueChange = { onSelectionChange(selection.copy(customAptUri = it)) },
                    modifier = Modifier.fillMaxWidth(),
                    singleLine = true,
                    isError = aptErr,
                    label = { Text(text = stringResource(R.string.mirror_custom_apt_label)) },
                    placeholder = { Text(text = "https://mirrors.tuna.tsinghua.edu.cn/debian") },
                    supportingText =
                        if (aptErr) {
                            { Text(text = stringResource(R.string.mirror_url_invalid)) }
                        } else {
                            null
                        },
                )
                OutlinedTextField(
                    value = selection.customSecurityUri,
                    onValueChange = { onSelectionChange(selection.copy(customSecurityUri = it)) },
                    modifier = Modifier.fillMaxWidth(),
                    singleLine = true,
                    isError = secErr,
                    label = { Text(text = stringResource(R.string.mirror_custom_security_label)) },
                    placeholder = { Text(text = "https://mirrors.tuna.tsinghua.edu.cn/debian-security") },
                    supportingText =
                        if (secErr) {
                            { Text(text = stringResource(R.string.mirror_url_invalid)) }
                        } else {
                            null
                        },
                )
                OutlinedTextField(
                    value = selection.customRootfsMirror,
                    onValueChange = { onSelectionChange(selection.copy(customRootfsMirror = it)) },
                    modifier = Modifier.fillMaxWidth(),
                    singleLine = true,
                    isError = rootfsErr,
                    label = { Text(text = stringResource(R.string.mirror_custom_rootfs_label)) },
                    placeholder = { Text(text = "https://gh-proxy.com/") },
                    supportingText =
                        if (rootfsErr) {
                            { Text(text = stringResource(R.string.mirror_url_invalid)) }
                        } else {
                            { Text(text = stringResource(R.string.mirror_custom_rootfs_hint)) }
                        },
                )
                HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            }
            ResponsiveKeyValueRow(
                label = stringResource(R.string.mirror_label_apt),
                value = aptUri,
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            ResponsiveKeyValueRow(
                label = stringResource(R.string.mirror_label_security),
                value = securityUri,
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            ResponsiveKeyValueRow(
                label = stringResource(R.string.mirror_label_rootfs),
                value = rootfsStatus,
            )
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Icon(
                    imageVector = Icons.Rounded.CheckCircle,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.tertiary,
                    modifier = Modifier.size(16.dp),
                )
                Text(
                    text = stringResource(R.string.mirror_security_note),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}

@Composable
private fun MirrorActionBar(
    canSave: Boolean,
    isRootfsReady: Boolean,
    onSave: (Boolean) -> Unit,
) {
    FlowRow(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Button(
            onClick = { onSave(false) },
            enabled = canSave,
            shape = CircleShape,
        ) {
            Icon(
                imageVector = Icons.Rounded.Save,
                contentDescription = null,
                modifier = Modifier.size(18.dp),
            )
            Spacer(modifier = Modifier.width(6.dp))
            Text(text = stringResource(R.string.mirror_save))
        }
        if (isRootfsReady) {
            FilledTonalButton(
                onClick = { onSave(true) },
                enabled = canSave,
                shape = CircleShape,
            ) {
                Icon(
                    imageVector = Icons.Rounded.Refresh,
                    contentDescription = null,
                    modifier = Modifier.size(18.dp),
                )
                Spacer(modifier = Modifier.width(6.dp))
                Text(text = stringResource(R.string.mirror_save_and_refresh))
            }
        }
    }
}
