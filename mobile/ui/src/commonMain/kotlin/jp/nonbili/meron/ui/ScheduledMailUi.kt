package jp.nonbili.meron.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.AttachFile
import androidx.compose.material3.AssistChip
import androidx.compose.material3.DatePicker
import androidx.compose.material3.DrawerState
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TimePicker
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.rememberDatePickerState
import androidx.compose.material3.rememberTimePickerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.DialogProperties
import jp.nonbili.meron.shared.MobileMailCommandClient
import jp.nonbili.meron.shared.ScheduledContent
import jp.nonbili.meron.shared.ScheduledMessage
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private val scheduleLabels =
    mapOf(
        "title" to "Scheduled",
        "sendLater" to "Send later",
        "saved" to "Message scheduled",
        "sendNow" to "Send now",
        "reschedule" to "Reschedule",
        "timing" to "Android may delay sending until Meron can run and connect to the internet.",
        "invalidTime" to "Choose a time in the future.",
        "empty" to "No scheduled messages",
        "noSubject" to "(No subject)",
        "queued" to "Scheduled",
        "retrying" to "Waiting to retry",
        "sending" to "Sending…",
        "failed" to "Send failed",
        "uncertain" to "Delivery unconfirmed",
        "partial" to "Some recipients did not receive this message",
        "cancelling" to "Restoring draft…",
        "cancelled" to "Send cancelled. Draft still needs to be restored.",
        "orphaned" to "Sending account removed",
        "unsaved" to "Sent, but not saved to Sent",
        "cancelToDraft" to "Cancel and return to Drafts",
        "restoreDraft" to "Restore draft",
        "confirmDuplicate" to "The server may have received this message already. Sending again may deliver a duplicate.",
        "discard" to "Permanently discard this message from Scheduled?",
        "dismiss" to "Dismiss",
        "unsavedHint" to "The message went out, but its copy is missing from your Sent folder. This is the only record of it in Meron.",
        "from" to "From",
        "to" to "To",
    )

internal fun scheduledLabel(key: String): String = scheduleLabels[key] ?: key

@Composable
internal fun scheduledText(key: String): String {
    val catalogKey = "scheduled.$key"
    return tr(catalogKey).takeUnless { it == catalogKey } ?: scheduledLabel(key)
}

/** Opens Scheduled from the drawer, whose row is there only while mail waits to go out: its presence is the reminder. */
internal fun MeronMobileState.scheduledMailDrawerAction(drawer: DrawerState): (() -> Unit)? =
    if (platformName == "android" && coreLoaded && (!scheduledMessages.isNullOrEmpty() || showScheduledMail)) {
        {
            showScheduledMail = true
            scope.launch { drawer.close() }
        }
    } else {
        null
    }

internal data class ScheduledBadge(
    val label: String,
    val attention: Boolean,
)

/** The drawer row's badge: how many wait to go out, or a mark when one waits on the user. */
internal fun MeronMobileState.scheduledMailBadge(): ScheduledBadge? {
    val items = scheduledMessages.orEmpty()
    if (items.isEmpty()) return null
    val attention = items.any(::scheduledNeedsAttention)
    return ScheduledBadge(
        if (attention) {
            "!"
        } else if (items.size > 99) {
            "99+"
        } else {
            items.size.toString()
        },
        attention,
    )
}

