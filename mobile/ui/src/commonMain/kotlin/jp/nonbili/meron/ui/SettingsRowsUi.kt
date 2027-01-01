package jp.nonbili.meron.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Event
import androidx.compose.material.icons.filled.Inbox
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.Notifications
import androidx.compose.material.icons.filled.RssFeed
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.accountSummaryIsRss

/** A default event alert, picked from a menu. */
@Composable
internal fun AlertDefaultRow(
    title: String,
    hint: String,
    allDay: Boolean,
    lead: Int,
    onChange: (Int) -> Unit,
) {
    var menu by remember { mutableStateOf(false) }
    Box {
        SettingsRow(
            icon = Icons.Filled.Notifications,
            title = title,
            hint = hint,
            onClick = { menu = true },
            trailing = { Text(alertLabel(lead, allDay), color = MaterialTheme.colorScheme.onSurfaceVariant) },
        )
        // A zero-width anchor, as tall as the row, at its end edge: the menu opens
        // below the row (or above it, near the screen bottom) flush with its end.
        Box(Modifier.matchParentSize(), contentAlignment = Alignment.TopEnd) {
            Box(Modifier.fillMaxHeight().width(0.dp)) {
                MeronDropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    (listOf(NO_ALERT) + alertOptions(allDay)).forEach { option ->
                        DropdownMenuItem(
                            text = { Text(alertLabel(option, allDay)) },
                            onClick = {
                                menu = false
                                if (option != lead) onChange(option)
                            },
                        )
                    }
                }
            }
        }
    }
}

/** Which calendar new events start in: a synced one, this device
 *  ([LOCAL_CALENDAR]), or, empty, the one the last event went in. */
@Composable
internal fun DefaultCalendarRow(
    calendars: List<SyncedCalendar>,
    selected: String,
    onChange: (String) -> Unit,
    /** Whether this device is a choice ([localCalendarOn]). */
    localOn: Boolean,
) {
    val options =
        buildList {
            add("" to tr("settings.calendar.lastUsedCalendar"))
            if (localOn) add(LOCAL_CALENDAR to tr("calendar.onThisDevice"))
            calendars.forEach { add(it.id to calendarLabel(it)) }
        }
    // One since removed or made read-only is not replaced unasked.
    val gone = options.none { it.first == selected }
    CalendarChoiceRow(
        title = tr("settings.calendar.defaultCalendar"),
        hint = tr(if (gone) "settings.calendar.defaultCalendarGone" else "settings.calendar.defaultCalendarHint"),
        value = options.firstOrNull { it.first == selected }?.second ?: tr("calendar.chooseCalendar"),
        options = options,
        selected = selected,
        onChange = onChange,
    )
}

/** Which synced calendar accepted invitations go in, or this device. With
 *  [defaultCalendar] (an account's row), a first choice, null, follows the
 *  app-wide calendar, named after it. */
@Composable
internal fun InviteCalendarRow(
    calendars: List<SyncedCalendar>,
    selected: String?,
    onChange: (String?) -> Unit,
    hint: String = tr("settings.calendar.inviteCalendarHint"),
    defaultCalendar: String? = null,
    /** Whether this device is a choice ([localCalendarOn]). */
    localOn: Boolean = true,
) {
    val device = tr("calendar.onThisDevice")
    val named = calendars.map { it.id to calendarLabel(it) }
    val options =
        buildList<Pair<String?, String>> {
            if (defaultCalendar != null) {
                val name = named.firstOrNull { it.first == defaultCalendar }?.second ?: if (localOn) device else named.first().second
                add(null to tr("calendar.alert.default", mapOf("value" to name)))
            }
            if (localOn) add("" to device)
            addAll(named)
        }
    CalendarChoiceRow(
        title = tr("settings.calendar.inviteCalendar"),
        hint = hint,
        value = options.firstOrNull { it.first == selected }?.second ?: options.first().second,
        options = options,
        selected = selected,
        onChange = onChange,
    )
}

/** A settings row naming a calendar, opening a menu of the [options]. */
@Composable
private fun <T> CalendarChoiceRow(
    title: String,
    hint: String,
    value: String,
    options: List<Pair<T, String>>,
    selected: T,
    onChange: (T) -> Unit,
) {
    var menu by remember { mutableStateOf(false) }
    Box {
        SettingsRow(
            icon = Icons.Filled.Event,
            title = title,
            hint = hint,
            onClick = { menu = true },
            trailing = {
                Text(
                    value,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.widthIn(max = 160.dp),
                )
            },
        )
        // Anchored as AlertDefaultRow's menu is: below the row, at its end.
        Box(Modifier.matchParentSize(), contentAlignment = Alignment.TopEnd) {
            Box(Modifier.fillMaxHeight().width(0.dp)) {
                MeronDropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    options.forEach { (id, label) ->
                        DropdownMenuItem(
                            text = { Text(label) },
                            onClick = {
                                menu = false
                                if (id != selected) onChange(id)
                            },
                        )
                    }
                }
            }
        }
    }
}

