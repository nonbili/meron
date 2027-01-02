package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/*
 * Where a calendar account connects and how, to read and to copy, and a CalDAV
 * server's address and login to change in place. Mirrors desktop's
 * CalendarConnection.
 */

internal data class WebAddress(
    val scheme: String,
    val host: String,
    val port: Int,
    /** The address without a login in it. */
    val shown: String,
) {
    val origin get() = "$scheme://$host:$port"
}

/** An address as typed, which may leave out https, or null for none. */
internal fun parseWebAddress(address: String): WebAddress? {
    val typed = address.trim()
    val full = if ("://" in typed) typed else "https://$typed"
    val scheme = full.substringBefore("://").lowercase()
    val rest = full.substringAfter("://")
    val authority = rest.takeWhile { it != '/' && it != '?' && it != '#' }
    val hostPort = authority.substringAfterLast('@')
    // An IPv6 host has colons of its own.
    val host = if (hostPort.startsWith("[")) hostPort.substringBefore(']') + "]" else hostPort.substringBefore(':')
    if (host.isBlank()) return null
    val port = hostPort.removePrefix(host).removePrefix(":")
    return WebAddress(
        scheme = scheme,
        host = host.lowercase(),
        port = if (port.isEmpty()) (if (scheme == "http") 80 else 443) else port.toIntOrNull() ?: return null,
        shown = if (authority == hostPort) address else "$scheme://$hostPort${rest.drop(authority.length)}",
    )
}

private fun shownAddress(address: String): String = parseWebAddress(address)?.shown ?: address

/** [copied] is the value as copied, where that says less. */
internal data class ConnectionDetail(
    val label: String,
    val value: String,
    val copied: String = value,
)

/** Never a password: only how the account signs in. */
internal fun connectionDetails(
    account: DavAccount,
    t: (String, Map<String, Any?>) -> String,
): List<ConnectionDetail> {
    fun text(key: String) = t(key, emptyMap())

    // A subscription's address is often its only secret: shown to the one who
    // has it, but not copied into a report for others to read.
    fun copied(address: String): String {
        val host = parseWebAddress(address)?.host
        return if (account.subscription && host != null) "https://$host/…" else shownAddress(address)
    }
    return buildList {
        add(ConnectionDetail(text("settings.calendars.accountName"), account.name))
        val service =
            when {
                account.google -> "Google Calendar (CalDAV)"
                account.subscription -> "iCalendar (.ics)"
                else -> "CalDAV"
            }
        add(ConnectionDetail(text("settings.calendars.service"), service))
        add(ConnectionDetail(text("settings.calendars.server"), shownAddress(account.serverUrl), copied(account.serverUrl)))
        parseWebAddress(account.serverUrl)?.let { add(ConnectionDetail(text("accounts.fields.port"), it.port.toString())) }
        if (account.home.isNotBlank()) add(ConnectionDetail(text("settings.calendars.home"), shownAddress(account.home)))
        if (!account.subscription) {
            add(ConnectionDetail(text("settings.calendars.username"), account.username))
            add(ConnectionDetail(text("settings.account.signInMethod"), if (account.google) "Google (OAuth 2.0)" else text("settings.calendars.password")))
        }
        val status =
            when {
                account.lastError.isNotBlank() -> t("settings.calendars.syncFailed", mapOf("error" to account.lastError))
                account.lastSyncAt > 0 -> text("settings.calendars.connected")
                else -> text("settings.calendars.notSynced")
            }
        add(ConnectionDetail(text("settings.calendars.status"), status))
        add(ConnectionDetail(text("settings.calendars.lastSync"), formatMessageFullTimestamp(account.lastSyncAt).ifEmpty { "—" }))
        for (calendar in account.calendars) {
            val access = text(if (calendar.readOnly) "calendar.readOnly" else "settings.calendars.readWrite")

            fun line(address: String) = if (address.isBlank()) access else "$access · $address"
            add(ConnectionDetail(calendar.name, line(shownAddress(calendar.url)), line(copied(calendar.url))))
        }
    }
}