/** Whether a message is stuck until the user acts on it. */
internal fun scheduledNeedsAttention(item: ScheduledMessage): Boolean =
    (item.status == "queued" && item.retryAt > 0) ||
        item.status in setOf("failed", "uncertain", "partial", "cancelled", "orphaned", "unsaved")

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ScheduledTimeDialog(
    onDismiss: () -> Unit,
    onConfirm: (Long) -> Unit,
    initialTime: Long? = null,
) {
    // A still-future time to change, or else the first half-hour slot an hour or more away.
    var time by remember {
        mutableStateOf(initialTime?.takeIf { it > currentTimeMillis() / 1000 } ?: ((currentTimeMillis() / 1000 + 3600 + 1799) / 1800 * 1800))
    }
    var pickingDate by remember { mutableStateOf(false) }
    var pickingTime by remember { mutableStateOf(false) }
    var invalidTime by remember { mutableStateOf(false) }
    val fields = localDateParts(time * 1000)
    val action = scheduledText(if (initialTime == null) "sendLater" else "reschedule")

    MeronAlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(action) },
        text = {
            Column {
                TextButton(onClick = { pickingDate = true }) { Text(formatDate(time * 1000, DateStyle.MonthDayYear)) }
                TextButton(onClick = { pickingTime = true }) { Text(formatDate(time * 1000, DateStyle.Time)) }
                if (invalidTime) Text(scheduledText("invalidTime"), color = MaterialTheme.colorScheme.error)
                Text(scheduledText("timing"))
            }
        },
        confirmButton = {
            TextButton(onClick = {
                if (time > currentTimeMillis() / 1000) onConfirm(time) else invalidTime = true
            }) { Text(action) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(tr("buttons.cancel")) } },
    )
    if (pickingDate) {
        val picker = rememberDatePickerState(initialSelectedDateMillis = taskDueToPickerMillis(time))
        MeronDatePickerDialog(
            onDismissRequest = { pickingDate = false },
            confirmButton = {
                TextButton(onClick = {
                    picker.selectedDateMillis?.let {
                        val date = localDateParts(pickerMillisToTaskDue(it) * 1000)
                        time = epochSecondsForLocalDateTime(date.year, date.month, date.day, fields.hour, fields.minute)
                        invalidTime = false
                    }
                    pickingDate = false
                }) { Text(tr("buttons.save")) }
            },
            dismissButton = { TextButton(onClick = { pickingDate = false }) { Text(tr("buttons.cancel")) } },
        ) { DatePicker(state = picker) }
    }
    if (pickingTime) {
        val picker = rememberTimePickerState(fields.hour, fields.minute)
        MeronAlertDialog(
            onDismissRequest = { pickingTime = false },
            text = { TimePicker(state = picker) },
            confirmButton = {
                TextButton(onClick = {
                    time = epochSecondsForLocalDateTime(fields.year, fields.month, fields.day, picker.hour, picker.minute)
                    invalidTime = false
                    pickingTime = false
                }) { Text(tr("buttons.save")) }
            },
            dismissButton = { TextButton(onClick = { pickingTime = false }) { Text(tr("buttons.cancel")) } },
        )
    }
}

