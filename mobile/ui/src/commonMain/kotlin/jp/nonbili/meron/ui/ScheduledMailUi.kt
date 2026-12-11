package jp.nonbili.meron.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.calculateEndPadding
import androidx.compose.foundation.layout.calculateStartPadding
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.AttachFile
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Drafts
import androidx.compose.material.icons.filled.ErrorOutline
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Schedule
import androidx.compose.material3.AssistChip
import androidx.compose.material3.Button
import androidx.compose.material3.DatePicker
import androidx.compose.material3.DrawerState
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TimePicker
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.rememberDatePickerState
import androidx.compose.material3.rememberTimePickerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.backhandler.BackHandler
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.ContactSuggestion
import jp.nonbili.meron.shared.MobileMailCommandClient
import jp.nonbili.meron.shared.ScheduledContent
import jp.nonbili.meron.shared.ScheduledMessage
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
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
        "tomorrow" to "Tomorrow",
        "queued" to "Scheduled",
        "retrying" to "Waiting to retry",
        "sending" to "Sending…",
        "failed" to "Send failed",
        "uncertain" to "Delivery unconfirmed",
        "partial" to "Sent, with problems for some recipients",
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

/** Today's and tomorrow's noon cut the calendar cleanly, even on the day a clock change shortens or stretches. */
private fun tomorrowNoonMillis(nowMillis: Long): Long {
    val today = localDateParts(nowMillis)
    return epochSecondsForLocalDateTime(today.year, today.month, today.day, 12, 0) * 1000 + 86_400_000
}

/**
 * When a message goes out, said the way people plan: "Today, 16:30",
 * "Tomorrow, 09:00", then the date, with the year only once it is not this
 * one. [compact] drops what a list row can do without (the weekday, and the
 * day itself for today).
 */
internal fun formatScheduledSendTime(
    epochSeconds: Long,
    today: String,
    tomorrow: String,
    compact: Boolean = false,
    nowMillis: Long = currentTimeMillis(),
    tomorrowMillis: Long = tomorrowNoonMillis(nowMillis),
    sameLocalDate: (Long, Long) -> Boolean = ::isSameLocalDate,
    sameLocalYear: (Long, Long) -> Boolean = ::isSameLocalYear,
    dateFormatter: (Long, DateStyle) -> String = ::formatDate,
): String {
    val then = epochSeconds * 1000
    val time = dateFormatter(then, DateStyle.Time)
    return when {
        sameLocalDate(then, nowMillis) -> if (compact) time else "$today, $time"
        sameLocalDate(then, tomorrowMillis) -> "$tomorrow, $time"
        !sameLocalYear(then, nowMillis) -> if (compact) dateFormatter(then, DateStyle.MonthDayYear) else dateFormatter(then, DateStyle.FullTimestamp)
        compact -> "${dateFormatter(then, DateStyle.MonthDay)}, $time"
        else -> "${dateFormatter(then, DateStyle.Weekday)}, ${dateFormatter(then, DateStyle.MonthDay)}, $time"
    }
}

/** The clock the labels are read against, so "Today" and "Tomorrow" move on at midnight while Scheduled stays open. */
private val LocalScheduledNow = compositionLocalOf { 0L }

@Composable
private fun scheduledSendTime(
    epochSeconds: Long,
    compact: Boolean = false,
): String =
    formatScheduledSendTime(
        epochSeconds,
        tr("calendar.today"),
        scheduledText("tomorrow"),
        compact,
        nowMillis = LocalScheduledNow.current.takeIf { it > 0 } ?: currentTimeMillis(),
    )

/**
 * Scheduled, full screen: the queue as a list, then one message as it will go
 * out, under a card that says when (or what went wrong) and what can still be
 * done about it. Back goes from the message to the list, then out.
 *
 * Drawn over the app rather than in a dialog window, so it runs under the
 * system bars like every other screen instead of leaving the one beneath
 * showing behind the gesture bar.
 */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalComposeUiApi::class)
