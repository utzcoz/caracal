package dev.caracal.app

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

@Composable
internal fun DisplayAndWindowCard(
    selectedDisplayPref: DisplayLaunchPreference,
    savedBoundsCount: Int,
    onSelectDisplayPref: (DisplayLaunchPreference) -> Unit,
    onResetWindowBounds: () -> Unit,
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
                text = stringResource(R.string.settings_display_header),
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.primary,
            )
            DisplayPreferenceSelector(selectedDisplayPref, onSelectDisplayPref)
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            WindowBoundsResetSection(savedBoundsCount, onResetWindowBounds)
        }
    }
}

@Composable
private fun DisplayPreferenceSelector(
    selectedDisplayPref: DisplayLaunchPreference,
    onSelectDisplayPref: (DisplayLaunchPreference) -> Unit,
) {
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(
            text = stringResource(R.string.settings_display_pref_title),
            style = MaterialTheme.typography.bodyLarge,
            color = MaterialTheme.colorScheme.onSurface,
        )
        Text(
            text = stringResource(R.string.settings_display_pref_subtitle),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            val options =
                listOf(
                    DisplayLaunchPreference.AUTO to R.string.settings_display_auto,
                    DisplayLaunchPreference.DEFAULT_DISPLAY to R.string.settings_display_builtin,
                    DisplayLaunchPreference.EXTERNAL_DISPLAY to R.string.settings_display_external,
                )
            options.forEach { (pref, labelRes) ->
                FilterChip(
                    selected = selectedDisplayPref == pref,
                    onClick = { onSelectDisplayPref(pref) },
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
private fun WindowBoundsResetSection(savedBoundsCount: Int, onResetWindowBounds: () -> Unit) {
    val summary =
        if (savedBoundsCount > 0) {
            pluralStringResource(R.plurals.settings_bounds_summary, savedBoundsCount, savedBoundsCount)
        } else {
            stringResource(R.string.settings_bounds_empty)
        }
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(
            text = stringResource(R.string.settings_bounds_title),
            style = MaterialTheme.typography.bodyLarge,
            color = MaterialTheme.colorScheme.onSurface,
        )
        Text(
            text = summary,
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        OutlinedButton(
            onClick = onResetWindowBounds,
            enabled = savedBoundsCount > 0,
            shape = CircleShape,
        ) {
            Text(text = stringResource(R.string.settings_bounds_reset))
        }
    }
}
