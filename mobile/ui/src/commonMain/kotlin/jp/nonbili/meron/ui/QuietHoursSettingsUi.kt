package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.Row
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.NotificationsOff
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TimePicker
import androidx.compose.material3.rememberTimePickerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import jp.nonbili.meron.shared.QuietRange
import jp.nonbili.meron.shared.formatQuietHoursTime

/** The quiet hours header with its add button, then one row per range: its two
 *  ends, a switch that turns it off without losing it, and a delete button. */
internal fun SettingsListScope.quietHoursItems(
    ranges: List<QuietRange>,
    onSave: (List<QuietRange>) -> Unit,
) {
    item {
        SettingsRow(
            icon = Icons.Filled.NotificationsOff,
            title = tr("settings.quietHours.title"),
            hint = tr("settings.quietHours.hint"),
            onClick = { onSave(ranges + QuietRange()) },
            trailing = {
                Icon(
                    Icons.Filled.Add,
                    contentDescription = tr("settings.quietHours.add"),
                    tint = MaterialTheme.colorScheme.primary,
                )
            },
        )
    }
    ranges.forEachIndexed { index, range ->
        item {
            QuietRangeRow(
                range = range,
                onChange = { next -> onSave(ranges.mapIndexed { i, old -> if (i == index) next else old }) },
                onRemove = { onSave(ranges.filterIndexed { i, _ -> i != index }) },
            )
        }
    }
}

@Composable
private fun QuietRangeRow(
    range: QuietRange,
    onChange: (QuietRange) -> Unit,
    onRemove: () -> Unit,
) {
    ListItem(
        headlineContent = {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = if (range.enabled) Modifier else Modifier.alpha(0.5f),
            ) {
                QuietTimeButton(tr("settings.quietHours.from"), range.start) { onChange(range.copy(start = it)) }
                Text("–", color = MaterialTheme.colorScheme.onSurfaceVariant)
                QuietTimeButton(tr("settings.quietHours.until"), range.end) { onChange(range.copy(end = it)) }
            }
        },
        trailingContent = {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Switch(
                    checked = range.enabled,
                    onCheckedChange = { onChange(range.copy(enabled = it)) },
                    colors = settingsSwitchColors(),
                )
                IconButton(onClick = onRemove) {
                    Icon(Icons.Filled.Delete, contentDescription = tr("settings.quietHours.remove"))
                }
            }
        },
    )
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun QuietTimeButton(
    label: String,
    minutes: Int,
    onPick: (Int) -> Unit,
) {
    var picking by remember { mutableStateOf(false) }
    TextButton(onClick = { picking = true }) {
        Text(formatQuietHoursTime(minutes), style = MaterialTheme.typography.titleMedium)
    }
    if (picking) {
        val picker = rememberTimePickerState(initialHour = minutes / 60, initialMinute = minutes % 60)
        MeronAlertDialog(
            onDismissRequest = { picking = false },
            title = { Text(label) },
            text = { TimePicker(state = picker) },
            confirmButton = {
                TextButton(onClick = {
                    picking = false
                    onPick(picker.hour * 60 + picker.minute)
                }) { Text(tr("buttons.save")) }
            },
            dismissButton = { TextButton(onClick = { picking = false }) { Text(tr("buttons.cancel")) } },
        )
    }
}
