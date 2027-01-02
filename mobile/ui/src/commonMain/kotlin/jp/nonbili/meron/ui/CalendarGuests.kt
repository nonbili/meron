package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.ContactSuggestion
import jp.nonbili.meron.shared.formatContactSuggestion
import jp.nonbili.meron.shared.joinRecipientEntries
import jp.nonbili.meron.shared.protocol.Attendee
import jp.nonbili.meron.shared.protocol.EventDetails
import jp.nonbili.meron.shared.protocol.Guest
import jp.nonbili.meron.shared.protocol.GuestSender
import jp.nonbili.meron.shared.recipientTail
import jp.nonbili.meron.shared.replaceRecipientTail
import kotlinx.coroutines.delay

/** Who an event invites, as the editor's two fields hold them. */
internal data class GuestText(
    val required: String = "",
    val optional: String = "",
)

/** The fields for an event's guests, its organizer left out. */
internal fun guestText(details: EventDetails): GuestText {
    val organizer = details.organizer?.addr.orEmpty()

    fun text(guests: List<Attendee>): String =
        // The empty token after the last one makes each of them a chip.
        if (guests.isEmpty()) "" else joinRecipientEntries(guests.map { formatContactSuggestion(ContactSuggestion(name = it.name, addr = it.addr)) } + "")
    val (optional, required) =
        details.attendees
            .orEmpty()
            .filterNot { it.addr.equals(organizer, ignoreCase = true) }
            .partition { it.optional == true }
    return GuestText(text(required), text(optional))
}

/** The guests the fields name; someone in both is needed. */
internal fun guestsOf(text: GuestText): List<Guest> {
    fun read(
        field: String,
        optional: Boolean,
    ) = recipientEntries(field).map { entry ->
        val (name, addr) = parseEmailRecipient(entry)
        Guest(name = name, addr = addr, optional = optional)
    }
    return (read(text.required, false) + read(text.optional, true)).distinctBy { it.addr.lowercase() }
}

/** Whether both name the same people, each as needed or not. */
internal fun sameGuests(
    left: GuestText,
    right: GuestText,
): Boolean {
    fun key(text: GuestText) = guestsOf(text).map { it.addr.lowercase() to it.optional }.toSet()
    return key(left) == key(right)
}

/** What the guest rows ask of the app. */
internal class GuestActions(
    val suggest: suspend (query: String, accountId: String) -> List<ContactSuggestion>,
    /** Who would invite the guests of an event; null when nobody can yet. */
    val sender: suspend (eventId: String, calendar: String, sendFrom: String) -> GuestSender?,
    /** The mail accounts that can. */
    val accounts: List<AccountSummary>,
)

private const val SUGGEST_DEBOUNCE_MS = 120L

/** One line of people invited, with contacts suggested under it. */
@Composable
internal fun GuestField(
    value: String,
    label: String,
    field: String,
    onChange: (String) -> Unit,
    suggest: suspend (query: String) -> List<ContactSuggestion>,
) {
    var suggestions by remember { mutableStateOf(emptyList<ContactSuggestion>()) }
    val query = recipientTail(value)
    LaunchedEffect(query) {
        if (query.isBlank()) {
            suggestions = emptyList()
            return@LaunchedEffect
        }
        delay(SUGGEST_DEBOUNCE_MS)
        suggestions = suggest(query)
    }
    ComposeField(
        value = value,
        onChange = onChange,
        label = "",
        field = field,
        recipients = true,
        placeholder = label,
        suggestions = suggestions,
        onAcceptSuggestion = { _, contact ->
            onChange(replaceRecipientTail(value, contact))
            suggestions = emptyList()
        },
    )
}

/** Who will mail an event's guests, where that is not to be chosen: the
 *  calendar's server, one account, or nobody yet. */
@Composable
internal fun GuestSenderNote(
    sender: GuestSender?,
    modifier: Modifier = Modifier,
) {
    Column(modifier.fillMaxWidth().padding(vertical = 8.dp)) {
        Text(
            when {
                sender == null -> tr("calendar.guests.unavailable")
                sender.server -> tr("calendar.guests.sentByServer", mapOf("address" to sender.from))
                else -> "${tr("calendar.guests.sendFrom")} ${sender.from}"
            },
            style = MaterialTheme.typography.bodySmall,
            color = if (sender == null) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}
