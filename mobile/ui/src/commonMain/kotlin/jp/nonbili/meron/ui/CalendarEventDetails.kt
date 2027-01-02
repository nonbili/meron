package jp.nonbili.meron.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.HelpOutline
import androidx.compose.material.icons.automirrored.filled.Notes
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Download
import androidx.compose.material.icons.filled.Event
import androidx.compose.material.icons.filled.Group
import androidx.compose.material.icons.filled.Notifications
import androidx.compose.material.icons.filled.Person
import androidx.compose.material.icons.filled.Repeat
import androidx.compose.material.icons.filled.Schedule
import androidx.compose.material.icons.outlined.Email
import androidx.compose.material.icons.outlined.Place
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import jp.nonbili.meron.shared.CalendarItem
import jp.nonbili.meron.shared.protocol.Attendee
import jp.nonbili.meron.shared.protocol.EventDetails
import kotlinx.coroutines.delay

private val ownAnswers =
    mapOf(
        "accepted" to "invite.youAccepted",
        "tentative" to "invite.youTentative",
        "declined" to "invite.youDeclined",
        "needs-action" to "invite.notAnswered",
    )

/**
 * An event to read, nothing in it a field: what tapping one in the calendar
 * opens. Edit, where it can be changed, opens the editor in its place.
 * Mirrors desktop's EventDetailsDialog.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun CalendarEventDetails(
    item: CalendarItem,
    calendars: List<SyncedCalendar>,
    defaultAlertMinutes: Int,
    defaultAllDayAlertDays: Int,
    loadDetails: suspend (CalendarItem) -> EventDetails?,
    onDismiss: () -> Unit,
    onEdit: () -> Unit,
    onDelete: () -> Unit,
    onExport: () -> Unit,
    onOpenMail: () -> Unit,
) {
    val calendar = item.calendar.takeIf { it.isNotBlank() }?.let { id -> calendars.firstOrNull { it.id == id } }
    // A subscription or a calendar shared read-only: shown, not changed.
    val readOnly = calendar != null && !calendar.writable
    var details by remember(item) { mutableStateOf<EventDetails?>(null) }
    LaunchedEffect(item) { details = loadDetails(item) }

    MeronModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = MaterialTheme.colorScheme.surface,
    ) {
        // Long notes scroll; the buttons stay in reach.
        SelectionContainer(Modifier.weight(1f, fill = false)) {
            Column(
                modifier = Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 24.dp),
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                Text(item.title.ifBlank { tr("invite.untitled") }, style = MaterialTheme.typography.titleLarge)
                WhenAndWhere(item, details)
                CalendarName(item, calendar, readOnly)
                People(item, details)
                Alerts(item, defaultAlertMinutes, defaultAllDayAlertDays)
                if (item.notes.isNotBlank()) {
                    DetailRow(Icons.AutoMirrored.Filled.Notes, tr("calendar.fields.notes")) {
                        LinkifiedText(item.notes, style = MaterialTheme.typography.bodyLarge)
                    }
                }
            }
        }
        Row(
            modifier = Modifier.fillMaxWidth().padding(start = 12.dp, end = 20.dp, top = 8.dp, bottom = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            EventActions(item, readOnly, onDelete, onExport, onOpenMail)
            Spacer(Modifier.weight(1f))
            if (!readOnly) Button(onClick = onEdit) { Text(tr("buttons.edit")) }
        }
    }
}

@Composable
private fun WhenAndWhere(
    item: CalendarItem,
    details: EventDetails?,
) {
    DetailRow(Icons.Filled.Schedule, tr("calendar.fields.starts")) {
        Text(formatEventRange(item.start, item.end, item.allDay))
        val length = listOfNotNull(tr("invite.allDay").takeIf { item.allDay }, formatEventDuration(item.start, item.end, item.allDay).ifBlank { null })
        if (length.isNotEmpty()) SecondaryText(length.joinToString(" · "))
    }
    if (item.recurring) {
        DetailRow(Icons.Filled.Repeat, tr("calendar.fields.repeat")) {
            Text(repeatText(item, item.repeat.ifBlank { details?.event?.repeat.orEmpty() }))
        }
    }
    if (item.location.isNotBlank()) {
        DetailRow(Icons.Outlined.Place, tr("calendar.fields.location")) { EventLocation(item.location) }
    }
}

/** How an event repeats, in words. */
@Composable
private fun repeatText(
    item: CalendarItem,
    repeat: String,
): String {
    val locale = LocalAppLocale.current
    val rule = if (isPlainRepeat(repeat)) null else parseRepeat(repeat)
    return when {
        isPlainRepeat(repeat) -> tr("calendar.repeat.$repeat")

        rule != null -> describeRepeat(rule) { key, args -> localizedString(locale, key, args) }

        // A rule that cannot be put in words here.
        item.source == "invite" -> tr("invite.recurring")

        item.calendar.isNotBlank() -> tr("calendar.repeat.serverRule")

        else -> tr("calendar.repeat.custom")
    }
}

@Composable
private fun CalendarName(
    item: CalendarItem,
    calendar: SyncedCalendar?,
    readOnly: Boolean,
) {
    // One of a calendar not listed yet has no name to show.
    if (calendar == null && item.calendar.isNotBlank()) return
    DetailRow(Icons.Filled.Event, tr("calendar.fields.calendar")) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Box(
                Modifier
                    .size(10.dp)
                    .clip(CircleShape)
                    .background(calendar?.let { calendarColor(it.color) } ?: MaterialTheme.colorScheme.primary),
            )
            val name = calendar?.let(::calendarLabel) ?: tr("calendar.onThisDevice")
            Text(if (readOnly) "$name · ${tr("calendar.readOnly")}" else name)
        }
    }
}