/**
 * Scheduled, full screen: the queue as a list, then one message as it will go
 * out, under a banner that says when (or what went wrong) and what can still
 * be done about it. Back goes from the message to the list, then out.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ScheduledMailDialog(state: MeronMobileState) {
    val client = remember(state.core) { MobileMailCommandClient(state.core) }
    var selectedId by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    val messages = state.scheduledMessages
    val selected = messages?.firstOrNull { it.id == selectedId }

    fun mutate(action: suspend () -> Unit) {
        busy = true
        error = null
        state.scope.launch {
            try {
                withContext(ioDispatcher) { action() }
            } catch (failure: Exception) {
                if (failure is CancellationException) throw failure
                error = failure.message
            } finally {
                busy = false
                state.scheduledMailRevision++
            }
        }
    }

    val back = {
        if (!busy) {
            if (selectedId != null) {
                selectedId = null
                error = null
            } else {
                state.showScheduledMail = false
            }
        }
    }
    MeronDialog(onDismissRequest = back, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Scaffold(
            modifier = Modifier.fillMaxSize(),
            containerColor = MaterialTheme.colorScheme.background,
            topBar = {
                TopAppBar(
                    colors = canvasAppBarColors(),
                    title = {
                        Text(
                            selected?.subject?.ifBlank { scheduledText("noSubject") } ?: scheduledText("title"),
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    },
                    navigationIcon = {
                        IconButton(onClick = back) {
                            Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = tr("buttons.back"))
                        }
                    },
                )
            },
        ) { innerPadding ->
            val modifier = Modifier.fillMaxSize().padding(innerPadding)
            if (selected != null) {
                ScheduledMessageScreen(
                    item = selected,
                    accountAvailable = state.coreAccounts.any { it.id == selected.accountId },
                    error = error,
                    busy = busy,
                    read = { withContext(ioDispatcher) { client.readScheduled(selected.id) } },
                    onOpenUrl = state.services::openUrl,
                    onReschedule = { time -> mutate { client.reschedule(selected.id, time, selected.status == "uncertain") } },
                    onSend = { mutate { client.sendScheduledNow(selected.id, selected.status == "uncertain") } },
                    onCancel = {
                        mutate {
                            state.withManagedGoogleAuth(client, selected.accountId) { client.cancelScheduled(selected.id) }
                        }
                    },
                    onDiscard = { mutate { client.dismissScheduled(selected.id) } },
                    modifier = modifier,
                )
            } else {
                ScheduledMessageList(
                    messages = messages,
                    loadError = state.scheduledLoadError,
                    onSelect = {
                        error = null
                        selectedId = it.id
                    },
                    modifier = modifier,
                )
            }
        }
    }
}

@Composable
private fun statusText(item: ScheduledMessage): String = scheduledText(if (item.status == "queued" && item.retryAt > 0) "retrying" else item.status)

@Composable
private fun ScheduledMessageList(
    messages: List<ScheduledMessage>?,
    loadError: String?,
    onSelect: (ScheduledMessage) -> Unit,
    modifier: Modifier,
) {
    when {
        loadError != null && messages == null -> {
            Text(loadError, color = MaterialTheme.colorScheme.error, modifier = modifier.padding(16.dp))
        }

        messages == null -> {
            Text(tr("common.loading"), modifier = modifier.padding(16.dp))
        }

        messages.isEmpty() -> {
            Text(scheduledText("empty"), color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = modifier.padding(16.dp))
        }

        else -> {
            LazyColumn(modifier) {
                items(messages, key = { it.id }) { item ->
                    val attention = scheduledNeedsAttention(item)
                    ListItem(
                        modifier = Modifier.clickable { onSelect(item) },
                        headlineContent = { Text(item.to, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                        supportingContent = {
                            Text(item.subject.ifBlank { scheduledText("noSubject") }, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        },
                        trailingContent = {
                            Text(
                                if (item.status == "queued" && item.retryAt == 0L) {
                                    formatDate(item.sendAt * 1000, DateStyle.FullTimestamp)
                                } else {
                                    statusText(item)
                                },
                                style = MaterialTheme.typography.labelSmall,
                                color = if (attention) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 2,
                                modifier = Modifier.widthIn(max = 140.dp),
                            )
                        },
                    )
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ScheduledMessageScreen(
    item: ScheduledMessage,
    accountAvailable: Boolean,
    error: String?,
    busy: Boolean,
    read: suspend () -> ScheduledContent,
    onOpenUrl: (String) -> Unit,
    onReschedule: (Long) -> Unit,
    onSend: () -> Unit,
    onCancel: () -> Unit,
    onDiscard: () -> Unit,
    modifier: Modifier,
) {
    var content by remember(item.id) { mutableStateOf<ScheduledContent?>(null) }
    var readError by remember(item.id) { mutableStateOf<String?>(null) }
    var rescheduling by remember { mutableStateOf(false) }
    var confirmation by remember { mutableStateOf<String?>(null) }
    // A time picked for a message whose delivery is unconfirmed, held until the user accepts a possible duplicate.
    var pendingTime by remember { mutableStateOf<Long?>(null) }
    LaunchedEffect(item.id) {
        try {
            content = read()
        } catch (failure: Exception) {
            if (failure is CancellationException) throw failure
            readError = failure.message
        }
    }
    val attention = scheduledNeedsAttention(item)
    val editable = accountAvailable && item.status in listOf("queued", "failed", "uncertain")
    val recovery = item.status == "cancelled" || item.status == "orphaned"
    // Already out: only the notice about it is left to clear.
    val sent = item.status == "partial" || item.status == "unsaved"
    Column(modifier.verticalScroll(rememberScrollState())) {
        Surface(
            color = if (attention) MaterialTheme.colorScheme.errorContainer else MaterialTheme.colorScheme.secondaryContainer,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(
                    "${statusText(item)} · ${formatDate(item.sendAt * 1000, DateStyle.FullTimestamp)}",
                    style = MaterialTheme.typography.titleSmall,
                    color = if (attention) MaterialTheme.colorScheme.onErrorContainer else MaterialTheme.colorScheme.onSecondaryContainer,
                )
                if (item.status == "unsaved") Text(scheduledText("unsavedHint"), style = MaterialTheme.typography.bodySmall)
                if (item.detail.isNotBlank()) Text(item.detail, style = MaterialTheme.typography.bodySmall)
                if (!accountAvailable && item.status != "orphaned") Text(scheduledText("orphaned"), style = MaterialTheme.typography.bodySmall)
                (error ?: readError)?.let { Text(it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall) }
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (editable) {
                        OutlinedButton(enabled = !busy, onClick = { rescheduling = true }) { Text(scheduledText("reschedule")) }
                        OutlinedButton(enabled = !busy, onClick = {
                            if (item.status == "uncertain") confirmation = "confirmDuplicate" else onSend()
                        }) { Text(scheduledText("sendNow")) }
                    }
                    if (editable || (recovery && accountAvailable)) {
                        OutlinedButton(enabled = !busy, onClick = onCancel) {
                            Text(scheduledText(if (recovery) "restoreDraft" else "cancelToDraft"))
                        }
                    }
                    if (sent) {
                        OutlinedButton(enabled = !busy, onClick = onDiscard) { Text(scheduledText("dismiss")) }
                    } else if (recovery || item.status == "uncertain") {
                        OutlinedButton(enabled = !busy, onClick = { confirmation = "discard" }) { Text(tr("buttons.discard")) }
                    }
                }
            }
        }
        content?.let { message ->
            Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                SelectionContainer {
                    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        Text(message.subject.ifBlank { scheduledText("noSubject") }, style = MaterialTheme.typography.titleLarge)
                        listOf(
                            scheduledText("from") to message.from,
                            scheduledText("to") to message.to,
                            "Cc" to message.cc,
                            "Bcc" to message.bcc,
                        ).filter { it.second.isNotBlank() }.forEach { (label, value) ->
                            Text(
                                "$label  $value",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }
                if (message.attachments.isNotEmpty()) {
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        message.attachments.forEach { file ->
                            AssistChip(
                                onClick = {},
                                label = { Text("${file.filename} · ${formatScheduledSize(file.size)}", maxLines = 1, overflow = TextOverflow.Ellipsis) },
                                leadingIcon = { Icon(Icons.Filled.AttachFile, contentDescription = null, modifier = Modifier.size(16.dp)) },
                            )
                        }
                    }
                }
            }
            if (message.html.isNotBlank()) {
                HtmlMessageBody(
                    html = message.html,
                    quoteKey = "scheduled:${item.id}",
                    allowRemote = false,
                    isRss = false,
                    onOpenUrl = onOpenUrl,
                    fitWideContent = true,
                )
            } else {
                SelectionContainer {
                    Text(message.body, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp))
                }
            }
        }
    }
    if (rescheduling) {
        ScheduledTimeDialog(
            onDismiss = { rescheduling = false },
            onConfirm = { time ->
                rescheduling = false
                if (item.status == "uncertain") {
                    pendingTime = time
                    confirmation = "confirmDuplicate"
                } else {
                    onReschedule(time)
                }
            },
            initialTime = item.sendAt,
        )
    }
    confirmation?.let { key ->
        val time = pendingTime
        val dismiss = {
            confirmation = null
            pendingTime = null
        }
        MeronAlertDialog(
            onDismissRequest = dismiss,
            text = { Text(scheduledText(key)) },
            confirmButton = {
                TextButton(onClick = {
                    dismiss()
                    when {
                        key == "discard" -> onDiscard()
                        time != null -> onReschedule(time)
                        else -> onSend()
                    }
                }) {
                    Text(
                        when {
                            key == "discard" -> tr("buttons.discard")
                            time != null -> scheduledText("reschedule")
                            else -> scheduledText("sendNow")
                        },
                    )
                }
            },
            dismissButton = { TextButton(onClick = dismiss) { Text(tr("buttons.cancel")) } },
        )
    }
}

private fun formatScheduledSize(bytes: Long): String =
    when {
        bytes < 1024 -> "$bytes B"
        bytes < 1024 * 1024 -> "${bytes / 1024} KB"
        else -> "${(bytes * 10 / (1024 * 1024)) / 10.0} MB"
    }
