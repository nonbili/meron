package jp.nonbili.meron.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Schedule
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import jp.nonbili.meron.shared.ThreadSummary
import kotlinx.coroutines.launch

/** What to do with mail for Tasks: the list to add it to, or to move its open
 *  task to, or when to be reminded of it. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun MailTaskListPicker(state: MeronMobileState) {
    var pickTimeFor by remember { mutableStateOf<ThreadSummary?>(null) }
    pickTimeFor?.let { thread ->
        ScheduledTimeDialog(
            title = tr("tasks.remindMe"),
            onDismiss = { pickTimeFor = null },
            onConfirm = { at ->
                pickTimeFor = null
                state.scope.launch { state.remindOfMail(thread, at) }
            },
        )
    }
    val thread = state.pendingTaskThread ?: return
    val presets = remember(thread) { reminderPresets() }
    MeronModalBottomSheet(
        onDismissRequest = { state.pendingTaskThread = null },
        containerColor = MaterialTheme.colorScheme.surface,
    ) {
        // Only lists this device may change; synced ones under their account.
        val filed = state.pendingTask
        val groups = taskListGroups(mailTaskLists(state.taskLists, filed))
        LazyColumn(Modifier.heightIn(max = 520.dp)) {
            item(key = "remind") { ListItem(headlineContent = { Text(tr("tasks.remindMe")) }) }
            items(presets, key = { it.label }) { preset ->
                ListItem(
                    headlineContent = { Text(tr(preset.label)) },
                    trailingContent = {
                        Text(formatScheduledSendTime(preset.at, tr("calendar.today"), tr("scheduled.tomorrow"), compact = true))
                    },
                    modifier =
                        Modifier.clickable {
                            state.pendingTaskThread = null
                            state.scope.launch { state.remindOfMail(thread, preset.at) }
                        },
                )
            }
            item(key = "pick-time") {
                ListItem(
                    headlineContent = { Text(tr("scheduled.pickTime")) },
                    trailingContent = { Icon(Icons.Filled.Schedule, contentDescription = null) },
                    modifier =
                        Modifier.clickable {
                            state.pendingTaskThread = null
                            pickTimeFor = thread
                        },
                )
            }
            if (groups.isNotEmpty()) {
                item(key = "add") {
                    HorizontalDivider()
                    ListItem(headlineContent = { Text(tr(if (filed != null) "tasks.moveToList" else "tasks.addFromMessage")) })
                }
            }
            groups.forEach { group ->
                if (group.label.isNotBlank()) {
                    item(key = "group:${group.key}") {
                        Text(
                            group.label,
                            style = MaterialTheme.typography.labelMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 12.dp, bottom = 4.dp),
                        )
                    }
                }
                items(group.lists, key = { it.id }) { list ->
                    ListItem(
                        headlineContent = { Text(list.title) },
                        trailingContent = {
                            RadioButton(selected = list.id == (filed?.listId ?: state.activeTaskListId), onClick = null)
                        },
                        modifier =
                            Modifier.clickable {
                                state.scope.launch { state.pickMailTaskList(list.id) }
                            },
                    )
                }
            }
        }
    }
}