@Composable
internal fun ScheduledMailScreen(state: MeronMobileState) {
    val client = remember(state.core) { MobileMailCommandClient(state.core) }
    var selectedId by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    val messages = state.scheduledMessages
    val selected = messages?.firstOrNull { it.id == selectedId }
    // A message that sent, or went back to Drafts, leaves the list showing; so Back leaves in one step.
    LaunchedEffect(messages, selectedId) {
        if (messages != null && selectedId != null && selected == null) selectedId = null
    }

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
    BackHandler(onBack = back)
    // Nothing underneath keeps the keyboard, such as a search field focused before the drawer opened.
    val focusManager = LocalFocusManager.current
    LaunchedEffect(Unit) { focusManager.clearFocus(force = true) }
    var nowMillis by remember { mutableLongStateOf(currentTimeMillis()) }
    LaunchedEffect(Unit) {
        while (true) {
            delay(30_000)
            nowMillis = currentTimeMillis()
        }
    }
    CompositionLocalProvider(LocalScheduledNow provides nowMillis) {
        Box(
            Modifier
                .fillMaxSize()
                .background(MaterialTheme.colorScheme.background)
                // Keeps taps from reaching the screen underneath.
                .pointerInput(Unit) { detectTapGestures { } },
        ) {
            Scaffold(
                modifier = Modifier.fillMaxSize(),
                containerColor = MaterialTheme.colorScheme.background,
                topBar = {
                    TopAppBar(
                        colors = canvasAppBarColors(),
                        // A message's subject heads its own page, as in the reader.
                        title = { if (selected == null) Text(scheduledText("title")) },
                        navigationIcon = {
                            IconButton(onClick = back) {
                                Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = tr("buttons.back"))
                            }
                        },
                    )
                },
            ) { innerPadding ->
                if (selected != null) {
                    // Contacts opens on the screen underneath, so Scheduled steps aside for it.
                    val openContact = LocalOpenContact.current
                    CompositionLocalProvider(
                        LocalOpenContact provides
                            openContact?.let { open ->
                                { contact: ContactSuggestion ->
                                    // Not mid-action: its outcome shows only on this screen.
                                    if (!busy) {
                                        state.showScheduledMail = false
                                        open(contact)
                                    }
                                }
                            },
                    ) {
                        ScheduledMessageScreen(
                            item = selected,
                            accountAvailable = state.coreAccounts.any { it.id == selected.accountId },
                            error = error,
                            busy = busy,
                            read = { withContext(ioDispatcher) { client.readScheduled(selected.id) } },
                            onOpenUrl = state.services::openUrl,
                            onCopy = state.services::copyText,
                            onComposeTo = { email ->
                                if (!busy) {
                                    state.showScheduledMail = false
                                    state.openComposeTo(email, selected.accountId, returnScreen = Screen.Mail)
                                }
                            },
                            onReschedule = { time -> mutate { client.reschedule(selected.id, time, selected.status == "uncertain") } },
                            onSend = { mutate { client.sendScheduledNow(selected.id, selected.status == "uncertain") } },
                            onCancel = {
                                mutate {
                                    state.withManagedGoogleAuth(client, selected.accountId) { client.cancelScheduled(selected.id) }
                                }
                            },
                            onDiscard = { mutate { client.dismissScheduled(selected.id) } },
                            contentPadding = innerPadding,
                        )
                    }
                } else {
                    ScheduledMessageList(
                        messages = messages,
                        loadError = state.scheduledLoadError,
                        accounts = state.coreAccounts,
                        showSenderImages = state.showSenderImages,
                        onSelect = {
                            error = null
                            selectedId = it.id
                        },
                        contentPadding = innerPadding,
                    )
                }
            }
        }
    }
}

@Composable
private fun statusText(item: ScheduledMessage): String = scheduledText(if (item.status == "queued" && item.retryAt > 0) "retrying" else item.status)

/** A recipient list as a row names it: the first person, then how many more. */
private fun scheduledRecipients(to: String): Pair<String, String> {
    val people = parseAddressList(to)
    val first = people.firstOrNull() ?: return to to ""
    val name = first.first.ifBlank { first.second }
    return (if (people.size > 1) "$name +${people.size - 1}" else name) to first.second
}