@Composable
private fun People(
    item: CalendarItem,
    details: EventDetails?,
) {
    details?.organizer?.let { organizer ->
        DetailRow(Icons.Filled.Person, null) {
            Text(tr("invite.organizer", mapOf("name" to organizer.name.ifBlank { organizer.addr })))
        }
    }
    val attendees = details?.attendees.orEmpty()
    val ownAnswer = ownAnswers[details?.event?.response?.ifBlank { null } ?: item.response]
    if (attendees.isEmpty() && ownAnswer == null) return
    DetailRow(Icons.Filled.Group, tr("calendar.participants")) {
        if (ownAnswer != null) SecondaryText(tr(ownAnswer))
        attendees.forEach { Participant(it) }
    }
}

@Composable
private fun Participant(attendee: Attendee) {
    val name = attendee.name.ifBlank { attendee.addr }
    val colors = MaterialTheme.colorScheme
    val answer =
        when (attendee.partstat) {
            "accepted" -> Triple(Icons.Filled.Check, "invite.replyAccepted", colors.primary)
            "tentative" -> Triple(Icons.AutoMirrored.Filled.HelpOutline, "invite.replyTentative", colors.onSurfaceVariant)
            "declined" -> Triple(Icons.Filled.Close, "invite.replyDeclined", colors.error)
            else -> null
        }
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(name, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
        if (attendee.optional == true) SecondaryText(tr("calendar.optional"))
        if (answer != null) {
            val (icon, label, tint) = answer
            Icon(icon, contentDescription = tr(label, mapOf("name" to name)), Modifier.size(16.dp), tint = tint)
        }
    }
}

@Composable
private fun Alerts(
    item: CalendarItem,
    defaultMinutes: Int,
    defaultAllDayDays: Int,
) {
    // Alerts belong to the series, whose kind one occurrence can differ from.
    val allDay = item.alertsAllDay ?: item.allDay
    DetailRow(Icons.Filled.Notifications, tr("calendar.alert.label")) {
        val alerts = item.alerts
        if (alerts == null) {
            Text(tr("calendar.alert.default", mapOf("value" to alertLabel(if (allDay) defaultAllDayDays else defaultMinutes, allDay))))
        } else {
            alerts.ifEmpty { listOf(NO_ALERT) }.forEach { Text(alertLabel(it, allDay)) }
        }
    }
}

/** One thing about the event, beside the icon that names it. */
@Composable
private fun DetailRow(
    icon: ImageVector,
    label: String?,
    content: @Composable ColumnScope.() -> Unit,
) {
    Row(Modifier.fillMaxWidth()) {
        Icon(icon, contentDescription = label, Modifier.padding(top = 1.dp).size(22.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
        Spacer(Modifier.width(16.dp))
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp), content = content)
    }
}

@Composable
private fun SecondaryText(text: String) {
    Text(text, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

/** What can be done with an event besides changing it: delete it, save it as a
 *  file, open the mail it came from. Shared by its details and its editor. */
@Composable
internal fun EventActions(
    item: CalendarItem,
    readOnly: Boolean,
    onDelete: () -> Unit,
    onExport: () -> Unit,
    onOpenMail: () -> Unit,
) {
    if (!readOnly) {
        IconButton(onClick = onDelete) {
            Icon(
                Icons.Filled.Delete,
                contentDescription = tr(if (item.source == "invite") "calendar.removeFromCalendar" else "buttons.delete"),
                tint = MaterialTheme.colorScheme.error,
            )
        }
    }
    IconButton(onClick = onExport) {
        Icon(
            Icons.Filled.Download,
            contentDescription = tr(if (item.recurring) "calendar.file.exportSeries" else "calendar.file.exportEvent"),
        )
    }
    if (item.threadId.isNotBlank()) {
        TextButton(onClick = onOpenMail) {
            Icon(Icons.Outlined.Email, contentDescription = null, Modifier.size(18.dp))
            Spacer(Modifier.width(8.dp))
            Text(tr("calendar.openMail"))
        }
    }
}

private val urlPattern = Regex("^https?://\\S+$")

/** A location is often just a meeting link: open it, or copy it. A place with
 *  a link beside it keeps its text, the link tappable. */
@Composable
internal fun EventLocation(location: String) {
    val url = location.trim()
    if (!urlPattern.matches(url)) {
        LinkifiedText(location, style = MaterialTheme.typography.bodyLarge)
        return
    }
    val platform = LocalPlatformServices.current
    val copyLabel = tr("chat.actions.copyLinkAddress")
    var copied by remember { mutableStateOf(false) }
    LaunchedEffect(copied) {
        if (copied) {
            delay(1500)
            copied = false
        }
    }
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(
            url,
            color = MaterialTheme.colorScheme.primary,
            textDecoration = TextDecoration.Underline,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f, fill = false).clickable { platform.openUrl(url) },
        )
        IconButton(onClick = {
            platform.copyText(copyLabel, url)
            copied = true
        }) {
            Icon(
                if (copied) Icons.Filled.Check else Icons.Filled.ContentCopy,
                contentDescription = if (copied) tr("common.copied") else copyLabel,
                modifier = Modifier.size(18.dp),
            )
        }
    }
}