@Composable
internal fun CalendarConnectionDialog(
    account: DavAccount,
    /** Null where the connection is not one to edit here. */
    onEdit: (() -> Unit)?,
    onDismiss: () -> Unit,
) {
    val locale = LocalAppLocale.current
    val details = connectionDetails(account) { key, args -> localizedString(locale, key, args) }
    val clipboard = LocalClipboardManager.current
    var copied by remember { mutableStateOf(false) }
    MeronAlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(tr("settings.calendars.connection")) },
        text = {
            SelectionContainer {
                Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    details.forEach { detail ->
                        Column {
                            Text(detail.label, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            Text(detail.value, style = MaterialTheme.typography.bodyMedium)
                        }
                    }
                }
            }
        },
        confirmButton = {
            TextButton(onClick = {
                clipboard.setText(AnnotatedString(details.joinToString("\n") { "${it.label}: ${it.copied}" }))
                copied = true
            }) { Text(tr(if (copied) "common.copied" else "settings.calendars.copyDetails")) }
            if (onEdit != null) TextButton(onClick = onEdit) { Text(tr("settings.calendars.editConnection")) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(tr("buttons.close")) } },
    )
}

/** Reach the account's server at another address or by another login. The core
 *  tries it before keeping it, so the dialog stays with the reason when the
 *  server refuses. */
@Composable
internal fun EditConnectionDialog(
    state: MeronMobileState,
    account: DavAccount,
    onDismiss: () -> Unit,
) = with(state) {
    val scope = rememberCoroutineScope()
    var server by remember { mutableStateOf(shownAddress(account.serverUrl)) }
    var username by remember { mutableStateOf(account.username) }
    var password by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf("") }
    // Changes that never reached the server and would be lost: saving the same
    // connection again discards them.
    var unsent by remember(server, username, password) { mutableStateOf(0) }
    // The stored password is only ever sent to the server it was given for.
    val elsewhere = parseWebAddress(server)?.origin != parseWebAddress(account.serverUrl)?.origin
    MeronAlertDialog(
        onDismissRequest = { if (!busy) onDismiss() },
        title = { Text(tr("settings.calendars.editConnection")) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    value = server,
                    onValueChange = { server = it },
                    label = { Text(tr("settings.calendars.server")) },
                    placeholder = { Text(tr("settings.calendars.serverPlaceholder")) },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, autoCorrectEnabled = false),
                )
                OutlinedTextField(
                    value = username,
                    onValueChange = { username = it },
                    label = { Text(tr("settings.calendars.username")) },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Email, autoCorrectEnabled = false),
                )
                OutlinedTextField(
                    value = password,
                    onValueChange = { password = it },
                    label = { Text(tr(if (elsewhere) "settings.calendars.password" else "settings.calendars.passwordUnchanged")) },
                    supportingText = if (elsewhere) ({ Text(tr("settings.calendars.passwordForNewServer")) }) else null,
                    singleLine = true,
                    visualTransformation = PasswordVisualTransformation(),
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                )
                PlainHttpWarning(server = server, mailPassword = false)
                if (unsent > 0) Text(tr("settings.calendars.unsentConfirm", mapOf("count" to unsent)), style = MaterialTheme.typography.bodySmall)
                if (error.isNotBlank()) Text(error, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall)
            }
        },
        confirmButton = {
            Button(
                enabled = !busy && server.isNotBlank() && username.isNotBlank() && (!elsewhere || password.isNotEmpty()),
                onClick = {
                    busy = true
                    error = ""
                    scope.launch {
                        runCatching {
                            coreCall(
                                "caldav.updateConnection",
                                buildJsonObject {
                                    put("account_id", account.id)
                                    // The one stored, with any login in it, unless changed.
                                    put("server_url", if (server == shownAddress(account.serverUrl)) account.serverUrl else server.trim())
                                    put("username", username.trim())
                                    put("password", password)
                                    put("discard_unsent", unsent > 0)
                                },
                            )
                        }.onSuccess { answer ->
                            unsent = unsentCount(answer)
                            if (unsent > 0) {
                                busy = false
                                return@onSuccess
                            }
                            onDismiss()
                            // Not in the dialog's scope, which closing it cancels.
                            this@with.scope.launch {
                                loadCalendarAccounts()
                                syncCalendarAccount(account.id)
                                afterCalendarChange()
                            }
                        }.onFailure {
                            if (it is CancellationException) throw it
                            busy = false
                            error = it.message ?: trs("settings.calendars.addFailed")
                        }
                    }
                },
            ) {
                val label =
                    when {
                        busy -> "settings.calendars.connecting"
                        unsent > 0 -> "settings.calendars.discardUnsent"
                        else -> "buttons.save"
                    }
                Text(tr(label))
            }
        },
        dismissButton = { TextButton(onClick = onDismiss, enabled = !busy) { Text(tr("buttons.cancel")) } },
    )
}