@Composable
private fun ScheduledMessageList(
    messages: List<ScheduledMessage>?,
    loadError: String?,
    accounts: List<AccountSummary>,
    showSenderImages: Boolean,
    onSelect: (ScheduledMessage) -> Unit,
    contentPadding: PaddingValues,
) {
    val modifier = Modifier.fillMaxSize().padding(contentPadding)
    when {
        loadError != null && messages == null -> {
            ScheduledEmptyState(loadError, Icons.Filled.ErrorOutline, MaterialTheme.colorScheme.error, modifier)
        }

        messages == null -> {
            ScheduledEmptyState(tr("common.loading"), Icons.Filled.Schedule, MaterialTheme.colorScheme.onSurfaceVariant, modifier)
        }

        messages.isEmpty() -> {
            ScheduledEmptyState(scheduledText("empty"), Icons.Filled.Schedule, MaterialTheme.colorScheme.onSurfaceVariant, modifier)
        }

        else -> {
            // Cards on the canvas, a hair apart, like the inbox's.
            LazyColumn(
                Modifier.fillMaxSize().padding(
                    start = contentPadding.calculateStartPadding(LocalLayoutDirection.current),
                    top = contentPadding.calculateTopPadding(),
                    end = contentPadding.calculateEndPadding(LocalLayoutDirection.current),
                ),
                contentPadding =
                    PaddingValues(start = ViewCardMargin, end = ViewCardMargin, top = 4.dp, bottom = 16.dp + navigationBarInset()),
                verticalArrangement = Arrangement.spacedBy(GroupedRowGap),
            ) {
                itemsIndexed(messages, key = { _, item -> item.id }) { index, item ->
                    Box(Modifier.clip(groupedRowShape(index, messages.size))) {
                        ScheduledRow(
                            item = item,
                            // The badge tells accounts apart, so one alone needs none.
                            account = accounts.takeIf { it.size > 1 }?.firstOrNull { it.id == item.accountId },
                            showSenderImages = showSenderImages,
                            onClick = { onSelect(item) },
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun ScheduledEmptyState(
    text: String,
    icon: ImageVector,
    tint: Color,
    modifier: Modifier,
) {
    Column(
        modifier.padding(32.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.CenterVertically),
    ) {
        Icon(icon, contentDescription = null, tint = tint.copy(alpha = 0.6f), modifier = Modifier.size(48.dp))
        Text(text, color = tint, style = MaterialTheme.typography.bodyMedium, textAlign = TextAlign.Center)
    }
}

/** Laid out like an inbox row, addressed to the recipient, with when it goes out where the date would be. */
@Composable
private fun ScheduledRow(
    item: ScheduledMessage,
    account: AccountSummary?,
    showSenderImages: Boolean,
    onClick: () -> Unit,
) {
    val attention = scheduledNeedsAttention(item)
    val (recipient, address) = remember(item.to) { scheduledRecipients(item.to) }
    val accent = if (attention) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant
    Row(
        Modifier
            .fillMaxWidth()
            .background(MaterialTheme.colorScheme.surface)
            .clickable(onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        val showAvatar = LocalShowThreadAvatars.current
        if (showAvatar) {
            ThreadAvatarWithAccountBadge(
                senderLabel = recipient,
                showSenderImages = showSenderImages,
                account = account,
                senderAddr = address,
            )
        }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                // Without the avatar to badge, the account is marked inline before the recipient.
                if (!showAvatar && account != null) InlineAccountBadge(account)
                Text(
                    recipient,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(3.dp)) {
                    Icon(
                        if (attention) Icons.Filled.ErrorOutline else Icons.Filled.Schedule,
                        contentDescription = null,
                        tint = accent,
                        modifier = Modifier.size(12.dp),
                    )
                    Text(
                        if (item.status == "queued" && item.retryAt == 0L) scheduledSendTime(item.sendAt, compact = true) else statusText(item),
                        fontSize = 11.sp,
                        color = accent,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.widthIn(max = 160.dp),
                    )
                }
            }
            Text(
                item.subject.ifBlank { scheduledText("noSubject") },
                fontSize = 13.sp,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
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
    onCopy: (String, String) -> Unit,
    onComposeTo: (String) -> Unit,
    onReschedule: (Long) -> Unit,
    onSend: () -> Unit,
    onCancel: () -> Unit,
    onDiscard: () -> Unit,
    contentPadding: PaddingValues,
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
    val layoutDirection = LocalLayoutDirection.current
    Column(
        Modifier
            .fillMaxSize()
            .padding(
                start = contentPadding.calculateStartPadding(layoutDirection),
                top = contentPadding.calculateTopPadding(),
                end = contentPadding.calculateEndPadding(layoutDirection),
            ).verticalScroll(rememberScrollState())
            .padding(start = 12.dp, end = 12.dp, top = 4.dp, bottom = contentPadding.calculateBottomPadding() + 16.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        ScheduledStatusCard(
            item = item,
            accountAvailable = accountAvailable,
            error = error ?: readError,
            busy = busy,
            onReschedule = { rescheduling = true },
            onSend = { if (item.status == "uncertain") confirmation = "confirmDuplicate" else onSend() },
            onCancel = onCancel,
            onDiscard = onDiscard,
            onConfirmDiscard = { confirmation = "discard" },
        )
        content?.let { message ->
            ScheduledMessageContent(message, item.id, onOpenUrl, onCopy, onComposeTo)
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

/**
 * When the message goes out, or what stopped it, and what can be done: the
 * likely next step as the one filled button, a second as plain text, and the
 * ways to take it out of the queue in the menu, away from a stray tap. Quiet
 * while the message simply waits; red only once it waits on the user.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ScheduledStatusCard(
    item: ScheduledMessage,
    accountAvailable: Boolean,
    error: String?,
    busy: Boolean,
    onReschedule: () -> Unit,
    onSend: () -> Unit,
    onCancel: () -> Unit,
    onDiscard: () -> Unit,
    onConfirmDiscard: () -> Unit,
) {
    val attention = scheduledNeedsAttention(item)
    val editable = accountAvailable && item.status in listOf("queued", "failed", "uncertain")
    val recovery = item.status == "cancelled" || item.status == "orphaned"
    // Already out: only the notice about it is left to clear.
    val sent = item.status == "partial" || item.status == "unsaved"
    val restorable = recovery && accountAvailable
    val discardable = !sent && (recovery || item.status == "uncertain")
    var menuOpen by remember { mutableStateOf(false) }

    val colors = MaterialTheme.colorScheme
    val container = if (attention) colors.errorContainer else colors.surface
    val onContainer = if (attention) colors.onErrorContainer else colors.onSurface
    val accent = if (attention) colors.error else colors.primary
    val shape = RoundedCornerShape(16.dp)
    Column(
        Modifier
            .fillMaxWidth()
            .shadow(if (attention) 0.dp else 3.dp, shape, clip = false)
            .clip(shape)
            .background(container)
            .padding(start = 14.dp, end = 4.dp, top = 12.dp, bottom = 12.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Box(
                Modifier.size(40.dp).clip(CircleShape).background(accent.copy(alpha = 0.12f)),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    when {
                        sent -> Icons.Filled.CheckCircle
                        attention -> Icons.Filled.ErrorOutline
                        else -> Icons.Filled.Schedule
                    },
                    contentDescription = null,
                    tint = accent,
                    modifier = Modifier.size(22.dp),
                )
            }
            Column(Modifier.weight(1f)) {
                Text(statusText(item), style = MaterialTheme.typography.labelMedium, color = onContainer.copy(alpha = 0.7f))
                Text(
                    scheduledSendTime(item.sendAt),
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                    color = onContainer,
                )
            }
            if (editable || discardable) {
                Box {
                    IconButton(enabled = !busy, onClick = { menuOpen = true }) {
                        Icon(Icons.Filled.MoreVert, contentDescription = tr("chat.moreMessageActions"), tint = onContainer)
                    }
                    MeronDropdownMenu(expanded = menuOpen, onDismissRequest = { menuOpen = false }) {
                        if (editable) {
                            DropdownMenuItem(
                                text = { Text(scheduledText("cancelToDraft")) },
                                leadingIcon = { Icon(Icons.Filled.Drafts, contentDescription = null) },
                                onClick = {
                                    menuOpen = false
                                    onCancel()
                                },
                            )
                        }
                        if (discardable) {
                            DropdownMenuItem(
                                text = { Text(tr("buttons.discard"), color = colors.error) },
                                leadingIcon = { Icon(Icons.Filled.Delete, contentDescription = null, tint = colors.error) },
                                onClick = {
                                    menuOpen = false
                                    onConfirmDiscard()
                                },
                            )
                        }
                    }
                }
            }
        }
        val notes =
            listOfNotNull(
                scheduledText("unsavedHint").takeIf { item.status == "unsaved" },
                item.detail.takeIf { it.isNotBlank() },
                scheduledText("orphaned").takeIf { !accountAvailable && item.status != "orphaned" },
            )
        if (notes.isNotEmpty() || error != null) {
            Column(Modifier.padding(end = 10.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                notes.forEach { Text(it, style = MaterialTheme.typography.bodySmall, color = onContainer.copy(alpha = 0.85f)) }
                error?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = colors.error) }
            }
        }
        val primary: Pair<String, () -> Unit>? =
            when {
                editable -> scheduledText("reschedule") to onReschedule
                restorable -> scheduledText("restoreDraft") to onCancel
                sent -> scheduledText("dismiss") to onDiscard
                else -> null
            }
        val secondary: Pair<String, () -> Unit>? = if (editable) scheduledText("sendNow") to onSend else null
        if (primary != null) {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.padding(end = 10.dp)) {
                Button(enabled = !busy, onClick = primary.second) { Text(primary.first) }
                secondary?.let { (label, action) ->
                    TextButton(enabled = !busy, onClick = action) {
                        Icon(Icons.AutoMirrored.Filled.Send, contentDescription = null, modifier = Modifier.size(16.dp))
                        Spacer(Modifier.width(6.dp))
                        Text(label)
                    }
                }
            }
        }
    }
}

/** The message as it will go out, set like the reader's: subject, then one card with the addresses over the body. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ScheduledMessageContent(
    message: ScheduledContent,
    id: String,
    onOpenUrl: (String) -> Unit,
    onCopy: (String, String) -> Unit,
    onComposeTo: (String) -> Unit,
) {
    val html = message.html.isNotBlank()
    // The web view paints mail on white; a light card goes white to hold it cleanly.
    val surface = MaterialTheme.colorScheme.surface
    val cardColor = if (html && !LocalDarkMailBodies.current && surface.luminance() > 0.5f) Color.White else surface
    val cardShape = RoundedCornerShape(16.dp)
    val textColor = MaterialTheme.colorScheme.onSurfaceVariant
    Text(
        message.subject.ifBlank { scheduledText("noSubject") },
        modifier = Modifier.padding(horizontal = 4.dp),
        fontWeight = FontWeight.SemiBold,
        style = MaterialTheme.typography.headlineSmall,
    )
    Column(
        Modifier
            .fillMaxWidth()
            .shadow(3.dp, cardShape, clip = false)
            .clip(cardShape)
            .background(cardColor)
            .padding(horizontal = 14.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
            MessageAddressRow(tr("composer.fields.from"), message.from, onCopy, onComposeTo, textColor, 40.dp)
            MessageAddressRow(tr("composer.fields.to"), message.to, onCopy, onComposeTo, textColor, 40.dp)
            MessageAddressRow(tr("composer.fields.cc"), message.cc, onCopy, onComposeTo, textColor, 40.dp)
            MessageAddressRow(tr("composer.fields.bcc"), message.bcc, onCopy, onComposeTo, textColor, 40.dp)
        }
        HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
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
        if (html) {
            HtmlMessageBody(
                html = message.html,
                quoteKey = "scheduled:$id",
                allowRemote = false,
                isRss = false,
                onOpenUrl = onOpenUrl,
                fitWideContent = true,
            )
        } else {
            SelectionContainer {
                Text(message.body, style = messageBodyTextStyle(MaterialTheme.typography.bodyLarge))
            }
        }
    }
}

private fun formatScheduledSize(bytes: Long): String =
    when {
        bytes < 1024 -> "$bytes B"
        bytes < 1024 * 1024 -> "${bytes / 1024} KB"
        else -> "${(bytes * 10 / (1024 * 1024)) / 10.0} MB"
    }