@Composable
internal fun SettingsSectionLabel(
    text: String,
    hint: String? = null,
    first: Boolean = false,
) {
    var showHint by remember { mutableStateOf(false) }
    Row(
        verticalAlignment = Alignment.CenterVertically,
        modifier =
            Modifier
                .padding(horizontal = 16.dp)
                .padding(top = if (first) 8.dp else 24.dp, bottom = 8.dp)
                .heightIn(min = 32.dp),
    ) {
        Text(
            text,
            style = MaterialTheme.typography.labelLarge,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        if (hint != null) {
            IconButton(onClick = { showHint = true }, modifier = Modifier.size(32.dp)) {
                Icon(
                    Icons.Filled.Info,
                    contentDescription = hint,
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.size(18.dp),
                )
            }
        }
    }
    if (showHint && hint != null) {
        MeronAlertDialog(
            onDismissRequest = { showHint = false },
            title = { Text(text) },
            text = { Text(hint, modifier = Modifier.verticalScroll(rememberScrollState())) },
            confirmButton = { TextButton(onClick = { showHint = false }) { Text(tr("common.close")) } },
        )
    }
}

@Composable
internal fun SettingsEmptyLabel(text: String) {
    Text(
        text,
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
    )
}

@Composable
internal fun SettingsAccountRow(
    account: AccountSummary,
    hidden: Boolean,
    fallbackTitle: String? = null,
    showAccountIdFallback: Boolean = true,
    showDefaultSubtitle: Boolean = true,
    onClick: () -> Unit,
) {
    val label =
        if (showAccountIdFallback) {
            account.displayName.ifBlank { account.email.ifBlank { account.id } }
        } else {
            account.displayName.ifBlank {
                fallbackTitle ?: account.id.takeIf { showAccountIdFallback }.orEmpty()
            }
        }
    SettingsRow(
        icon = if (accountSummaryIsRss(account)) Icons.Filled.RssFeed else Icons.Filled.Inbox,
        leading = {
            AccountBadgeAvatar(
                label = label,
                avatarUrl = account.avatarUrl,
                size = 40.dp,
                fallbackIcon = accountAvatarFallbackIcon(account),
            )
        },
        title = label,
        subtitle =
            listOfNotNull(
                account.email.takeIf { showAccountIdFallback && it.isNotBlank() && it != label },
                if (hidden) tr("settings.account.hiddenFromNavigation") else null,
                if (account.fromSync) tr("sync.account.fromSync") else null,
            ).joinToString(" · ").ifBlank {
                tr("settings.account.accountSettings").takeIf { showDefaultSubtitle }
            },
        onClick = onClick,
    )
}

@Composable
internal fun SettingsRow(
    icon: ImageVector,
    title: String,
    subtitle: String? = null,
    hint: String? = null,
    onClick: () -> Unit,
    leading: (@Composable () -> Unit)? = null,
    trailing: (@Composable () -> Unit)? = null,
    destructive: Boolean = false,
) {
    val accent = if (destructive) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface
    ListItem(
        headlineContent = { SettingsHeadline(title = title, hint = hint, color = accent) },
        supportingContent = subtitle?.let { { Text(it, maxLines = 2, overflow = TextOverflow.Ellipsis) } },
        leadingContent =
            leading ?: {
                Icon(
                    icon,
                    contentDescription = null,
                    tint = if (destructive) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
                )
            },
        trailingContent = trailing,
        modifier = Modifier.heightIn(min = 56.dp).clickable(onClick = onClick),
    )
}

// Full-width text input styled to align with the list rows in the detail forms.
@Composable
internal fun SettingsTextRow(
    value: String,
    label: String,
    onValueChange: (String) -> Unit,
    supporting: String? = null,
    singleLine: Boolean = true,
    minLines: Int = 1,
    keyboardDigits: Boolean = false,
) {
    // Sit the field on a full-width surface strip so the row reads as a white
    // section, matching the ListItem-based rows above and below it.
    Surface(color = MaterialTheme.colorScheme.surface, modifier = Modifier.fillMaxWidth()) {
        OutlinedTextField(
            value = value,
            onValueChange = onValueChange,
            label = { Text(label) },
            supportingText = supporting?.let { { Text(it) } },
            singleLine = singleLine,
            minLines = minLines,
            keyboardOptions =
                if (keyboardDigits) {
                    nativeTextKeyboardOptions.copy(keyboardType = KeyboardType.Number)
                } else {
                    nativeTextKeyboardOptions
                },
            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
        )
    }
}

@Composable
internal fun SettingsToggleRow(
    icon: ImageVector,
    title: String,
    subtitle: String? = null,
    hint: String? = null,
    checked: Boolean,
    /** Shown in place of [icon], such as an account's avatar. */
    leading: (@Composable () -> Unit)? = null,
    onToggle: () -> Unit,
) {
    ListItem(
        headlineContent = { SettingsHeadline(title = title, hint = hint) },
        supportingContent = subtitle?.let { { Text(it, maxLines = 2, overflow = TextOverflow.Ellipsis) } },
        leadingContent =
            leading ?: {
                Icon(icon, contentDescription = null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
            },
        trailingContent = {
            Switch(
                checked = checked,
                // The row is the switch, name included, to a screen reader.
                onCheckedChange = null,
                colors = settingsSwitchColors(),
            )
        },
        modifier =
            Modifier
                .heightIn(min = 56.dp)
                .toggleable(value = checked, role = Role.Switch, onValueChange = { onToggle() }),
    )
}

@Composable
internal fun SettingsHeadline(
    title: String,
    hint: String?,
    color: Color = MaterialTheme.colorScheme.onSurface,
) {
    var showHint by remember { mutableStateOf(false) }
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(
            title,
            color = color,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f, fill = false),
        )
        if (hint != null) {
            IconButton(onClick = { showHint = true }, modifier = Modifier.size(32.dp)) {
                Icon(
                    Icons.Filled.Info,
                    contentDescription = hint,
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.size(18.dp),
                )
            }
        }
    }
    if (showHint && hint != null) {
        MeronAlertDialog(
            onDismissRequest = { showHint = false },
            title = { Text(title) },
            text = { Text(hint, modifier = Modifier.verticalScroll(rememberScrollState())) },
            confirmButton = {
                TextButton(onClick = { showHint = false }) { Text(tr("common.close")) }
            },
        )
    }
}

@Composable
internal fun settingsSwitchColors() = SwitchDefaults.colors()
